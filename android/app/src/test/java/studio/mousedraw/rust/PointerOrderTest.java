package studio.mousedraw.rust;

import android.view.KeyEvent;
import android.view.MotionEvent;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.PointerBatch.*;

public class PointerOrderTest {
    private static List<String> frame(int action, int at, int count, int history, boolean rejected) {
        List<String> result = new ArrayList<>();
        PointerOrder.emit(result, (rows, index, slot, phase) -> rows.add(index + "/" + slot + "/" + phase),
                action, at, count, history, rejected);
        return result;
    }

    @Test public void timeMajorHistoryPrecedesTheLivePositionForEachPointer() {
        assertEquals(Arrays.asList("0/0/1","1/0/1","0/1/1","1/1/1","0/-1/1","1/-1/1"),
                frame(MotionEvent.ACTION_MOVE, 0, 2, 2, false));
        assertEquals(Arrays.asList("0/0/4","0/1/4","0/-1/4"),
                frame(MotionEvent.ACTION_HOVER_MOVE, 0, 1, 2, false));
        assertEquals(Arrays.asList("0/0/1","0/1/1","0/-1/2"),
                frame(MotionEvent.ACTION_UP, 0, 1, 2, false));
        assertTrue(frame(MotionEvent.ACTION_UP, 1, 1, 2, false).isEmpty());
    }

    @Test public void duplicateInspectionMatchesTheNextDownWithoutChangingTheBarrelLatch() {
        StylusButtons buttons = new StylusButtons();
        int primary = MotionEvent.BUTTON_STYLUS_PRIMARY;
        assertTrue(buttons.key(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, 3, true));
        assertEquals(3, buttons.peekPenDown(3, primary));
        assertEquals(3, buttons.bits(3, PEN, DOWN, 0));
        assertEquals(3, buttons.bits(3, PEN, MOVE, primary));
        assertEquals(1, buttons.peekPenDown(3, 0));
        // A rejected preview must not remove the actual held key.
        assertEquals(3, buttons.bits(3, PEN, MOVE, primary));
        assertEquals(1, buttons.bits(3, PEN, DOWN, 0));
        assertEquals(9, buttons.peekPenDown(3, MotionEvent.BUTTON_STYLUS_SECONDARY));
    }

    @Test public void staleButtonSnapshotCannotConfirmOrReleaseAnExplicitPress() {
        PointerBatch batch = new PointerBatch((bytes, owner) -> owner.recycle(bytes));
        StylusButtons state = new StylusButtons();
        long pen = id(3, PEN, 2);
        int held = MotionEvent.BUTTON_STYLUS_PRIMARY;
        assertTrue(state.action(held, 3, true));
        int mask = PointerStream.snapshot(batch, state, PEN, DOWN, pen, 5000, 0);
        assertEquals(3, mask);
        batch.sample(DOWN, PEN, mask, pen, 5000, 1, 2, 0.5f, 0.2f, 0);
        // The old packet must not turn a key-only latch into a confirmed
        // snapshot, which would release the button on the next zero mask.
        assertEquals(-1, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 4000, held));
        assertEquals(3, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 5000, 0));
        assertEquals(3, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 5000, held));
        assertEquals(-1, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 4100, 0));
        assertEquals(-1, PointerStream.snapshot(batch, state, PEN, HOVER, pen, 4200, 0));
        assertEquals(1, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 5100, 0));
        batch.reset();
        assertEquals(-1, PointerStream.snapshot(batch, state, PEN, MOVE, pen, 5200, held));
    }

    @Test public void rejectedPalmNeverReplaysItsHistoryOrRemovesPenHistory() {
        assertEquals(Arrays.asList("0/0/1","0/1/1","0/-1/1","1/-1/0"),
                frame(MotionEvent.ACTION_POINTER_DOWN, 1, 2, 2, false));
        assertEquals(Arrays.asList("0/0/1","0/1/1","0/-1/1","1/-1/3"),
                frame(MotionEvent.ACTION_POINTER_UP, 1, 2, 2, true));
        assertEquals(Arrays.asList("0/-1/3","1/-1/3"),
                frame(MotionEvent.ACTION_CANCEL, 0, 2, 2, true));
        assertTrue(frame(MotionEvent.ACTION_BUTTON_PRESS, 0, 1, 0, false).isEmpty());
    }

    @Test public void independentKeyAndMotionReportsDoNotStickOrLeakAcrossDevices() {
        StylusButtons state = new StylusButtons();
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, 3, true));
        assertTrue(state.action(MotionEvent.BUTTON_STYLUS_PRIMARY, 3, true));
        assertEquals(3, state.bits(3, PEN, DOWN, 0));
        assertEquals(1, state.bits(4, PEN, DOWN, 0));
        assertEquals(1, state.bits(3, FINGER, DOWN, MotionEvent.BUTTON_STYLUS_PRIMARY));
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, 4, false));
        assertEquals(2, state.bits(3, PEN, HOVER, 0));
        assertTrue(state.action(MotionEvent.BUTTON_STYLUS_PRIMARY, 3, false));
        assertEquals(1, state.bits(3, PEN, MOVE, 0));
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY, 3, true));
        assertEquals(9, state.bits(3, PEN, DOWN, 0));
        assertEquals(0, state.bits(3, PEN, LEAVE, 0));
        state.reset();
        assertEquals(0, state.bits(3, PEN, HOVER, 0));
        assertFalse(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL, 3, true));
        assertFalse(state.key(KeyEvent.KEYCODE_BACK, 3, true));
    }

    @Test public void mouseButtonsAndPenSecondaryAliasesAreDistinct() {
        StylusButtons state = new StylusButtons();
        assertEquals(2, state.bits(3, MOUSE, DOWN, MotionEvent.BUTTON_SECONDARY));
        assertEquals(5, state.bits(3, MOUSE, MOVE, MotionEvent.BUTTON_PRIMARY | MotionEvent.BUTTON_TERTIARY));
        assertEquals(9, state.bits(3, PEN, DOWN,
                MotionEvent.BUTTON_SECONDARY | MotionEvent.BUTTON_STYLUS_SECONDARY));
        assertEquals(11, state.bits(3, PEN, MOVE,
                MotionEvent.BUTTON_STYLUS_PRIMARY | MotionEvent.BUTTON_STYLUS_SECONDARY));
        assertEquals(0, state.bits(3, PEN, CANCEL, MotionEvent.BUTTON_STYLUS_PRIMARY));
        assertEquals(1, state.bits(3, PEN, DOWN, 0));
    }

    @Test public void pointerIndexCanChangeAtThePreciseInstantAPalmLifts() {
        assertEquals(List.of("1/0/1", "2/0/1", "1/-1/1", "2/-1/1", "0/-1/3"),
                frame(MotionEvent.ACTION_POINTER_UP, 0, 3, 1, true));
        assertEquals(List.of("0/0/1", "1/0/1", "0/-1/1", "1/-1/2"),
                frame(MotionEvent.ACTION_POINTER_UP, 1, 2, 1, false));
        assertEquals(List.of("0/-1/3"), frame(MotionEvent.ACTION_CANCEL, 0, 1, 5, false));
        assertEquals(List.of("0/-1/3"), frame(MotionEvent.ACTION_UP, 0, 1, 5, true));
    }

    @Test public void missingButtonReleaseIsRecoveredOnlyForSnapshotCapablePens() {
        StylusButtons state = new StylusButtons();
        assertTrue(state.action(MotionEvent.BUTTON_STYLUS_PRIMARY, 5, true));
        assertEquals(3, state.bits(5, PEN, DOWN, MotionEvent.BUTTON_STYLUS_PRIMARY));
        assertEquals(1, state.bits(5, PEN, MOVE, 0));
        assertEquals(1, state.bits(5, PEN, DOWN, 0));
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY, 5, true));
        state.cancel(6);
        for (int i = 0; i < 8; i++) assertEquals(9, state.bits(5, PEN, MOVE, 0));
        state.cancel(5);
        assertEquals(1, state.bits(5, PEN, MOVE, 0));
    }

    @Test public void concurrentStylusKeysRemainOnTheirOwnDevicesUntilAnExplicitRelease() {
        StylusButtons state = new StylusButtons();
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, 3, true));
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY, 4, true));
        assertTrue(state.action(MotionEvent.BUTTON_STYLUS_PRIMARY, 5, true, FINGER));
        assertFalse(state.action(MotionEvent.BUTTON_SECONDARY, 6, true, MOUSE));
        assertEquals(3, state.bits(3, PEN, DOWN, 0));
        assertEquals(9, state.bits(4, PEN, DOWN, 0));
        assertEquals(3, state.bits(5, PEN, DOWN, 0));
        state.cancel(4);
        assertEquals(1, state.bits(4, PEN, DOWN, 0));
        assertEquals(3, state.bits(3, PEN, MOVE, 0));
        assertEquals(3, state.bits(5, PEN, MOVE, 0));
        state.reset();
        assertEquals(1, state.bits(3, PEN, MOVE, 0));
        assertEquals(1, state.bits(5, PEN, MOVE, 0));
    }

    @Test public void leaveCanMeanContactOrTheEndOfAMotionButtonStream() {
        StylusButtons state = new StylusButtons();
        assertTrue(state.action(MotionEvent.BUTTON_STYLUS_SECONDARY, 3, true));
        assertEquals(0, state.bits(3, PEN, LEAVE, 0));
        assertEquals(9, state.bits(3, PEN, DOWN, 0));
        assertEquals(8, state.bits(3, PEN, UP, 0));
        assertEquals(0, state.bits(3, PEN, LEAVE, 0));
        assertEquals(0, state.bits(3, PEN, HOVER, 0));
        assertEquals(1, state.bits(3, PEN, DOWN, 0));
        assertTrue(state.key(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, 3, true));
        assertEquals(0, state.bits(3, PEN, LEAVE, 0));
        assertEquals(2, state.bits(3, PEN, HOVER, 0));
        assertEquals(0, state.bits(3, PEN, CANCEL, 0));
        assertEquals(1, state.bits(3, PEN, DOWN, 0));
    }
}
