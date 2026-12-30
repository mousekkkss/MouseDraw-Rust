package studio.mousedraw.rust;

import android.view.MotionEvent;

import org.junit.Test;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.PointerBatch.*;

public class PenSamplesTest {
    @Test public void optionalNativeReadsAreBoundedAndLeaveSingleModernEventsInJava() {
        assertFalse(PenSamples.useful(30, 7));
        assertTrue(PenSamples.useful(31, 0));
        assertTrue(PenSamples.useful(33, 127));
        assertFalse(PenSamples.useful(33, 128));
        assertFalse(PenSamples.useful(34, 0));
        assertFalse(PenSamples.useful(34, 1));
        assertTrue(PenSamples.useful(36, 2));
        assertFalse(PenSamples.useful(36, Integer.MAX_VALUE));
        assertFalse(PenSamples.useful(36, -1));
    }

    private static void put(PenSamples pen, int i, long time, float x, float pressure) {
        int row = i * PenSamples.STRIDE;
        ByteBuffer bytes = pen.data;
        bytes.putLong(row, time);
        bytes.putFloat(row + 8, x);
        bytes.putFloat(row + 12, 9.25f);
        bytes.putFloat(row + 16, pressure);
        bytes.putFloat(row + 20, 0.5f);
        bytes.putFloat(row + 24, 0);
    }

    @Test public void mismatchedCoordinatesClockOrSlotCannotExposePriorScratchData() {
        PenSamples pen = new PenSamples();
        put(pen, 0, 1999, 4.125f, 0.5f);
        assertTrue(pen.select(2, 0, 1, 4.125f, 9.25f));
        assertEquals(0, pen.offset(2, -1));
        assertEquals(-1, pen.offset(1, -1));
        assertEquals(-1, pen.offset(2, 0));
        assertEquals(-1, pen.offset(2, -2));
        assertFalse(pen.select(2, 0, 2, 4.125f, 9.25f));
        assertEquals(-1, pen.offset(2, -1));
        assertFalse(pen.select(2, 0, 1, 4.25f, 9.25f));
        assertFalse(pen.select(2, 0, 1, 4.125f, 10.25f));
        assertFalse(pen.select(2, 0, 1, Float.NaN, 9.25f));
        assertFalse(pen.select(2, 128, 1, 4.125f, 9.25f));
    }

    @Test public void coalescedPenSamplesAndAPalmReleaseUseOneOrderedRoute() {
        PenSamples pen = new PenSamples();
        put(pen, 0, 2101, 4.125f, 0.1f);
        put(pen, 1, 2101, 5.375f, 0.4f);
        put(pen, 2, 2147, 6.625f, 0.65f);
        assertTrue(pen.select(1, 2, 2, 6.625f, 9.25f));
        List<Long> times = new ArrayList<>();
        List<Float> pressures = new ArrayList<>();
        List<Float> positions = new ArrayList<>();
        PointerBatch batch = new PointerBatch((bytes, owner) -> {
            for (int i = 0; i < bytes.position(); i += STRIDE) {
                times.add(bytes.getLong(i + 8));
                positions.add(bytes.getFloat(i + 24));
                pressures.add(bytes.getFloat(i + 32));
                if (bytes.getInt(i + 16) == MOVE) assertEquals(-0.5f, bytes.getFloat(i + 40), 1e-5f);
            }
            owner.recycle(bytes);
        });
        long pointer = id(10, PEN, 3);
        batch.sample(DOWN, PEN, 1, pointer, 1900, 2, 3, 0.2f, 0, 0);
        PointerOrder.emit(pen, (input, index, history, phase) -> {
            int offset = input.offset(index, history);
            if (index == 1) {
                assertTrue(offset >= 0);
                input.emit(batch, offset, phase, PEN, 1, pointer, input.data.getLong(offset));
            } else {
                assertEquals(-1, offset);
                assertEquals(CANCEL, phase);
                batch.sample(phase, FINGER, 0, id(10, FINGER, 3), 2147, 0, 0, 1, 0, 0);
            }
        }, MotionEvent.ACTION_POINTER_UP, 0, 2, 2, true);
        assertTrue(batch.active(pointer));
        put(pen, 0, 2150, 6.75f, 0);
        assertTrue(pen.select(0, 0, 2, 6.75f, 9.25f));
        int lift = pen.offset(0, -1);
        pen.emit(batch, lift, UP, PEN, 0, pointer, pen.data.getLong(lift));
        batch.flush();
        assertEquals(List.of(1900L, 2101L, 2101L, 2147L, 2150L), times);
        assertEquals(List.of(0.2f, 0.1f, 0.4f, 0.65f, 0f), pressures);
        assertEquals(List.of(2f, 4.125f, 5.375f, 6.625f, 6.75f), positions);
    }
}
