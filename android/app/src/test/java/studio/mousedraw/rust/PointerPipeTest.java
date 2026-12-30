package studio.mousedraw.rust;

import android.view.MotionEvent;

import org.junit.Test;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.PointerBatch.*;

public class PointerPipeTest {
    @Test public void destroyAndRecreateKeepsTheOldTailAndNeverReplaysAnEarlierPacket() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        long old = gate.viewport(2560, 1600, 2.125f);
        assertTrue(gate.useWindow(old));
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        List<Long> events = new ArrayList<>();
        List<Long> rejected = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, bytes -> {
            List<Long> target = gate.acceptsCoordinates() ? events : rejected;
            for (int i = 0; i < bytes.position(); i += STRIDE) {
                target.add(bytes.getLong(i + 8));
            }
        });
        PointerBatch source = new PointerBatch(pipe);
        long pen = id(7, PEN, 0);
        for (int i = 0; i < 660; i++) {
            source.sample(i == 0 ? DOWN : MOVE, PEN, 1, pen, i, i, 40, .65f, 0, 0);
        }
        // Vsync takes four of five full buffers ahead of their Handler tasks.
        assertEquals(4, pipe.beforeFrame());
        assertEquals(512, events.size());
        assertTrue(source.endCoordinates()); // Flushes the final partial buffer.
        assertTrue(pipe.barrier(() -> events.add(-1L))); // Interrupted
        gate.windowChanged();
        assertFalse(gate.live());
        assertTrue(gate.acceptsCoordinates()); // The old tail is still in flight.
        assertTrue(pipe.barrier(() -> {
            gate.suspendedViewport();
            events.add(-2L); // Native release
        }));

        // A late packet must not sneak into the next identical viewport.
        PointerBatch stale = new PointerBatch(pipe);
        stale.sample(HOVER, PEN, 0, pen, 730, 4, 4, 0, 0, 0);
        stale.flush();
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(662, events.size());
        for (int i = 0; i < 660; i++) assertEquals((long) i, events.get(i).longValue());
        assertEquals(List.of(-1L, -2L), events.subList(660, 662));
        assertEquals(List.of(730L), rejected);
        assertFalse(gate.acceptsCoordinates());

        long replacement = gate.viewport(2560, 1600, 2.125f);
        assertNotEquals(old, replacement);
        assertTrue(pipe.barrier(() -> assertTrue(gate.useWindow(replacement))));
        source.sample(UP, PEN, 0, pen, 750, 4, 4, 0, 0, 0); // Old id has no active contact.
        source.sample(DOWN, PEN, 1, pen, 760, 16, 16, .4f, 0, 0);
        source.sample(UP, PEN, 0, pen, 761, 18, 16, .2f, 0, 0);
        source.flush();
        assertEquals(0, pipe.beforeFrame());
        inbox.remove().run();
        assertTrue(gate.live());
        assertEquals(1, pipe.beforeFrame());
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(List.of(760L, 761L), events.subList(662, events.size()));
        assertEquals(List.of(730L), rejected);
    }

    @Test public void delayedRendererBatchesWithoutDroppingOrCrossingAnEventBarrier() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        List<Long> times = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, buffer -> {
            for (int offset = 0; offset < buffer.position(); offset += STRIDE) {
                times.add(buffer.getLong(offset + 8));
            }
        });
        PointerBatch source = new PointerBatch(pipe);
        for (int i = 0; i < 300; i++) {
            if (i == 60) {
                assertTrue(pipe.barrier(() -> times.add(-1L)));
            }
            source.sample(HOVER, PEN, 0, 7, i, 10, 10, 0, 0, 0);
            source.flush();
        }
        assertEquals(4, inbox.size());
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(301, times.size());
        assertEquals(Long.valueOf(-1), times.remove(60));
        for (int i = 0; i < 300; i++) assertEquals(i, times.get(i).longValue());
    }

    @Test public void nativeReaderNeverReceivesNewSamplesInItsCurrentBuffer() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        PointerBatch[] source = new PointerBatch[1];
        List<Long> read = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, buffer -> {
            read.add(buffer.getLong(8));
            if (read.size() == 1) {
                source[0].sample(MOVE, PEN, 1, 7, 42, 3, 2, 1, 0, 0);
                source[0].flush();
            }
            assertEquals(STRIDE, buffer.position());
        });
        source[0] = new PointerBatch(pipe);
        source[0].sample(DOWN, PEN, 1, 7, 41, 2, 1, 1, 0, 0);
        source[0].flush();
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(List.of(41L, 42L), read);
    }

    @Test public void earlierFrameTakesReadyInputExactlyOnceAndCannotSkipAResize() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        List<Long> delivered = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, buffer -> delivered.add(buffer.getLong(8)));
        PointerBatch source = new PointerBatch(pipe);
        source.sample(DOWN, PEN, 1, 7, 40, 0, 0, 1, 0, 0);
        source.flush();
        assertTrue(pipe.barrier(() -> delivered.add(-1L)));
        source.sample(MOVE, PEN, 1, 7, 41, 1, 1, 1, 0, 0);
        source.flush();
        assertTrue(pipe.barrier(() -> delivered.add(-2L)));
        source.sample(UP, PEN, 0, 7, 42, 2, 2, 0, 0, 0);
        source.flush();
        assertEquals(1, pipe.beforeFrame());
        assertEquals(0, pipe.beforeFrame());
        inbox.remove().run(); // stale message belonging to the first point
        assertEquals(List.of(40L), delivered);
        inbox.remove().run(); // viewport
        assertEquals(1, pipe.beforeFrame());
        assertEquals(List.of(40L, -1L, 41L), delivered);
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(List.of(40L, -1L, 41L, -2L, 42L), delivered);
    }

    @Test public void aLargeHistoryCannotStarvePresentationOrLoseTheEndOfTheStroke() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        List<Long> samples = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, bytes -> {
            for (int i = 0; i < bytes.position(); i += STRIDE) samples.add(bytes.getLong(i + 8));
        });
        PointerBatch source = new PointerBatch(pipe);
        for (int i = 0; i <= 1500; i++) {
            source.sample(i == 0 ? DOWN : i == 1500 ? UP : MOVE, PEN, 1, 4, i, i, 13, 1, 0, 0);
        }
        source.flush();
        assertEquals(4, pipe.beforeFrame());
        assertEquals(512, samples.size());
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(1501, samples.size());
        for (int i = 0; i <= 1500; i++) assertEquals((long) i, samples.get(i).longValue());
    }

    @Test public void newEventsDuringFrameReadWaitForTheNextPass() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        PointerBatch[] source = new PointerBatch[1];
        List<Long> samples = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, bytes -> {
            samples.add(bytes.getLong(8));
            if (samples.size() == 1) {
                source[0].sample(UP, PEN, 0, 4, 102, 8, 9, 0, 0, 0);
                source[0].flush();
            }
        });
        source[0] = new PointerBatch(pipe);
        source[0].sample(DOWN, PEN, 1, 4, 101, 6, 7, 1, 0, 0);
        source[0].flush();
        assertEquals(1, pipe.beforeFrame());
        assertEquals(List.of(101L), samples);
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(List.of(101L, 102L), samples);
    }

    @Test public void shortMarksKeepAllLiftHistoryEvenAtTheSameMillisecondAsAnotherStroke() {
        ArrayDeque<Runnable> inbox = new ArrayDeque<>();
        List<Integer> phases = new ArrayList<>();
        List<Float> pressure = new ArrayList<>();
        List<Float> x = new ArrayList<>();
        PointerPipe pipe = new PointerPipe(inbox::add, bytes -> {
            for (int i = 0; i < bytes.position(); i += STRIDE) {
                assertEquals(7298, bytes.getLong(i + 8));
                phases.add(bytes.getInt(i + 16) & 255);
                pressure.add(bytes.getFloat(i + 32));
                x.add(bytes.getFloat(i + 24));
            }
        });
        long pointer = id(5, PEN, 0);
        PointerBatch source = new PointerBatch(pipe);
        source.sample(DOWN, PEN, 1, pointer, 7298, 1, 9, .24f, .25f, 0);
        source.flush();
        source.sample(UP, PEN, 0, pointer, 7298, 1.5f, 9, 0, 0, 0);
        source.flush();
        long time = source.roundedPenTime(5, 7000);
        source.sample(DOWN, PEN, 1, pointer, time, 5, 9, .19f, .3f, 1, true);
        source.flush();
        float[] values = {.7f, .92f, .4f, 0};
        assertTrue(PointerOrder.emit(values, (history, index, slot, phase) -> {
            int i = slot == -1 ? history.length - 1 : slot;
            source.sample(phase, PEN, phase == UP ? 0 : 1, pointer, time,
                    5.25f + i * .25f, 9, history[i], .3f, 1, true);
        }, MotionEvent.ACTION_UP, 0, 1, 3, false));
        source.flush();
        assertFalse(source.contact());
        assertEquals(1, pipe.beforeFrame());
        while (!inbox.isEmpty()) inbox.remove().run();
        assertEquals(List.of(DOWN, UP, DOWN, MOVE, MOVE, MOVE, UP), phases);
        assertEquals(List.of(.24f, 0f, .19f, .7f, .92f, .4f, 0f), pressure);
        assertEquals(List.of(1f, 1.5f, 5f, 5.25f, 5.5f, 5.75f, 6f), x);
    }
}
