package studio.mousedraw.rust;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.Assert.*;

public class SurfaceAcksTest {
    private final List<Runnable> timers = new ArrayList<>();
    private final List<Integer> completed = new ArrayList<>();
    private final SurfaceAcks queue = new SurfaceAcks(timers::add, timers::remove);

    @Test public void aLatePresentationCannotCompleteANewerWindowRequest() {
        long initial = queue.expect(() -> completed.add(1));
        Runnable staleTimer = timers.get(0);
        queue.expect(() -> completed.add(2));
        long newest = queue.expect(() -> completed.add(3));
        if (FrameGate.submitted(18)) queue.finish(initial);
        assertTrue(completed.isEmpty());
        queue.finish(initial);
        assertEquals(List.of(1), completed);
        assertEquals(2, timers.size());
        staleTimer.run();
        if (FrameGate.submitted(19)) queue.finish(newest);
        queue.finish(newest);
        assertEquals(List.of(1,2,3), completed);
        assertTrue(timers.isEmpty());
    }

    @Test public void timeoutPauseAndWindowReleaseAllFinishExactlyOnce() {
        long stalled = queue.expect(() -> completed.add(1));
        Runnable lost = timers.get(0);
        lost.run();
        assertTrue(timers.isEmpty());
        queue.expect(() -> completed.add(2));
        queue.finish(stalled);
        assertEquals(List.of(1), completed);
        Runnable pending = timers.get(0);
        queue.release();
        long resumed = queue.expect(() -> completed.add(3));
        pending.run();
        lost.run();
        assertEquals(List.of(1,2), completed);
        queue.release();
        queue.finish(resumed);
        assertEquals(List.of(1,2,3), completed);
        assertTrue(timers.isEmpty());
    }

    @Test public void rapidSplitScreenResizeHasABoundedBacklogAndNoLostCallback() {
        for (int i = 0; i < 2048; i++) {
            int expected = i;
            queue.expect(() -> completed.add(expected));
            assertTrue(timers.size() <= SurfaceAcks.LIMIT);
        }
        queue.release();
        assertEquals(2048, completed.size());
        for (int i = 0; i < completed.size(); i++) assertEquals(i, completed.get(i).intValue());
        assertTrue(timers.isEmpty());
    }

    @Test public void shuttingDownTheUiLooperCannotLeaveAnUnacknowledgedRequest() {
        AtomicInteger count = new AtomicInteger();
        SurfaceAcks stopped = new SurfaceAcks(timer -> false, ignored -> { });
        long id = stopped.expect(count::incrementAndGet);
        stopped.finish(id);
        stopped.release();
        assertEquals(1, count.get());
    }
}
