package studio.mousedraw.rust;

import java.util.concurrent.Executor;
import java.util.function.BiConsumer;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/** Recheck the OS after input has been delivered. No recurring timer, and
 * no binder call on the pen or render thread during a gesture. State and
 * lifecycle signals belong to the UI thread, only the query runs outside. */
final class MemoryMonitor {
    static final class Reading {
        final int available, total;
        final boolean low;

        Reading(int available, int total, boolean low) {
            this.total = total;
            this.available = Math.min(available, total);
            this.low = low;
        }
    }

    private final LongSupplier now;
    private final Executor worker, ui;
    private final Supplier<Reading> source;
    private final BiConsumer<Reading, Boolean> publish;
    private long next, generation;
    private boolean active, pending;

    MemoryMonitor(LongSupplier clock, Executor worker, Executor ui, Supplier<Reading> source,
                  BiConsumer<Reading, Boolean> publish) {
        now = clock;
        this.worker = worker;
        this.ui = ui;
        this.source = source;
        this.publish = publish;
    }

    private Reading read() {
        try {
            return source.get();
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

    private void update(Reading reading, boolean pressure) {
        // The engine retains its emergency budget for at least 15 seconds.
        // Check sooner while constrained, and back off on large devices.
        boolean low = pressure || reading == null || reading.low || reading.available < 960;
        next = now.getAsLong() + (low ? 4_000 : reading.total <= 4096 ? 8_000 : 30_000);
        if (reading != null || pressure) publish.accept(reading, pressure);
    }

    void resume() {
        active = true;
        generation++;
        update(read(), false);
    }

    void pause() {
        active = false;
        generation++;
    }

    void pressure() {
        generation++;
        update(active ? read() : null, true);
    }

    void afterContact(long eventMillis) {
        if (!active || pending || eventMillis < next) return;
        long session = generation;
        pending = true;
        try {
            worker.execute(() -> {
                Reading reading = read();
                ui.execute(() -> {
                    pending = false;
                    // A more recent trim, resume or pause wins even when
                    // the background service returned a healthy snapshot.
                    if (active && generation == session) update(reading, false);
                });
            });
        } catch (java.util.concurrent.RejectedExecutionException unavailable) {
            pending = false;
            next = now.getAsLong() + 4_000;
        }
    }
}
