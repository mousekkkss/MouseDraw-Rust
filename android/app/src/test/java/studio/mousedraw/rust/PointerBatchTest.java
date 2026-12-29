package studio.mousedraw.rust;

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
}
