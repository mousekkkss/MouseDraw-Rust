package studio.mousedraw.rust;

/**
 * One outstanding frame, owned entirely by the render looper. A newly
 * attached Surface needs a first buffer even if the display receiver has
 * not delivered a vsync yet. Subsequent frames normally follow vsync.
 */
final class FramePulse {
    interface Driver {
        long nowMillis();
        void vsync();
        void cancelVsync();
        void timer(Runnable callback, long uptime);
        void cancelTimer(Runnable callback);
        void draw(long frameTimeNanos);
    }

    static final long STALLED_MS = 250;
    private final Driver driver;
    private final Runnable alarm = this::timeout;
    private boolean pending, waitingVsync, delayed;
    private boolean first = true;
    private long due, armed = -1;

    FramePulse(Driver driver) { this.driver = driver; }

    boolean pending() { return pending; }

    void request(int intervalMillis) {
        if (pending) return;
        pending = true;
        long now = driver.nowMillis();
        if (first) {
            first = false;
            // Queue rather than draw inline. Surface changes, focus and
            // input already in the looper must retain their original order.
            due = now;
        } else {
            if (!waitingVsync) {
                waitingVsync = true;
                driver.vsync();
            }
            // While the receiver is stalled, keep exactly one callback
            // outstanding as a probe and pace only requested work.
            due = now + (delayed ? Math.max(1, intervalMillis) : STALLED_MS);
        }
        arm();
    }

    private void arm() {
        // During continuous painting, reuse a single alarm. No searching
        // the Handler queue to remove and post a timer on every sample.
        if (armed >= 0 && armed <= due) return;
        cancelAlarm();
        armed = due;
        driver.timer(alarm, armed);
    }

    private void cancelAlarm() {
        if (armed >= 0) driver.cancelTimer(alarm);
        armed = -1;
    }

    void onVsync(long frameTimeNanos) {
        if (!waitingVsync) return;
        waitingVsync = false;
        delayed = false;
        if (!pending) return; // A late callback after the fallback frame.
        pending = false;
        driver.draw(frameTimeNanos);
        if (!pending) cancelAlarm();
    }

    private void timeout() {
        armed = -1;
        if (!pending) return;
        if (driver.nowMillis() < due) {
            arm();
            return;
        }
        delayed = waitingVsync;
        pending = false;
        // No fabricated vsync timestamp or frame-wake measurement.
        driver.draw(0);
    }

    void reset() {
        cancelAlarm();
        if (waitingVsync) driver.cancelVsync();
        pending = waitingVsync = delayed = false;
        first = true;
    }
}
