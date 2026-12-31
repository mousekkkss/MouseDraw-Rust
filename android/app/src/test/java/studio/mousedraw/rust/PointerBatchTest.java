package studio.mousedraw.rust;

import android.view.MotionEvent;

import org.junit.Test;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.List;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.PointerBatch.*;

public class PointerBatchTest {
    private static final long PEN_ID = id(7, PEN, 0), FINGER_ID = id(7, FINGER, 0);
    private final List<ByteBuffer> rows = new ArrayList<>();
    private final PointerBatch batch = new PointerBatch((packet, owner) -> {
        assertTrue(packet.isDirect());
        assertEquals(ByteOrder.nativeOrder(), packet.order());
        assertEquals(0, packet.position() % 48);
        packet.flip();
        while (packet.hasRemaining()) {
            byte[] bytes = new byte[48];
            packet.get(bytes);
            rows.add(ByteBuffer.wrap(bytes).order(ByteOrder.nativeOrder()));
        }
        owner.recycle(packet);
    });

    private void sample(int phase, int source, long id, long time) {
        batch.sample(phase, source, phase == UP ? 0 : 1, id, time, 4, 5, 0.25f, 0, 0);
    }

    @Test public void windowTransferBeforePauseFlushesTheLastRealPenSampleExactlyOnce() {
        for (int source : new int[]{PEN, ERASER}) {
            rows.clear();
            sample(DOWN, source, PEN_ID, 40_000);
            batch.markStream(PEN_ID, 40);
            sample(MOVE, source, PEN_ID, 52_000);
            assertTrue(PointerStream.endPenOnWindowLoss(batch, MotionEvent.ACTION_CANCEL,
                    0, PEN_ID, () -> true));
            assertFalse(batch.contact());
            batch.cancelFamily(7, source, 60_000);
            batch.reset(); // Subsequent pause and focus changes are idempotent.
            assertEquals(2, rows.size());
            assertEquals(source << 8 | DOWN, rows.get(0).getInt(16));
            assertEquals(source << 8 | MOVE, rows.get(1).getInt(16));
            assertEquals(52_000, rows.get(1).getLong(8));
        }
    }

    @Test public void aFocusedPenStillRollsBackOnCancel() {
        sample(DOWN, PEN, PEN_ID, 40_000);
        sample(MOVE, PEN, PEN_ID, 52_000);
        assertFalse(PointerStream.endPenOnWindowLoss(batch, MotionEvent.ACTION_CANCEL,
                0, PEN_ID, () -> false));
        assertTrue(batch.contact());
        batch.cancelFamily(7, PEN, 60_000);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(PEN << 8 | CANCEL, rows.get(2).getInt(16));
        assertFalse(batch.contact());
    }

    @Test public void ordinarySamplesAndUnrelatedCancelsNeverQueryWindowFocus() {
        sample(DOWN, PEN, PEN_ID, 40_000);
        java.util.function.BooleanSupplier unexpected = () -> {
            throw new AssertionError("Unexpected focus query");
        };
        for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE,
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_POINTER_DOWN,
                MotionEvent.ACTION_HOVER_MOVE}) {
            assertFalse(PointerStream.endPenOnWindowLoss(batch, action, 0, PEN_ID, unexpected));
        }
        // penId may retain its previous value on a finger-only packet.
        assertFalse(PointerStream.endPenOnWindowLoss(batch, MotionEvent.ACTION_CANCEL,
                -1, PEN_ID, unexpected));
        assertFalse(PointerStream.endPenOnWindowLoss(batch, MotionEvent.ACTION_CANCEL,
                0, id(8, PEN, 0), unexpected));
        assertTrue(batch.active(PEN_ID));
        batch.reset();
        assertFalse(PointerStream.endPenOnWindowLoss(batch, MotionEvent.ACTION_CANCEL,
                0, PEN_ID, unexpected));
    }

    @Test public void lateTerminalFromPreviousStreamCannotEndOrCancelTheReusedPenId() {
        sample(DOWN, PEN, PEN_ID, 40_111);
        batch.markStream(PEN_ID, 40);
        sample(MOVE, PEN, PEN_ID, 50_800);
        batch.interrupt(); // no UP before the next contact
        long next = id(7, ERASER, 0);
        assertEquals(PEN_ID, next);
        sample(DOWN, ERASER, next, 61_234);
        batch.markStream(next, 61);
        for (int action : new int[]{MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP,
                MotionEvent.ACTION_CANCEL, MotionEvent.ACTION_MOVE,
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN}) {
            assertTrue(PointerStream.oldContact(batch, action, 7, PEN, 40));
        }
        assertTrue(batch.active(next));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_MOVE, 7, PEN, 61));
        sample(MOVE, ERASER, next, 67_000);
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_UP, 7, PEN, 61));
        // A driver returning an earlier event timestamp in the *same*
        // stream must still deliver the lift with the last valid axes.
        sample(UP, PEN, next, 65_000);
        batch.flush();
        assertEquals(5, rows.size());
        assertEquals(ERASER << 8 | UP, rows.get(4).getInt(16));
        assertEquals(67_000, rows.get(4).getLong(8));
        assertFalse(batch.contact());
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_UP, 7, PEN, 40));
    }

    @Test public void lateFingerFamilyCancelCannotTearDownThePinchAfterRotation() {
        long second = id(7, FINGER, 2);
        sample(DOWN, FINGER, FINGER_ID, 40_000);
        batch.markStream(FINGER_ID, 40);
        assertTrue(batch.endCoordinates());
        assertFalse(batch.contact());

        sample(DOWN, FINGER, FINGER_ID, 61_000);
        batch.markStream(FINGER_ID, 61);
        sample(DOWN, FINGER, second, 68_000);
        // The second pointer has the same downTime, not its eventTime.
        batch.markStream(second, 61);
        for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN,
                MotionEvent.ACTION_MOVE, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP,
                MotionEvent.ACTION_CANCEL}) {
            assertTrue(PointerStream.oldContact(batch, action, 7, FINGER, 40));
            assertFalse(PointerStream.oldContact(batch, action, 7, FINGER, 61));
            assertFalse(PointerStream.oldContact(batch, action, 7, FINGER, 0));
            assertFalse(PointerStream.oldContact(batch, action, 8, FINGER, 40));
            assertFalse(PointerStream.oldContact(batch, action, 7, PEN, 40));
            assertFalse(PointerStream.oldContact(batch, action, 7, MOUSE, 40));
        }
        sample(UP, FINGER, FINGER_ID, 70_000);
        assertTrue(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 7, FINGER, 40));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 7, FINGER, 62));
        sample(MOVE, FINGER, second, 71_000);
        batch.cancelFamily(7, FINGER, 72_000);
        batch.flush();
        assertEquals(6, rows.size());
        assertEquals(second, rows.get(5).getLong(0));
        assertEquals(FINGER << 8 | CANCEL, rows.get(5).getInt(16));
        assertFalse(batch.contact());
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 7, FINGER, 40));
    }

    @Test public void repeatedDownNeedsTheSameStreamToolTimeButtonsAndEveryOriginalAxis() {
        batch.sample(DOWN, PEN, 1, PEN_ID, 90_000, 4, 5, .25f, .4f, .2f, true);
        batch.markStream(PEN_ID, 90);
        batch.sample(MOVE, PEN, 1, PEN_ID, 90_000, 4.25f, 5, .25f, .4f, .2f, true);
        batch.sample(MOVE, PEN, 1, PEN_ID, 90_000, 4.25f, 5, .7f, .4f, .2f, true);
        assertTrue(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 0, 90_000, 1, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 91, 90_000, 1, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_001, 1, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, ERASER, 90, 90_000, 1, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 3, 4, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4.25f, 5, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5.1f, .25f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5, .7f, .4f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5, .25f, .5f, .2f));
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5, .25f, .4f, .3f));
        sample(UP, PEN, PEN_ID, 90_000);
        batch.flush();
        assertEquals(4, rows.size());
        assertEquals(4.25f, rows.get(1).getFloat(24), 0);
        assertEquals(.25f, rows.get(1).getFloat(32), 0);
        assertEquals(.7f, rows.get(2).getFloat(32), 0);
        assertFalse(batch.repeatedPenDown(PEN_ID, PEN, 90, 90_000, 1, 4, 5, .25f, .4f, .2f));
    }

    @Test public void perDeviceStreamTimeDoesNotFilterHoverButtonOrMatchingMillisecondEvents() {
        sample(DOWN, PEN, PEN_ID, 90_551);
        batch.markStream(PEN_ID, 90);
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 7, PEN, 90));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 7, PEN, 0));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_CANCEL, 8, PEN, 10));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_HOVER_ENTER, 7, PEN, 10));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_BUTTON_RELEASE, 7, PEN, 10));
        assertFalse(PointerStream.oldContact(batch, MotionEvent.ACTION_DOWN, 7, PEN, 91));
        batch.cancelFamily(7, PEN, 90_633);
        batch.flush();
        assertEquals(2, rows.size());
        assertEquals(CANCEL, rows.get(1).getInt(16));
        assertFalse(batch.contact());
    }

    @Test public void passiveHalfTurnRetiresTheLastCursorOnceInEveryTouchProfile() {
        for (int policy = 0; policy <= 5; policy++) {
            batch.policy(policy);
            for (int tool : new int[]{PEN, ERASER, MOUSE}) {
                rows.clear();
                long id = id(8, tool, 3);
                batch.sample(HOVER, tool, 2, id, 2291, 25.75f, 32, 0.6f, 0.3f, 0.8f, true);
                batch.sample(HOVER, tool, 2, id, 2294, 27.25f, 36, 0.9f, 0.5f, 1.2f, true);
                batch.flush();
                assertFalse(batch.endCoordinates());
                assertFalse(batch.endCoordinates());
                assertEquals(3, rows.size());
                ByteBuffer last = rows.get(1), exit = rows.get(2);
                assertEquals(id, exit.getLong(0));
                assertEquals(2294, exit.getLong(8));
                assertEquals(1 << 16 | tool << 8 | LEAVE, exit.getInt(16));
                assertEquals(0, exit.getInt(20));
                assertEquals(0, exit.getFloat(32), 0);
                for (int axis : new int[]{24, 28, 36, 40, 44}) {
                    assertEquals(last.getFloat(axis), exit.getFloat(axis), 0);
                }
            }
        }
    }

    @Test public void retiringAfterARealLiftDoesNotRewritePressureOrReplayHistory() {
        batch.sample(DOWN, ERASER, 3, PEN_ID, 501, 11, 20, 0.3f, 0.1f, 0.7f);
        batch.sample(MOVE, ERASER, 3, PEN_ID, 502, 13, 21, 0.7f, 0.2f, 0.7f);
        batch.sample(MOVE, ERASER, 3, PEN_ID, 502, 13, 21, 0.8f, 0.2f, 0.7f);
        batch.sample(UP, PEN, 2, PEN_ID, 503, 14, 22, 0.4f, 0.3f, 0.7f);
        assertFalse(batch.endCoordinates());
        assertFalse(batch.endCoordinates());
        assertEquals(5, rows.size());
        float[] pressures = {0.3f, 0.7f, 0.8f, 0.4f, 0};
        int[] phases = {DOWN, MOVE, MOVE, UP, LEAVE};
        for (int i = 0; i < rows.size(); i++) {
            assertEquals(ERASER << 8 | phases[i], rows.get(i).getInt(16));
            assertEquals(pressures[i], rows.get(i).getFloat(32), 0);
        }
        assertEquals(2, rows.get(3).getInt(20));
        assertEquals(0, rows.get(4).getInt(20));
        assertEquals(503, rows.get(4).getLong(8));
    }

    @Test public void systemExitCancelledContactAndFingerLiftsDoNotProduceExtraLeaves() {
        sample(HOVER, PEN, PEN_ID, 170);
        sample(LEAVE, PEN, PEN_ID, 180);
        assertFalse(batch.endCoordinates());
        sample(DOWN, FINGER, FINGER_ID, 181);
        sample(UP, FINGER, FINGER_ID, 182);
        assertFalse(batch.endCoordinates());
        sample(DOWN, PEN, PEN_ID, 183);
        sample(CANCEL, PEN, PEN_ID, 184);
        assertFalse(batch.endCoordinates());
        sample(HOVER, PEN, PEN_ID, 185);
        sample(DOWN, PEN, PEN_ID, 186);
        assertTrue(batch.endCoordinates());
        assertFalse(batch.endCoordinates());
        assertEquals(8, rows.size());
        assertEquals(LEAVE, rows.get(1).getInt(16));
        assertEquals(DOWN, rows.get(7).getInt(16));
    }

    @Test public void halfTurnFlushesRealPointsAndRejectsTheTailInNewCoordinates() {
        ViewportChange viewport = new ViewportChange();
        viewport.update(1440, 960, 2);
        assertFalse(viewport.displayChanged(0, 1));
        sample(DOWN, PEN, PEN_ID, 500);
        batch.sample(MOVE, PEN, 3, PEN_ID, 760, 5.25f, 10, 0.65f, 0.4f, 0);
        assertFalse(viewport.displayChanged(0, 1));
        assertTrue(batch.contact());
        assertTrue(viewport.displayChanged(0, 3));
        assertTrue(batch.endCoordinates());
        assertEquals(2, rows.size());
        assertEquals(5.25f, rows.get(1).getFloat(24), 0);
        assertEquals(0.65f, rows.get(1).getFloat(32), 0);
        assertFalse(batch.contact());
        batch.sample(MOVE, PEN, 1, PEN_ID, 820, 1435, 950, 0.6f, 0, 0);
        sample(UP, PEN, PEN_ID, 840);
        sample(DOWN, PEN, PEN_ID, 1000);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(DOWN, rows.get(2).getInt(16));
        assertEquals(0, rows.get(2).getFloat(44), 0);
    }

    @Test public void staleAndMalformedLiftsUseTheLastRealAxesAndReleasePressureAndButtons() {
        batch.sample(DOWN, ERASER, 3, PEN_ID, 7000, 21, 31, 0.8f, 0.5f, 0, true);
        batch.sample(UP, PEN, 2, PEN_ID, 6000, 99, 77, 1, 0.7f, 2);
        batch.sample(DOWN, PEN, 1, PEN_ID, 7500, 25, 35, 0.4f, 0.48f, 0.7f);
        batch.sample(UP, PEN, 2, PEN_ID, 7800, Float.NaN, 44, 1, 0.9f, 1);
        sample(DOWN, PEN, PEN_ID, 8000);
        batch.flush();
        assertEquals(5, rows.size());
        assertEquals(1 << 16 | ERASER << 8 | UP, rows.get(1).getInt(16));
        assertEquals(7000, rows.get(1).getLong(8));
        assertEquals(7800, rows.get(3).getLong(8));
        for (int i : new int[]{1, 3}) {
            ByteBuffer last = rows.get(i - 1), lift = rows.get(i);
            for (int axis : new int[]{24, 28, 36, 40, 44}) {
                assertEquals(last.getFloat(axis), lift.getFloat(axis), 0);
            }
            assertEquals(0, lift.getFloat(32), 0);
            assertEquals(0, lift.getInt(20));
        }
        assertEquals(rows.get(2).getFloat(44), rows.get(4).getFloat(44), 0);
    }

    @Test public void sustainedInputPreservesSubpixelsAndEqualTimestampsAcrossBuffers() {
        long start = 1L << 44;
        sample(DOWN, PEN, PEN_ID, start);
        for (int i = 0; i < 300; i++) {
            batch.sample(MOVE, PEN, 11, PEN_ID, start + i / 2,
                    i + 0.125f, -0.5f, i / 300f, 0.4f, (float) Math.PI / 2);
        }
        batch.sample(UP, PEN, 0, PEN_ID, start + 151, 300, 0, 0, 0, 1);
        batch.flush();
        assertEquals(302, rows.size());
        for (int i = 0; i < 300; i++) {
            ByteBuffer row = rows.get(i + 1);
            assertEquals(PEN_ID, row.getLong(0));
            assertEquals(start + i / 2, row.getLong(8));
            assertEquals(MOVE, row.getInt(16));
            assertEquals(11, row.getInt(20));
            assertEquals(i + 0.125f, row.getFloat(24), 0);
            assertEquals(-0.5f, row.getFloat(28), 0);
            assertEquals(i / 300f, row.getFloat(32), 0);
            assertEquals(0.4f, row.getFloat(36), 1e-5);
            assertEquals(0, row.getFloat(40), 1e-5);
        }
        assertEquals(UP, rows.get(301).getInt(16));
        assertEquals(0, rows.get(301).getFloat(32), 0);
        assertFalse(batch.active(PEN_ID));
    }

    @Test public void rejectedFingerCannotEndARealStylusWithTheSamePointerNumber() {
        assertNotEquals(PEN_ID, FINGER_ID);
        sample(DOWN, FINGER, FINGER_ID, 0);
        sample(DOWN, PEN, PEN_ID, 10);
        sample(DOWN, FINGER, FINGER_ID, 200_000);
        sample(CANCEL, FINGER, FINGER_ID, 200_010);
        assertTrue(batch.active(PEN_ID));
        sample(UP, PEN, PEN_ID, 230_000);
        sample(DOWN, FINGER, FINGER_ID, 230_001);
        sample(MOVE, FINGER, FINGER_ID, 750_000);
        sample(DOWN, FINGER, FINGER_ID, 800_000);
        batch.flush();
        assertEquals(5, rows.size());
        assertEquals(FINGER << 8 | CANCEL, rows.get(1).getInt(16));
        assertEquals(DOWN, rows.get(2).getInt(16));
        assertEquals(UP, rows.get(3).getInt(16));
        assertEquals(FINGER << 8 | DOWN, rows.get(4).getInt(16));
    }

    @Test public void hoverPenLiftAndCancelHaveDistinctSemantics() {
        batch.sample(HOVER, PEN, 2, PEN_ID, 0, 15, 2, 0, 0.5f, 0);
        assertFalse(batch.active(PEN_ID));
        sample(DOWN, ERASER, PEN_ID, 15);
        batch.sample(CANCEL, ERASER, 0, PEN_ID, 16, Float.NaN, Float.NaN, 0, 0, Float.NaN);
        sample(UP, ERASER, PEN_ID, 17);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(HOVER, rows.get(0).getInt(16));
        assertEquals(-Math.PI / 2, rows.get(1).getFloat(44), 1e-5);
        assertEquals(ERASER << 8 | CANCEL, rows.get(2).getInt(16));
        assertEquals(4, rows.get(2).getFloat(24), 0);
        assertFalse(batch.active(PEN_ID));
    }

    @Test public void pauseDoesNotSynthesizeCancellationOrReplayOldMoves() {
        sample(DOWN, PEN, PEN_ID, 0);
        batch.flush();
        batch.reset();
        sample(MOVE, PEN, PEN_ID, 1);
        sample(UP, PEN, PEN_ID, 2);
        batch.flush();
        assertEquals(1, rows.size());
        assertFalse(batch.active(PEN_ID));
    }

    @Test public void penReclassificationAtLiftDoesNotOrphanAnEraserContact() {
        sample(DOWN, ERASER, PEN_ID, 0);
        sample(UP, PEN, PEN_ID, 2);
        batch.flush();
        assertEquals(ERASER << 8 | DOWN, rows.get(0).getInt(16));
        assertEquals(ERASER << 8 | UP, rows.get(1).getInt(16));
        assertFalse(batch.active(PEN_ID));
    }

    @Test public void renderThreadHoldsExclusiveOwnershipUntilRecycle() {
        List<ByteBuffer> outstanding = new ArrayList<>();
        PointerBatch async = new PointerBatch((packet, owner) -> outstanding.add(packet));
        for (int i = 0; i < 3; i++) {
            async.sample(HOVER, MOUSE, 0, id(8, MOUSE, 0), i, 0, 0, 0, 0, 0);
            async.flush();
        }
        for (int i = 0; i < 3; i++) assertEquals(i, outstanding.get(i).getLong(8));
        async.recycle(outstanding.get(1));
        async.sample(HOVER, MOUSE, 0, id(8, MOUSE, 0), 4, 0, 0, 0, 0, 0);
        async.flush();
        assertSame(outstanding.get(1), outstanding.get(3));
        assertEquals(0, outstanding.get(0).getLong(8));
    }

    @Test public void screenOrientationUsesPositiveXAndPreservesUprightDirectionOnlyForTheSamePen() {
        float half = (float) (Math.PI / 2);
        batch.sample(DOWN, PEN, 1, PEN_ID, 0, 10, 10, 0.5f, 0.4f, 0);
        batch.sample(MOVE, PEN, 1, PEN_ID, 1, 11, 10, 0.5f, 0.4f, half);
        batch.sample(MOVE, PEN, 1, PEN_ID, 2, 12, 10, 0.5f, 0.4f, 2 * half);
        batch.sample(MOVE, PEN, 1, PEN_ID, 3, 13, 10, 0.5f, 0.4f, -half);
        batch.sample(UP, PEN, 0, PEN_ID, 4, 14, 10, 0, 0, Float.NaN);
        sample(DOWN, PEN, id(8, PEN, 0), 5);
        batch.flush();
        assertEquals(-0.4f, rows.get(0).getFloat(40), 1e-5);
        assertEquals(0.4f, rows.get(1).getFloat(36), 1e-5);
        assertEquals(0.4f, rows.get(2).getFloat(40), 1e-5);
        assertEquals(-0.4f, rows.get(3).getFloat(36), 1e-5);
        assertEquals(rows.get(3).getFloat(44), rows.get(4).getFloat(44), 0);
        assertEquals(0, rows.get(5).getFloat(44), 0);
    }

    @Test public void duplicateHistoryCannotRewindAnAlreadyDeliveredStrokeOrLeaveAContactBehind() {
        sample(DOWN, PEN, PEN_ID, 2000);
        batch.sample(MOVE, PEN, 1, PEN_ID, 4500, 13, 15, 0.6f, 0, 0);
        batch.sample(MOVE, PEN, 1, PEN_ID, 3300, 9, 10, 0.4f, 0, 0);
        assertFalse(batch.orphan(PEN_ID, 3000, false));
        assertFalse(batch.orphan(id(9, PEN, 0), 5000, false));
        assertTrue(batch.orphan(PEN_ID, 5000, false));
        assertTrue(batch.orphan(PEN_ID, 4500, true));
        batch.sample(UP, PEN, 0, PEN_ID, 4400, 9, 9, 1, 0, 0);
        batch.sample(HOVER, PEN, 0, PEN_ID, 6000, 15, 19, 1, 0, 0);
        batch.flush();
        assertEquals(4, rows.size());
        assertFalse(batch.contact());
        assertEquals(4500, rows.get(2).getLong(8));
        assertEquals(13, rows.get(2).getFloat(24), 0);
        assertEquals(0, rows.get(3).getFloat(32), 0);
    }

    @Test public void malformedPenDownCannotCancelAnExistingFingerOrPoisonThePalmTimer() {
        sample(DOWN, FINGER, FINGER_ID, 0);
        batch.sample(DOWN, PEN, 1, PEN_ID, 10, Float.NaN, 0, 0.6f, 0, 0);
        assertTrue(batch.active(FINGER_ID));
        assertFalse(batch.active(PEN_ID));
        sample(UP, FINGER, FINGER_ID, 11);
        sample(DOWN, FINGER, FINGER_ID, 12);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(FINGER << 8 | DOWN, rows.get(2).getInt(16));
    }

    @Test public void familyCancellationCleansMissingTouchesWithoutStoppingAnotherDevice() {
        long finger = id(5, FINGER, 4), other = id(6, FINGER, 4), pen = id(5, PEN, 4);
        sample(DOWN, FINGER, finger, 100);
        sample(DOWN, FINGER, id(5, FINGER, 5), 102);
        sample(DOWN, FINGER, other, 103);
        assertTrue(batch.hasFinger(5));
        batch.cancelFamily(5, FINGER, 90);
        assertFalse(batch.hasFinger(5));
        assertTrue(batch.hasFinger(6));
        sample(DOWN, ERASER, pen, 111);
        batch.cancelFamily(5, FINGER, 120);
        assertTrue(batch.active(pen));
        batch.cancelFamily(5, PEN, 130);
        assertFalse(batch.contact());
        batch.flush();
        assertEquals(8, rows.size());
        assertEquals(FINGER << 8 | CANCEL, rows.get(3).getInt(16));
        assertEquals(102, rows.get(3).getLong(8));
        assertEquals(ERASER << 8 | CANCEL, rows.get(7).getInt(16));
    }

    @Test public void workbenchAllowsImmediatePinchButRejectsOnlyNewBroadTouchesNearThePen() {
        batch.policy(3);
        sample(DOWN, PEN, PEN_ID, 1000);
        sample(DOWN, FINGER, FINGER_ID, 1010);
        assertFalse(batch.active(FINGER_ID));
        sample(UP, PEN, PEN_ID, 2000);
        sample(DOWN, FINGER, FINGER_ID, 2010);
        assertTrue(batch.active(FINGER_ID));
        assertTrue(batch.recentPen(361999));
        assertFalse(batch.recentPen(362000));
        assertFalse(batch.rejectBroad(DOWN, 68, 68, 2));
        assertTrue(batch.rejectBroad(DOWN, 70, 70, 2));
        assertTrue(batch.rejectBroad(DOWN, 100, 60, 2));
        assertFalse(batch.rejectBroad(DOWN, 100, 0, 2));
        assertFalse(batch.rejectBroad(MOVE, 200, 150, 2));
        batch.reset();
        sample(HOVER, PEN, PEN_ID, 500000);
        assertFalse(batch.recentPen(860000));
    }

    @Test public void studioTimeGateDoesNotRenewOnHoverAndDisabledGuardsKeepPenOwnership() {
        batch.policy(5);
        sample(DOWN, PEN, PEN_ID, 1000);
        sample(UP, PEN, PEN_ID, 2000);
        sample(HOVER, PEN, PEN_ID, 141900);
        sample(DOWN, FINGER, FINGER_ID, 141999);
        assertFalse(batch.active(FINGER_ID));
        sample(DOWN, FINGER, FINGER_ID, 142000);
        assertTrue(batch.active(FINGER_ID));
        assertFalse(batch.recentPen(142000));
        for (int disabled : new int[]{0, 2, 4}) {
            batch.policy(disabled);
            batch.reset();
            sample(DOWN, PEN, PEN_ID, 200000);
            sample(DOWN, FINGER, FINGER_ID, 200010);
            assertFalse(batch.active(FINGER_ID));
            sample(UP, PEN, PEN_ID, 210000);
            sample(DOWN, FINGER, FINGER_ID, 210001);
            assertTrue(batch.active(FINGER_ID));
            assertFalse(batch.recentPen(210002));
            assertFalse(batch.rejectBroad(DOWN, 300, 160, 1));
        }
    }

    @Test public void shortPalmGuardAndBroaderContactGuardHaveDifferentWindows() {
        sample(DOWN, PEN, PEN_ID, 100);
        sample(UP, PEN, PEN_ID, 200);
        sample(DOWN, FINGER, FINGER_ID, 140_199);
        assertFalse(batch.active(FINGER_ID));
        sample(DOWN, FINGER, FINGER_ID, 140_200);
        assertTrue(batch.active(FINGER_ID));
        assertTrue(batch.recentPen(700_199));
        assertFalse(batch.recentPen(700_200));
        assertFalse(batch.recentPen(199));
        assertFalse(broadTouch(180, 0, 1));
        assertFalse(broadTouch(200, 120, 2));
        assertFalse(broadTouch(Float.NaN, 150, 1));
        assertFalse(broadTouch(200, 160, 0));
        assertTrue(broadTouch(300, 200, 2));
    }

    @Test public void hoverDoesNotKeepPostponingOrdinaryPanAndPinch() {
        long second = id(7, FINGER, 1);
        sample(HOVER, PEN, PEN_ID, 100);
        sample(DOWN, FINGER, FINGER_ID, 101);
        assertTrue(batch.active(FINGER_ID));
        sample(DOWN, PEN, PEN_ID, 102);
        assertFalse(batch.active(FINGER_ID));
        sample(DOWN, FINGER, FINGER_ID, 180_000);
        assertFalse(batch.active(FINGER_ID));
        sample(UP, PEN, PEN_ID, 200_000);
        for (int t = 208_000; t < 340_000; t += 8_000) sample(HOVER, PEN, PEN_ID, t);
        sample(DOWN, FINGER, FINGER_ID, 339_999);
        assertFalse(batch.active(FINGER_ID));
        sample(DOWN, FINGER, FINGER_ID, 340_000);
        sample(LEAVE, PEN, PEN_ID, 340_001);
        sample(DOWN, FINGER, second, 340_002);
        assertTrue(batch.active(FINGER_ID));
        assertTrue(batch.active(second));
        // The larger contact-area check continues to use proximity.
        assertTrue(batch.recentPen(1_040_000));
        assertFalse(batch.recentPen(1_040_001));
        sample(DOWN, ERASER, PEN_ID, 1_040_002);
        assertTrue(batch.active(PEN_ID));
        assertFalse(batch.active(FINGER_ID));
        assertFalse(batch.active(second));
        batch.reset();
        sample(DOWN, FINGER, FINGER_ID, 1_040_003);
        assertTrue(batch.active(FINGER_ID));
    }

    @Test public void aLateHoverCannotRewindTheLastReliableAzimuth() {
        batch.sample(DOWN, PEN, 1, PEN_ID, 1000, 11, 12, 0.2f, 0.5f, 0);
        assertFalse(batch.lostPen(2_500_999));
        assertTrue(batch.lostPen(2_501_000));
        sample(UP, PEN, PEN_ID, 1200);
        batch.sample(HOVER, PEN, 0, PEN_ID, 1100, 5, 8, 0, 0.4f, 1);
        sample(DOWN, PEN, PEN_ID, 1300);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(-Math.PI / 2, rows.get(2).getFloat(44), 1e-5);
    }

    @Test public void aLowerResolutionFallbackRetainsContactsInTheSameMillisecond() {
        sample(DOWN, PEN, PEN_ID, 4998);
        assertEquals(3000, batch.roundedPenTime(7, 3000));
        assertEquals(4000, batch.roundedPenTime(8, 4000));
        assertEquals(5000, batch.roundedPenTime(7, 5000));
        long next = batch.roundedPenTime(7, 4000);
        assertEquals(4998, next);
        batch.sample(MOVE, PEN, 1, PEN_ID, next, 7, 8, 0.8f, 0, 0);
        batch.sample(UP, PEN, 0, PEN_ID, next, 9, 10, 0, 0, 0);
        batch.flush();
        assertEquals(3, rows.size());
        assertEquals(7, rows.get(1).getFloat(24), 0);
        assertEquals(9, rows.get(2).getFloat(24), 0);
    }

    @Test public void orphanHoverDoesNotReplayOldAzimuthOrForgetTheRecentPalmGuard() {
        batch.sample(DOWN, PEN, 1, PEN_ID, 2000, 11, 10, 0.5f, 0.4f, 0);
        batch.sample(MOVE, PEN, 1, PEN_ID, 3000, 13, 14, 0.8f, 0.3f, 0);
        assertTrue(batch.staleHover(7, 3000));
        assertTrue(batch.orphan(PEN_ID, 4100, false));
        batch.interrupt();
        assertFalse(batch.contact());
        assertTrue(batch.recentPen(4100));
        assertTrue(batch.staleHover(7, 2400));
        assertFalse(batch.staleHover(7, 4100));
        batch.sample(HOVER, PEN, 0, PEN_ID, 2400, 110, 90, 0, 0.6f, 1);
        batch.sample(HOVER, PEN, 0, PEN_ID, 4100, 14, 15, 0, 0, 0);
        sample(DOWN, FINGER, FINGER_ID, 5100);
        assertFalse(batch.active(FINGER_ID));
        sample(DOWN, PEN, PEN_ID, 6000);
        batch.flush();
        assertEquals(4, rows.size());
        assertEquals(HOVER, rows.get(2).getInt(16));
        assertEquals(-Math.PI / 2, rows.get(2).getFloat(44), 1e-5);
        assertEquals(rows.get(2).getFloat(44), rows.get(3).getFloat(44), 0);
        batch.reset();
        sample(DOWN, PEN, PEN_ID, 9000);
        batch.flush();
        assertEquals(0, rows.get(4).getFloat(44), 0);
    }

    @Test public void eachRecordReportsItsOwnTimestampResolutionInsideAMergedPacket() {
        batch.sample(DOWN, PEN, 1, PEN_ID, 1000, 2, 3, 0.3f, 0, 0, true);
        batch.sample(MOVE, PEN, 1, PEN_ID, 1275, 3, 4, 0.8f, 0, 0, false);
        batch.sample(UP, PEN, 0, PEN_ID, 2000, 4, 5, 0, 0, 0, true);
        batch.flush();
        assertEquals((1 << 16) | DOWN, rows.get(0).getInt(16));
        assertEquals(MOVE, rows.get(1).getInt(16));
        assertEquals((1 << 16) | UP, rows.get(2).getInt(16));
        assertEquals(1275, rows.get(1).getLong(8));
    }
}
