package studio.mousedraw.rust;

import org.junit.Test;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.*;

public class FrameGateTest {
    @Test public void anOldSurfaceCannotBeOpenedByARetryOrLateFrame() {
        FrameGate gate = new FrameGate();
        long first = gate.windowChanged();
        long session = gate.activityChanged();
        assertFalse(gate.live());
        gate.resume(session);
        assertTrue(gate.useWindow(first));
        assertTrue(gate.live());
        gate.windowChanged(); // destroyed, detach still queued
        assertFalse(gate.live());
        long newest = gate.windowChanged();
        assertFalse(gate.useWindow(first));
        assertTrue(gate.useWindow(newest));
        assertTrue(gate.live());
        gate.activityChanged(); // pause
        long next = gate.activityChanged();
        gate.resume(session); // delayed obsolete resume
        assertFalse(gate.live());
        gate.resume(next);
        assertTrue(gate.live());
    }

    @Test public void requestsWithinOneRealIntervalNeedNoSecondTimer() {
        FrameGate gate = new FrameGate();
        assertTrue(gate.nextVsync(16));
        assertFalse(gate.nextVsync(-1));
        gate.refresh(120);
        assertTrue(gate.nextVsync(8));
        assertFalse(gate.nextVsync(9));
        gate.refresh(Float.NaN);
        assertFalse(gate.nextVsync(9));
        gate.refresh(144);
        assertTrue(gate.nextVsync(6));
        assertFalse(gate.nextVsync(7));
        assertFalse(gate.nextVsync(420));
    }

    @Test(timeout = 3000) public void anInterruptedWaiterCannotReturnALiveSurfaceEarly() throws Exception {
        CountDownLatch entered = new CountDownLatch(1);
        CountDownLatch released = new CountDownLatch(1);
        Thread renderer = new Thread(() -> {
            try {
                if (entered.await(1, TimeUnit.SECONDS)) released.countDown();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        });
        renderer.start();
        Thread.currentThread().interrupt();
        try {
            entered.countDown();
            FrameGate.awaitRelease(renderer, released);
            assertEquals(0, released.getCount());
            assertTrue(Thread.currentThread().isInterrupted());
        } finally {
            Thread.interrupted();
            renderer.join();
        }
    }

    @Test(timeout = 1000) public void aTerminatedOwnerCannotDeadlockSurfaceDestruction() {
        FrameGate.awaitRelease(new Thread(), new CountDownLatch(1));
    }
}
