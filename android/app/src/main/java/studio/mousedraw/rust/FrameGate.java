package studio.mousedraw.rust;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Holds no Surface reference. Only the UI thread advances the requested
 * generations. The render thread acknowledges each change in message order. */
final class FrameGate {
    private volatile long requestedWindow, requestedSession;
    private long currentWindow, currentSession;
    private float intervalMs = 1000f / 60;

    long windowChanged() { return ++requestedWindow; }
    long activityChanged() { return ++requestedSession; }

    boolean useWindow(long token) {
        if (token != requestedWindow) return false;
        currentWindow = token;
        return true;
    }

    void resume(long token) { currentSession = token; }

    boolean live() {
        return currentWindow != 0 && currentSession != 0
                && currentWindow == requestedWindow && currentSession == requestedSession;
    }

    void refresh(float hz) {
        if (Float.isFinite(hz) && hz >= 24 && hz <= 480) intervalMs = 1000f / hz;
    }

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

    static long next(long reply) { return (reply >>> 1) - 1; }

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
