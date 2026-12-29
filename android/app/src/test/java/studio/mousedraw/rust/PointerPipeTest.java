package studio.mousedraw.rust;

import org.junit.Test;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.PointerBatch.*;

public class PointerPipeTest {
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
}
