package studio.mousedraw.rust;

import java.util.ArrayDeque;
import java.util.function.Consumer;
import java.util.function.Predicate;

/**
 * Main looper only. Each Android redraw callback is released exactly once.
 * Keep the timeout on this looper, independent of device creation or a
 * stalled native render. The render thread sees only monotonic tokens.
 */
final class SurfaceAcks {
    static final long TIMEOUT_MS = 1500;
    static final int LIMIT = 16;
    private final Predicate<Runnable> arm;
    private final Consumer<Runnable> cancel;
    private final ArrayDeque<Pending> waiting = new ArrayDeque<>();
    private long sequence;

    SurfaceAcks(Predicate<Runnable> arm, Consumer<Runnable> cancel) {
        this.arm = arm;
        this.cancel = cancel;
    }

    private final class Pending implements Runnable {
        final long token;
        final Runnable callback;

        Pending(long token, Runnable callback) {
            this.token = token;
            this.callback = callback;
        }

        @Override public void run() { finish(token); }
    }

    long expect(Runnable callback) {
        // Superseded viewport requests must not build an unlimited list
        // while an activity is being resized in free-form window mode.
        if (waiting.size() >= LIMIT) finish(waiting.getFirst().token);
        Pending p = new Pending(++sequence, callback);
        waiting.addLast(p);
        if (!arm.test(p)) finish(p.token);
        return p.token;
    }

    void finish(long through) {
        while (!waiting.isEmpty() && waiting.getFirst().token <= through) {
            Pending p = waiting.removeFirst();
            cancel.accept(p);
            p.callback.run();
        }
    }

    void release() { finish(sequence); }
}
