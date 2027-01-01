package studio.mousedraw.rust;

import org.junit.Test;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.*;

public class FrameGateTest {
    @Test public void pendingWaitKeepsTheLayoutAndContinuesOnlyTheOriginalFrame() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        assertTrue(gate.useWindow(gate.viewport(800, 600, 1)));
        assertEquals(-2L, FrameGate.PENDING);
        assertFalse(FrameGate.submitted(FrameGate.PENDING));
        assertEquals(-1, FrameGate.next(FrameGate.PENDING));
        assertTrue(gate.hold(FrameGate.PENDING, 123456789));
        assertFalse(gate.pauseIfUnconfigured(FrameGate.PENDING));
        assertTrue(gate.acceptsCoordinates());
        assertFalse(gate.canContinue(0));
        assertFalse(gate.canContinue(1));
        assertTrue(gate.canContinue(2));
        assertEquals(123456789, gate.takeHeldTime());
        assertFalse(gate.canContinue(2));
        assertEquals(-1, gate.takeHeldTime());
        assertFalse(gate.hold(18, 999));
        assertFalse(gate.hold(1, 999));
    }

    @Test public void skippedIntermediateResizeDoesNotLeaveAReadyFrameWaitingForTheTimer() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        assertTrue(gate.useWindow(gate.viewport(1024, 768, 2)));
        assertTrue(gate.hold(FrameGate.PENDING, 890));
        long skipped = gate.viewport(640, 480, 2);
        long restored = gate.viewport(1024, 768, 2);
        assertFalse(gate.canContinue(2));
        assertFalse(gate.useWindow(skipped));
        assertFalse(gate.resumeHeldAfterViewport());
        assertTrue(gate.useWindow(restored));
        assertTrue(gate.resumeHeldAfterViewport());
        assertEquals(890, gate.takeHeldTime());
        assertFalse(gate.resumeHeldAfterViewport());
    }

    @Test public void viewportAndSessionBarriersFenceLateDriverWakes() {
        for (boolean pause : new boolean[]{true, false}) {
            FrameGate gate = new FrameGate();
            gate.resume(gate.activityChanged());
            assertTrue(gate.useWindow(gate.viewport(1280, 720, 2)));
            // FramePulse timer has no vsync timestamp.
            assertTrue(gate.hold(FrameGate.PENDING, 0));
            assertTrue(gate.canContinue(2));
            if (pause) gate.activityChanged();
            else gate.windowChanged();
            assertFalse(gate.canContinue(2));
            assertEquals(0L, gate.takeHeldTime());
            assertFalse(gate.awaitingSurface());
            assertFalse(gate.hold(0, 123));
        }
    }

    @Test public void retiredBeforeNativeStartupCannotClaimEvenTheSameJavaSurface() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        long old = gate.viewport(2560, 1600, 2);
        assertTrue(gate.useWindow(old));
        assertTrue(gate.live());
        gate.windowChanged(); // Destruction between isValid and native attach.
        assertFalse(gate.needsHandoff());
        assertFalse(gate.claimWindow());
        long next = gate.viewport(2560, 1600, 2);
        assertFalse(gate.claimWindow());
        gate.suspendedViewport();
        assertFalse(gate.useWindow(old));
        assertTrue(gate.useWindow(next));
        assertTrue(gate.claimWindow());
    }

    @Test public void aClaimedWindowNeedsHandoffEvenDuringPauseOrFailedActivation() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        assertTrue(gate.useWindow(gate.viewport(2400, 1440, 1.8f)));
        assertTrue(gate.claimWindow());
        gate.activityChanged();
        gate.windowChanged();
        assertTrue(gate.needsHandoff());
        gate.suspendedViewport();
        assertTrue(gate.needsHandoff());
        gate.detached();
        assertFalse(gate.needsHandoff());
        assertFalse(gate.claimWindow());
    }

    @Test public void zeroSizeSuspendsBeforeDetachAndRestoresEvenAtTheOriginalExtent() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        long original = gate.viewport(1280, 720, 2);
        assertTrue(gate.useWindow(original));
        gate.windowChanged();
        assertFalse(gate.live()); // A Choreographer callback may overtake the barrier.
        assertTrue(gate.acceptsCoordinates()); // Last old-layout packet is still real.
        long restored = gate.viewport(1280, 720, 2);
        gate.suspendedViewport();
        assertFalse(gate.acceptsCoordinates());
        assertFalse(gate.live());
        gate.resume(gate.activityChanged());
        assertFalse(gate.live());
        assertFalse(gate.useWindow(original));
        assertTrue(gate.useWindow(restored));
        assertTrue(gate.live());
        assertTrue(gate.acceptsCoordinates());
    }

    @Test public void aRejectedExtentWaitsForResizeWithoutRetryingIdleFrames() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        assertTrue(gate.useWindow(gate.viewport(10000, 720, 2)));
        assertFalse(gate.pauseIfUnconfigured(18)); // Acquire retry.
        assertFalse(gate.pauseIfUnconfigured(1));  // Submitted, idle.
        assertTrue(gate.live());
        assertTrue(gate.pauseIfUnconfigured(0));
        assertFalse(gate.live());
        assertFalse(gate.acceptsCoordinates());
        gate.resume(gate.activityChanged());
        assertTrue(gate.useWindow(gate.viewport(10000, 720, 2)));
        assertFalse(gate.live());
        assertTrue(gate.useWindow(gate.viewport(1440, 720, 2)));
        assertTrue(gate.live());
        assertTrue(gate.acceptsCoordinates());
    }

    @Test public void aSkippedRotationDoesNotInjectItsContactsIntoTheFinalScreen() {
        FrameGate gate = new FrameGate();
        long first = gate.viewport(1200, 800, 1.75f);
        assertFalse(gate.acceptsCoordinates());
        assertTrue(gate.useWindow(first));
        long portrait = gate.viewport(800, 1200, 1.75f);
        long restored = gate.viewport(1200, 800, 1.75f);
        assertNotEquals(first, restored);
        // Input before the rotation barrier is in the displayed space.
        assertTrue(gate.acceptsCoordinates());
        assertFalse(gate.useWindow(portrait));
        assertFalse(gate.acceptsCoordinates());
        assertTrue(gate.useWindow(restored));
        assertTrue(gate.acceptsCoordinates());
    }

    @Test public void redundantNotificationsKeepClicksButDensityAndSurfaceLifetimesAreDistinct() {
        FrameGate gate = new FrameGate();
        long first = gate.viewport(900, 600, 1);
        assertEquals(first, gate.viewport(900, 600, 1));
        assertTrue(gate.useWindow(first));
        long next = gate.viewport(900, 600, 1.5f);
        assertNotEquals(first, next);
        assertFalse(gate.useWindow(first)); // Old repeated configuration.
        assertTrue(gate.acceptsCoordinates());
        assertTrue(gate.useWindow(next));
        gate.windowChanged();
        assertNotEquals(next, gate.viewport(900, 600, 1.5f));
    }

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

    @Test public void delayedFramesRegisterBeforeTheRequestedBeatWithoutPolling() {
        FrameGate gate = new FrameGate();
        long start = 1_000_000_000L;
        assertEquals(9, gate.wakeDelay(24, start, start + 9_000_000));
        gate.refresh(120);
        assertEquals(8, gate.wakeDelay(14, start, start + 2_000_000));
        assertEquals(0, gate.wakeDelay(8, start, start + 2_000_000));
        assertEquals(-1, gate.wakeDelay(-1, start, start + 2_000_000));
        assertEquals(14, gate.wakeDelay(14, start, start - 1));
        assertEquals(14, gate.wakeDelay(14, start, start + 400_000_000));
        assertEquals(450, gate.wakeDelay(450, start, start + 2_000_000));
        gate.refresh(144);
        assertEquals(6, gate.wakeDelay(11, start, start + 2_000_000));
        for (float rate : new float[] {24, 59.94f, 60, 90, 120, 144, 240, 480}) {
            gate.refresh(rate);
            for (long ms = 0; ms <= 200; ms++) {
                for (long age = 0; age <= 50_000_000; age += 1_357_100) {
                    long wake = gate.wakeDelay(ms, start, start + age);
                    assertTrue(wake >= 0 && wake <= ms);
                    assertEquals(gate.nextVsync(ms), wake == 0);
                }
            }
        }
    }

    @Test public void frameReplyDoesNotTreatNativeAcquireRetryAsPresentation() {
        assertFalse(FrameGate.submitted(0));
        assertEquals(-1, FrameGate.next(0));
        assertTrue(FrameGate.submitted(1));
        assertEquals(-1, FrameGate.next(1));
        assertTrue(FrameGate.submitted(3));
        assertEquals(0, FrameGate.next(3));
        assertFalse(FrameGate.submitted(18));
        assertEquals(8, FrameGate.next(18));
        assertTrue(FrameGate.submitted(19));
        assertEquals(8, FrameGate.next(19));
        assertEquals(Integer.MAX_VALUE, FrameGate.next(4_294_967_297L));
    }

    @Test(timeout = 1000) public void aTerminatedOwnerCannotDeadlockSurfaceDestruction() {
        FrameGate.awaitRelease(new Thread(), new CountDownLatch(1));
    }
}
