package studio.mousedraw.rust;

import static org.junit.Assert.*;
import java.util.ArrayDeque;
import org.junit.Test;

/** Public monitor callback sequence, using only an injected clock and OS samples. */
public class MemoryTrimTest {
    private long now;
    private int available, reads, reports, trims, lowReports;
    private boolean osLow, unreadable;
    private long trimUntil;
    private MemoryMonitor.Reading sample = new MemoryMonitor.Reading(352, 512, false);
    private final ArrayDeque<Runnable> worker = new ArrayDeque<>(), ui = new ArrayDeque<>();
    private final MemoryMonitor monitor = new MemoryMonitor(() -> now, worker::add, ui::add, () -> {
        reads++;
        if (unreadable) throw new SecurityException();
        return sample;
    }, this::receive);

    // StudioActivity's existing sender translates two kinds of callbacks.
    // A budget updates the OS bit until another budget arrives. A standalone
    // trim activates the temporary guard without altering the last OS bit.
    private void receive(MemoryMonitor.Reading reading, boolean pressure) {
        if (reading == null) {
            assertTrue(pressure);
            trims++;
            trimUntil = now + 15_000;
            return;
        }
        reports++;
        available = reading.available;
        boolean low = reading.low || pressure;
        if (low) lowReports++;
        if (low && !osLow) trimUntil = now + 15_000;
        osLow = low;
    }

    @Test public void healthyTrimExpiresDuringUndoWithoutAnotherContact() {
        monitor.resume();
        now = 1_000;
        monitor.pressure();
        assertTrue(now < trimUntil);
        now += 15_001;
        assertFalse("healthy trim must not leave OS-low latched", osLow || now < trimUntil);
        assertEquals(1, trims);
        assertEquals(0, lowReports);
        assertEquals(2, reads);
        assertTrue(worker.isEmpty() && ui.isEmpty());
    }

    @Test public void changedHealthyBudgetAndRepeatedTrimsNeverPublishFalseLow() {
        monitor.resume();
        now = 3_000;
        sample = new MemoryMonitor.Reading(384, 512, false);
        monitor.pressure();
        assertEquals(384, available);
        assertEquals(2, reports);
        assertEquals(0, lowReports);
        now += 10_000;
        monitor.pressure();
        assertEquals(2, trims);
        assertEquals(0, lowReports);
        assertEquals(now + 15_000, trimUntil);
        monitor.afterContact(now + 3_999);
        assertTrue(worker.isEmpty());
        monitor.afterContact(now + 4_000);
        assertEquals(1, worker.size());
    }

    @Test public void confirmedLowSurvivesStaleResultFailedReadAndPause() {
        monitor.resume();
        now = 4_000;
        monitor.afterContact(now);
        worker.remove().run();
        sample = new MemoryMonitor.Reading(64, 512, true);
        monitor.pressure();
        assertTrue(osLow);
        ui.remove().run();
        assertEquals(64, available);
        assertTrue(osLow);
        unreadable = true;
        monitor.pressure();
        assertTrue(osLow);
        monitor.pause();
        monitor.pressure();
        now += 30_000;
        assertTrue(osLow);
        assertTrue(worker.isEmpty() && ui.isEmpty());
        unreadable = false;
        sample = new MemoryMonitor.Reading(384, 512, false);
        monitor.resume();
        assertFalse(osLow);
    }

    @Test public void invalidOrZeroFreeTrimCannotClearAnExistingWarning() {
        sample = new MemoryMonitor.Reading(48, 512, true);
        monitor.resume();
        for (MemoryMonitor.Reading invalid : new MemoryMonitor.Reading[] {
                null, new MemoryMonitor.Reading(0, 512, false),
                new MemoryMonitor.Reading(0, 0, false),
                new MemoryMonitor.Reading(600, 512, false) }) {
            sample = invalid;
            monitor.pressure();
            assertTrue(osLow);
        }
    }
}
