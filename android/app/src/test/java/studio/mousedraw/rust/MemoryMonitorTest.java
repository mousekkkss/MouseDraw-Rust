package studio.mousedraw.rust;

import static org.junit.Assert.*;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.concurrent.RejectedExecutionException;
import org.junit.Test;

public class MemoryMonitorTest {
    private long now;
    private int reads;
    private boolean fail, reject;
    private MemoryMonitor.Reading sample = new MemoryMonitor.Reading(1700, 4096, false);
    private final ArrayDeque<Runnable> worker = new ArrayDeque<>(), ui = new ArrayDeque<>();
    private final ArrayList<MemoryMonitor.Reading> sent = new ArrayList<>();
    private final ArrayList<Boolean> warnings = new ArrayList<>();
    private final MemoryMonitor monitor = new MemoryMonitor(() -> now, task -> {
        if (reject) throw new RejectedExecutionException();
        worker.add(task);
    }, ui::add, () -> {
        reads++;
        if (fail) throw new SecurityException();
        return sample;
    }, (reading, warning) -> {
        sent.add(reading);
        warnings.add(warning);
    });

    private void contact(long ms) {
        now = ms;
        monitor.afterContact(ms);
    }

    @Test public void samplesOnlyAfterInputAndCoalescesUntilTheResultArrives() {
        monitor.resume();
        contact(7999);
        assertTrue(worker.isEmpty());
        for (long t = 8000; t < 18000; t++) contact(t);
        assertEquals(1, worker.size());
        assertEquals(1, reads);
        sample = new MemoryMonitor.Reading(90, 4096, true);
        worker.remove().run();
        contact(19000);
        assertTrue(worker.isEmpty());
        assertEquals(1, sent.size());
        ui.remove().run();
        assertSame(sample, sent.get(1));
        contact(22999);
        assertTrue(worker.isEmpty());
        contact(23000);
        assertEquals(1, worker.size());
    }

    @Test public void aLateHealthyReadingCannotClearAnUrgentTrim() {
        monitor.resume();
        contact(8000);
        worker.remove().run();
        monitor.pressure();
        ui.remove().run();
        assertEquals(2, sent.size());
        assertTrue(warnings.get(1));
        contact(12000);
        worker.remove().run();
        ui.remove().run();
        assertEquals(3, sent.size());
        assertFalse(warnings.get(2));
    }

    @Test public void pauseAndResumeRejectOldResultsWithoutWakingWhilePaused() {
        monitor.resume();
        contact(8000);
        worker.remove().run();
        monitor.pause();
        monitor.pressure();
        assertNull(sent.get(1));
        assertTrue(warnings.get(1));
        contact(60000);
        assertTrue(worker.isEmpty());
        assertEquals(2, reads);
        sample = new MemoryMonitor.Reading(8250, 8192, false);
        monitor.resume();
        ui.remove().run();
        assertSame(sample, sent.get(2));
        assertEquals(8192, sample.available);
        assertEquals(3, sent.size());
        contact(89999);
        assertTrue(worker.isEmpty());
        contact(90000);
        assertEquals(1, worker.size());
    }

    @Test public void aFailedQueryPreservesPressureAndCanRetry() {
        fail = true;
        monitor.resume();
        assertTrue(sent.isEmpty());
        monitor.pressure();
        assertNull(sent.get(0));
        assertTrue(warnings.get(0));
        contact(4000);
        worker.remove().run();
        ui.remove().run();
        assertEquals(1, sent.size());
        fail = false;
        reject = true;
        contact(8000);
        reject = false;
        contact(11999);
        assertTrue(worker.isEmpty());
        contact(12000);
        worker.remove().run();
        ui.remove().run();
        assertSame(sample, sent.get(1));
        assertFalse(warnings.get(1));
    }
}
