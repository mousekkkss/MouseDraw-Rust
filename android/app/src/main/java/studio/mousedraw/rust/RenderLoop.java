package studio.mousedraw.rust;

import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.MessageQueue.OnFileDescriptorEventListener;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.SystemClock;
import android.view.Choreographer;
import android.view.Surface;

import java.io.FileDescriptor;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.concurrent.CountDownLatch;

/** Single owner of the Rust desk and its NDK window, independent of the input thread. */
final class RenderLoop implements Choreographer.FrameCallback, FramePulse.Driver {
    static final int FOCUS = 0, RATE = 1, MEMORY = 2, PAUSE = 3, RESUME = 4, BACK = 5,
            SCROLL = 6, COPY = 7, CUT = 8, SAVE_CANCELLED = 9, INTERRUPTED = 10,
            OPEN_CANCELLED = 11, THERMAL = 12, MEMORY_BUDGET = 13, FULLSCREEN = 14,
            POWER_SAVER = 15;
    static final int OPEN = 0, SAVE = 1, PASTE = 2, STATUS = 3, TYPE = 4, IME_BEGIN = 5,
            IME_UPDATE = 6, IME_COMMIT = 7, IME_END = 8, PAIRING = 9, BATCH_FILES = 10,
            EDIT_COPY = 11, EDIT_CUT = 12, EDIT_PASTE = 13, EDIT_DONE = 14, ANDROID_COPY = 15;

    interface Host {
        void request(int kind, String argument);
        void displayError(String message, boolean canRetry);
    }

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final SurfaceAcks redraws = new SurfaceAcks(
            callback -> ui.postDelayed(callback, SurfaceAcks.TIMEOUT_MS), ui::removeCallbacks);
    private final HandlerThread thread = new HandlerThread("MouseDraw render", Process.THREAD_PRIORITY_DISPLAY);
    private final Handler worker;
    private final Host host;
    private final PointerPipe pipe = new PointerPipe(this::enqueue, this::deliver);
    private final FrameGate gate = new FrameGate();
    private final FramePulse pulse = new FramePulse(this);
    private volatile boolean closed;

    // Owned by the rendering looper below this point.
    private Choreographer clock;
    private ParcelFileDescriptor updates;
    private boolean ready, attached, resumed, draining, watching;
    private long wakeAt = Long.MAX_VALUE;
    private long redrawThrough;
    private Surface target;
    private int width, height, attempts;
    private float scale;
    private final Runnable wake = () -> {
        wakeAt = Long.MAX_VALUE;
        schedule(0);
    };
    private final Runnable retry = this::openWindow;
    private final Runnable acquireCheck = this::continueFrame;
    private final Runnable savePulse = this::serviceWrites;
    private long savingSince = -1;
    private Runnable retiring;

    RenderLoop(String directory, android.content.Context application, Host host) {
        this.host = host;
        thread.start();
        worker = new Handler(thread.getLooper());
        worker.post(() -> {
            try {
                // A paired APK is debug-only, offline and separately installed.
                // Choose before binding any JNI method. A process never switches engines.
                boolean reference = application.getResources().getBoolean(R.bool.paired_trial)
                        && new java.io.File(application.getFilesDir(), "bench/reference").isFile()
                        && new java.io.File(application.getFilesDir(), "bench/scenario").isFile();
                System.loadLibrary(reference ? "mousedraw_reference" : "mousedraw_android");
                PenSamples.install();
                clock = Choreographer.getInstance();
                String files = PrivateRoot.files(directory, application.getPackageName());
                int reader = create(files, DeviceVault.directory(application), new DeviceVault());
                try {
                    // Duplicate the borrowed Rust fd. No Java reference or
                    // attachment to the VM is needed on a background worker.
                    updates = ParcelFileDescriptor.fromFd(reader);
                } catch (IOException | RuntimeException failure) {
                    destroy();
                    throw failure;
                }
                ready = true;
            } catch (IOException | RuntimeException | LinkageError e) {
                report("无法启动本机绘画引擎。请检查安装包和设备架构。", false);
            }
        });
    }

    // Called by JNI on the rendering thread. Never invoke Activity methods from JNI directly.
    @SuppressWarnings("unused")
    private void request(int kind, String value) {
        ui.post(() -> {
            if (!closed) host.request(kind, value);
        });
    }

    private void report(String message, boolean canRetry) {
        finishRedraw();
        ui.post(() -> {
            if (!closed) host.displayError(message, canRetry);
        });
    }

    private void execute(Runnable operation) {
        pipe.barrier(() -> {
            if (!ready) return;
            operation.run();
            schedule(0);
        });
    }

    private void deliver(ByteBuffer packet) {
        if (!ready || !gate.acceptsCoordinates()) return;
        points(packet, packet.position(), System.nanoTime());
        schedule(0);
    }

    private boolean enqueue(Runnable operation) {
        if (closed) return false;
        return worker.post(() -> {
            try {
                operation.run();
            } catch (IllegalStateException error) {
                report(error.getMessage(), attached || target != null);
            }
        });
    }

    void controls(int code) { controls(code, 0); }

    void controls(int code, float value) {
        long session = code == PAUSE || code == RESUME ? gate.activityChanged() : 0;
        if (code == PAUSE) redraws.release();
        execute(() -> {
            if (code == PAUSE) {
                resumed = false;
                redrawThrough = 0;
                unschedule();
            } else if (code == RESUME) {
                gate.resume(session);
                resumed = true;
            } else if (code == RATE) {
                gate.refresh(value);
            }
            signal(code, value, 0, 0, 0);
            if (code == PAUSE || (code == FOCUS && value == 0)) startWriteChecks();
            if (code == RESUME && !attached && target != null) openWindow();
        });
    }

    void scroll(float x, float y, float dx, float dy) {
        execute(() -> {
            if (gate.acceptsCoordinates()) signal(SCROLL, x, y, dx, dy);
        });
    }

    void memoryBudget(int available, int total, boolean low) {
        execute(() -> signal(MEMORY_BUDGET, available, total, low ? 1 : 0, 0));
    }

    void message(int kind, String value) { execute(() -> text(kind, value, 0)); }

    void edit(int kind, String value, int session) {
        if (session > 0) execute(() -> text(kind, value, session));
    }

    void keyboard(int code, int modifiers, int state, int session) {
        execute(() -> key(code, modifiers, state, session));
    }

    void stroke(int code, int modifiers, int count, int session) {
        if (session > 0 && count > 0 && count <= 256) {
            execute(() -> key(code, modifiers, -count, session));
        }
    }

    void submit(ByteBuffer buffer, PointerBatch owner) {
        if (closed) owner.recycle(buffer);
        else pipe.submit(buffer, owner);
    }

    // Some multi-window transitions report zero extent while keeping the
    // Surface alive. Stop submitting immediately without destroying the
    // device or waiting for a surfaceDestroyed callback that may never come.
    void suspendViewport() {
        gate.windowChanged();
        redraws.release();
        execute(() -> {
            gate.suspendedViewport();
            redrawThrough = 0;
            worker.removeCallbacks(retry);
            unschedule();
            if (attached) resize(0, 0, scale);
            startWriteChecks();
        });
    }

    void viewport(Surface surface, int width, int height, float scale) {
        if (width < 1 || height < 1) return;
        long window = gate.viewport(width, height, scale);
        execute(() -> {
            if (!gate.useWindow(window)) return;
            this.width = width;
            this.height = height;
            this.scale = scale;
            if (target == surface && attached) {
                resize(width, height, scale);
                // A ready signal may have arrived while an intermediate
                // viewport was skipped. Recheck on the next Looper turn,
                // even when this geometry matches the original one.
                if (gate.resumeHeldAfterViewport()) {
                    worker.removeCallbacks(acquireCheck);
                    worker.post(acquireCheck);
                }
                return;
            }
            if (target != null && target != surface) {
                unschedule();
                attached = false;
                detach(false);
                gate.detached();
            }
            target = surface;
            attempts = 0;
            openWindow();
        });
    }

    void retryDisplay() {
        execute(() -> {
            attempts = 0;
            openWindow();
        });
    }

    /** Main thread. The barrier associates this request with the posted
     * viewport, even when Choreographer overtakes earlier Handler messages. */
    void redraw(Runnable finished) {
        if (closed) {
            finished.run();
            return;
        }
        long ticket = redraws.expect(finished);
        if (!pipe.barrier(() -> {
            redrawThrough = ticket;
            if (!ready || !resumed || closed || !gate.live()) finishRedraw();
            else schedule(0);
        })) redraws.finish(ticket);
    }

    private void finishRedraw() {
        if (redrawThrough == 0) return;
        long ticket = redrawThrough;
        redrawThrough = 0;
        ui.post(() -> redraws.finish(ticket));
    }

    private void openWindow() {
        worker.removeCallbacks(retry);
        if (closed || !gate.live() || target == null) return;
        if (!target.isValid()) {
            // Some window hand-offs expose the Java Surface before its
            // producer can be acquired. No new resize is guaranteed.
            retryWindow("画布窗口暂时不可用，请重试显示。");
            return;
        }
        if (!gate.claimWindow()) return;
        try {
            attach(target, width, height, scale);
            attached = true;
            schedule(0);
        } catch (IllegalStateException e) {
            recoverWindow(e.getMessage());
        }
    }

    private void recoverWindow(String message) {
        unschedule();
        attached = false;
        try {
            // The Surface is still alive. Release its GPU resources, including
            // an incomplete attachment, without ending this pen contact.
            detach(true);
            gate.detached();
        } catch (IllegalStateException error) {
            report(error.getMessage(), true);
            return;
        }
        retryWindow(message);
    }

    private void retryWindow(String message) {
        if (++attempts <= 2) {
            worker.postDelayed(retry, 150L * attempts);
        } else {
            report(message, true);
        }
    }

    // This callback runs on the same Looper as frame(), never on the Activity thread.
    private int updated(FileDescriptor descriptor, int events) {
        if (!watching || closed || !attached || !resumed) {
            watching = false;
            return 0;
        }
        try {
            if ((events & OnFileDescriptorEventListener.EVENT_ERROR) != 0) {
                throw new IllegalStateException();
            }
            int reason = consumeWake();
            if (gate.canContinue(reason)) continueFrame();
            else if (reason != 0) schedule(0);
            return watching && !closed ? OnFileDescriptorEventListener.EVENT_INPUT : 0;
        } catch (IllegalStateException failure) {
            watching = false;
            report("无法接收后台更新，请重新打开工作台。", false);
            return 0;
        }
    }

    /** Coalesce frame requests only. Input records keep their original order and timestamps. */
    private void schedule(long delay) { schedule(delay, 0); }

    private void schedule(long delay, long frameTimeNanos) {
        if (!resumed || !attached || closed || !gate.live()) return;
        if (!watching) {
            Looper.myQueue().addOnFileDescriptorEventListener(updates.getFileDescriptor(),
                    OnFileDescriptorEventListener.EVENT_INPUT, this::updated);
            watching = true;
        }
        if (draining || gate.awaitingSurface() || pulse.pending() || delay < 0) return;
        long sleep = delay == 0 ? 0 : gate.wakeDelay(delay, frameTimeNanos, System.nanoTime());
        long now = SystemClock.uptimeMillis();
        // A timer followed by a second vsync wait can miss one whole refresh.
        // If the deadline is already within the next interval, request it now.
        if (sleep == 0) {
            if (wakeAt != Long.MAX_VALUE) worker.removeCallbacks(wake);
            wakeAt = Long.MAX_VALUE;
            pulse.request(gate.intervalMillis());
        } else if (now + sleep < wakeAt) {
            if (wakeAt != Long.MAX_VALUE) worker.removeCallbacks(wake);
            wakeAt = now + sleep;
            worker.postAtTime(wake, wakeAt);
        }
    }

    private void unschedule() {
        if (watching) {
            Looper.myQueue().removeOnFileDescriptorEventListener(updates.getFileDescriptor());
            watching = false;
        }
        worker.removeCallbacks(wake);
        wakeAt = Long.MAX_VALUE;
        worker.removeCallbacks(acquireCheck);
        gate.takeHeldTime();
        pulse.reset();
    }

    @Override public long nowMillis() { return SystemClock.uptimeMillis(); }
    @Override public void vsync() { clock.postFrameCallback(this); }
    @Override public void cancelVsync() { clock.removeFrameCallback(this); }
    @Override public void timer(Runnable task, long at) { worker.postAtTime(task, at); }
    @Override public void cancelTimer(Runnable task) { worker.removeCallbacks(task); }
    @Override public void doFrame(long frameTimeNanos) { pulse.onVsync(frameTimeNanos); }

    private void continueFrame() {
        if (!gate.live()) return;
        worker.removeCallbacks(acquireCheck);
        long frameTimeNanos = gate.takeHeldTime();
        if (frameTimeNanos >= 0) render(frameTimeNanos, -1);
    }

    @Override public void draw(long frameTimeNanos) {
        if (gate.awaitingSurface()) return;
        render(frameTimeNanos, frameTimeNanos == 0 ? -1 : System.nanoTime() - frameTimeNanos);
    }

    private void render(long frameTimeNanos, long wakeDelay) {
        if (closed || !attached || !resumed || !gate.live()) return;
        try {
            // Points borrowed from the Handler queue belong to this pass.
            draining = true;
            try { pipe.beforeFrame(); }
            finally { draining = false; }
            if (!gate.live() || closed) return;
            long reply = frame(wakeDelay);
            if (gate.hold(reply, frameTimeNanos)) {
                // Completion normally comes from the socket. Poll only as
                // a fallback if delivery failed, with no new vsync or input.
                worker.postDelayed(acquireCheck, 250);
                return;
            }
            if (gate.pauseIfUnconfigured(reply)) {
                unschedule();
                finishRedraw();
                startWriteChecks();
                return;
            }
            if (FrameGate.submitted(reply)) {
                stopWriteChecks();
                attempts = 0;
                if (gate.live()) finishRedraw();
            }
            schedule(FrameGate.next(reply), frameTimeNanos);
        } catch (IllegalStateException error) {
            recoverWindow(error.getMessage());
        }
    }

    /** SurfaceHolder requires all other threads to finish using the surface before return. */
    void releaseWindow() {
        if (closed) return;
        gate.windowChanged();
        boolean mustWait = gate.needsHandoff();
        // No handler timeout can run while this thread waits for the
        // required native window hand-off. Release redraw tokens first.
        redraws.release();
        CountDownLatch finished = new CountDownLatch(1);
        boolean queued = pipe.barrier(() -> {
            try {
                // All packets addressed to the old window have crossed this
                // ordered boundary. Do not accept any more until a new
                // viewport is installed, even if it has identical geometry.
                gate.suspendedViewport();
                redrawThrough = 0;
                worker.removeCallbacks(retry);
                unschedule();
                if (ready && target != null) {
                    detach(false);
                    gate.detached();
                }
            } catch (IllegalStateException error) {
                report(error.getMessage(), false);
            } finally {
                target = null;
                attached = false;
                finished.countDown();
                if (ready && resumed) startWriteChecks();
            }
        });
        // Initial engine startup may still be opening the desk. The barrier
        // still runs, but an unclaimed window cannot be acquired after the
        // invalidation above and there is no NDK reference to wait for.
        if (queued && mustWait) FrameGate.awaitRelease(thread, finished);
    }

    // A worker can finish an old snapshot while Choreographer is stopped.
    // Keep polling the document writers only, on their existing owner.
    // After five seconds Rust slows the checks and bounds stalled writes.
    // No frame, wake lock or synchronous wait on the activity is needed.
    private void startWriteChecks() {
        if (!ready || savingSince >= 0) return;
        savingSince = SystemClock.uptimeMillis();
        if (!worker.post(savePulse)) savingSince = -1;
    }

    private void stopWriteChecks() {
        if (savingSince < 0) return;
        savingSince = -1;
        worker.removeCallbacks(savePulse);
    }

    private void serviceWrites() {
        if (ready && savingSince >= 0) {
            try {
                long next = pausedWrites(SystemClock.uptimeMillis() - savingSince);
                if (next > 0 && worker.postDelayed(savePulse, next)) return;
            } catch (IllegalStateException failure) {
                if (!closed) report("无法推进工程恢复副本，请返回工作台检查保存状态。", false);
            }
        }
        stopWriteChecks();
        if (retiring == null) return;
        Runnable done = retiring;
        retiring = null;
        try {
            if (ready) destroy();
        } finally {
            ready = false;
            try { done.run(); }
            finally { thread.quitSafely(); }
        }
    }

    void close(Runnable retired) {
        if (closed) return;
        releaseWindow();
        closed = true;
        boolean queued = worker.post(() -> {
            if (updates != null) {
                try { updates.close(); }
                catch (IOException ignored) { /* Native session closes its copy below. */ }
                updates = null;
            }
            // The Surface was already released. Never join a disk operation
            // from Activity.onDestroy or hold up the Android window hand-off.
            retiring = retired;
            if (savingSince < 0) savingSince = SystemClock.uptimeMillis();
            worker.removeCallbacks(savePulse);
            serviceWrites();
        });
        if (!queued) retired.run();
    }

    private native int create(String directory, String vaultRoot, DeviceVault vault);
    private native int consumeWake();
    private native void attach(Surface window, int width, int height, float scale);
    private native void resize(int width, int height, float scale);
    private native void detach(boolean retry);
    private native long pausedWrites(long elapsedMillis);
    private native void destroy();
    private native long frame(long wakeDelayNanos);
    private native void points(ByteBuffer packet, int length, long receivedNanos);
    private native void signal(int kind, float a, float b, float c, float d);
    private native void text(int kind, String value, int editor);
    private native void key(int code, int modifiers, int state, int editor);
}
