package studio.mousedraw.rust;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Holds no Surface reference. Only the UI thread advances the requested
 * generations. The render thread acknowledges each change in message order. */
final class FrameGate {
    private volatile long requestedWindow, requestedSession;
    // Only the UI thread compares requested sizes. A duplicate
    // configuration notification has no new coordinate system.
    private int requestedWidth, requestedHeight;
    private float requestedScale;
    private long currentWindow, currentSession;
    private boolean inputLayout;
    private boolean pausedForSize;
    private boolean claimed;
    // Native reply outside the range of submitted/idle/retry packets.
    // Render Looper only. Wait for the original acquisition, never request
    // another vsync for pen traffic arriving while the driver is busy.
    static final long PENDING = -2L;
    private long heldTime = -1;

    boolean awaitingSurface() { return heldTime >= 0; }

    boolean hold(long reply, long frameTimeNanos) {
        if (reply != PENDING) return false;
        heldTime = Math.max(0, frameTimeNanos);
        return true;
    }

    long takeHeldTime() {
        long time = heldTime;
        heldTime = -1;
        return time;
    }

    boolean resumeHeldAfterViewport() { return awaitingSurface() && live(); }

    boolean canContinue(int wake) {
        return wake == 2 && resumeHeldAfterViewport();
    }
    private float intervalMs = 1000f / 60;

    long windowChanged() {
        requestedWidth = requestedHeight = 0;
        return ++requestedWindow;
    }

    long viewport(int width, int height, float scale) {
        if (requestedWidth == width && requestedHeight == height && requestedScale == scale) {
            return requestedWindow;
        }
        requestedWidth = width;
        requestedHeight = height;
        requestedScale = scale;
        return ++requestedWindow;
    }
    long activityChanged() { return ++requestedSession; }

    boolean useWindow(long token) {
        // Only change this at an ordered viewport barrier. A UI resize
        // request must never invalidate samples before that barrier, but
        // a skipped intermediate geometry must not paint on its neighbors.
        inputLayout = token != 0 && (token == requestedWindow || token == currentWindow);
        if (token != requestedWindow) return false;
        if (currentWindow != token) pausedForSize = false;
        currentWindow = token;
        return true;
    }

    boolean acceptsCoordinates() { return inputLayout && !pausedForSize; }

    // Runs only after the last input packet in the old coordinate space.
    // The UI thread has already invalidated live() with windowChanged().
    void suspendedViewport() {
        currentWindow = 0;
        inputLayout = false;
        pausedForSize = true;
    }

    boolean pauseIfUnconfigured(long reply) {
        // No submission and no retry means the surface has no drawable
        // extent. An acquire timeout has a distinct, nonnegative deadline.
        if (reply != 0) return false;
        pausedForSize = true;
        return true;
    }

    void resume(long token) { currentSession = token; }

    boolean live() {
        return !pausedForSize && currentWindow != 0 && currentSession != 0
                && currentWindow == requestedWindow && currentSession == requestedSession;
    }

    // Reserve before JNI can retain an NDK window. The UI thread first
    // invalidates requestedWindow, then observes this bit under the same
    // monitor. Whichever side wins, neither touches the driver under lock.
    synchronized boolean claimWindow() {
        if (!live()) return false;
        claimed = true;
        return true;
    }

    synchronized boolean needsHandoff() { return claimed; }

    synchronized void detached() { claimed = false; }

    void refresh(float hz) {
        if (Float.isFinite(hz) && hz >= 24 && hz <= 480) intervalMs = 1000f / hz;
    }

    int intervalMillis() { return Math.round(intervalMs); }

    boolean nextVsync(long delayMs) {
        return delayMs >= 0 && delayMs <= intervalMs;
    }

    // Called after the app has already deducted its rendering cost. Use
    // time since vsync only as phase information for the wakeup timer.
    // An already due repaint still goes through Choreographer exactly once.
    long wakeDelay(long delayMs, long frameTimeNs, long nowNs) {
        if (nextVsync(delayMs)) return 0;
        if (delayMs < 0 || delayMs > 200 || frameTimeNs <= 0 || nowNs < frameTimeNs) return delayMs;
        long period = Math.round(intervalMs * 1_000_000.0);
        long age = nowNs - frameTimeNs;
        if (age > 3 * period) return delayMs;
        // Register after the beat preceding the requested deadline. A
        // one-millisecond guard plus upward rounding accounts for the
        // millisecond uptime clock used by Handler.postAtTime().
        long previous = ((age + delayMs * 1_000_000 - 1) / period) * period;
        long sleep = (previous - age + 999_999) / 1_000_000 + 1;
        return Math.min(delayMs, Math.max(1, sleep));
    }

    static boolean submitted(long reply) { return (reply & 1) != 0; }

    static long next(long reply) { return reply == PENDING ? -1 : (reply >>> 1) - 1; }

    /**
     * SurfaceHolder cannot be returned to Android while its previous owner
     * might still submit work. Preserve the caller's interruption status and
     * avoid an endless wait if the render looper has already terminated.
     */
    static void awaitRelease(Thread owner, CountDownLatch done) {
        boolean interrupted = false;
        try {
            while (owner.isAlive() && done.getCount() != 0) {
                try {
                    if (done.await(100, TimeUnit.MILLISECONDS)) return;
                } catch (InterruptedException stop) {
                    interrupted = true;
                }
            }
        } finally {
            if (interrupted) Thread.currentThread().interrupt();
        }
    }
}
