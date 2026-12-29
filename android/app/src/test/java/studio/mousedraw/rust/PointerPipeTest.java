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
                pipe.barrier();
                inbox.add(() -> times.add(-1L));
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
}
