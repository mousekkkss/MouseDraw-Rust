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
        private final boolean clipped;

        Reading(int available, int total, boolean low) {
            this.total = total;
            this.available = Math.min(available, total);
            clipped = available > total;
            // Zero on the wire can mean less than one MiB is actually free.
            this.low = low || available == 0;
        }

        static Reading system(long available, long total, long threshold, boolean low) {
            // Validate before rounding or clamping. An impossible OS sample
            // must never look like a healthy, completely empty device.
            if (total < (1L << 20) || total > (1L << 44)
                    || available < 0 || available > total || threshold < 0 || threshold > total) {
                return null;
            }
            return new Reading(DevicePolicy.mib(available), DevicePolicy.mib(total),
                    low || available <= threshold);
        }
    }

    private final LongSupplier now;
    private final Executor worker, ui;
    private final Supplier<Reading> source;
    private final BiConsumer<Reading, Boolean> publish;
    private long next, generation;
    private boolean active, pending;
    private Reading lastBudget;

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
            Reading value = source.get();
            return value != null && value.total > 0 && value.total <= (1 << 24)
                    && value.available >= 0 ? value : null;
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

    private void update(Reading reading, boolean pressure) {
        // A clamped count can provide a display estimate, never evidence
        // that a real low-memory condition has cleared.
        if (reading != null && reading.clipped && !reading.low
                && (pressure || (lastBudget != null && lastBudget.low))) reading = null;
        // The engine retains its emergency budget for at least 15 seconds.
        // Check sooner while constrained, and back off on large devices.
        boolean low = pressure || reading == null || reading.low || reading.available < 960;
        next = now.getAsLong() + (low ? 4_000 : reading.total <= 4096 ? 8_000 : 30_000);
        if (pressure && (reading == null || !reading.low)) {
            // A trim can arrive with plenty of available memory. Issue the
            // temporary guard first, even if no further input will arrive.
            publish.accept(null, true);
            if (reading == null) return;
            // Only a fresh, independent resume or contact sample can clear
            // a confirmed low state. Coalesce an unchanged healthy budget.
            if (lastBudget != null && (lastBudget.low || (reading.total == lastBudget.total
                    && reading.available == lastBudget.available))) return;
        }
        if (reading != null) {
            lastBudget = reading;
            publish.accept(reading, false);
        }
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

    void lowMemory() {
        generation++;
        // onLowMemory is an explicit OS warning. A simultaneous reading
        // cannot revoke it. Use the last known capacity if the query fails.
        Reading reading = active ? read() : null;
        if (active && reading == null) reading = lastBudget;
        if (reading != null && !reading.low) {
            reading = new Reading(reading.available, reading.total, true);
        }
        update(reading, true);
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
