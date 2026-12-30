package studio.mousedraw.rust;

import org.junit.Test;

import static org.junit.Assert.*;

/** No Android clock, Handler, Choreographer, threads or sleeps. */
public final class FramePulseTest {
    private static final class Clock implements FramePulse.Driver {
        final FramePulse pulse = new FramePulse(this);
        long now = 10_000, when, stamp;
        boolean posted, again;
        Runnable alarm;
        int vsyncs, timers, frames;
        @Override public long nowMillis() { return now; }
        @Override public void vsync() {
            assertFalse(posted);
            posted = true;
            vsyncs++;
        }
        @Override public void cancelVsync() { posted = false; }
        @Override public void timer(Runnable task, long uptime) {
            assertNull(alarm);
            alarm = task;
            when = uptime;
            timers++;
        }
        @Override public void cancelTimer(Runnable task) {
            assertSame(alarm, task);
            alarm = null;
        }
        @Override public void draw(long frameTimeNanos) {
            stamp = frameTimeNanos;
            frames++;
            if (again) pulse.request(8);
        }
        void tick() {
            assertNotNull(alarm);
            Runnable task = alarm;
            alarm = null;
            now = Math.max(now, when);
            task.run();
        }
        void vsyncAt(long ms) {
            assertTrue(posted);
            posted = false;
            now += ms;
            pulse.onVsync(now * 1_000_000L);
        }
        void start() {
            long before = now;
            pulse.request(8);
            pulse.request(8);
            assertTrue(pulse.pending());
            assertFalse(posted);
            assertEquals(before, when);
            tick();
            assertEquals(0, stamp);
        }
    }

    @Test public void firstBufferNeverWaitsForVsyncAndIdleDoesNotPoll() {
        Clock c = new Clock();
        c.start();
        assertEquals(1, c.frames);
        assertFalse(c.pulse.pending());
        assertNull(c.alarm);
        c.pulse.request(8);
        for (int i = 0; i < 121; i++) c.pulse.request(8);
        assertEquals(1, c.vsyncs);
        c.vsyncAt(8);
        assertEquals(2, c.frames);
        assertEquals(c.now * 1_000_000L, c.stamp);
        assertNull(c.alarm);
    }

    @Test public void stalledClockPacesDemandAndALatePulseNeverDuplicatesAFrame() {
        Clock c = new Clock();
        c.start();
        c.pulse.request(8);
        long start = c.now;
        c.again = true;
        c.tick();
        assertEquals(start + FramePulse.STALLED_MS, c.now);
        assertEquals(2, c.frames);
        assertEquals(c.now + 8, c.when);
        c.again = false;
        c.tick();
        assertEquals(3, c.frames);
        assertEquals(1, c.vsyncs);
        assertNull(c.alarm);
        c.vsyncAt(50);
        assertEquals(3, c.frames);
        c.pulse.request(8);
        assertEquals(c.now + FramePulse.STALLED_MS, c.when);
        c.vsyncAt(8);
        assertEquals(4, c.frames);
        assertNull(c.alarm);
    }

    @Test public void liveVsyncReusesOneAlarmAndDoesNotConsumeTheNextRequestEarly() {
        Clock c = new Clock();
        c.start();
        c.again = true;
        c.pulse.request(8);
        for (int i = 0; i < 30; i++) c.vsyncAt(8);
        assertEquals(31, c.frames);
        assertEquals(2, c.timers);
        long deadline = c.now + FramePulse.STALLED_MS;
        c.tick();
        assertEquals(deadline, c.when);
        assertEquals(31, c.frames);
        c.again = false;
        c.vsyncAt(5);
        assertEquals(32, c.frames);
        assertNull(c.alarm);
    }

    @Test public void pauseOrWindowLossCancelsBothPathsAndResumeGetsAFreshBuffer() {
        Clock old = new Clock();
        old.pulse.request(8);
        old.pulse.reset();
        assertNull(old.alarm);
        assertEquals(0, old.frames);
        old.start();
        old.pulse.request(8);
        old.pulse.reset();
        assertFalse(old.posted);
        assertFalse(old.pulse.pending());
        assertNull(old.alarm);
        old.pulse.onVsync(123);
        assertEquals(1, old.frames);
        old.start();
        Clock next = new Clock();
        next.start();
        old.pulse.reset();
        next.pulse.request(8);
        next.vsyncAt(8);
        assertEquals(2, next.frames);
        assertEquals(2, old.frames);
    }
}
