package studio.mousedraw.rust;

import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.function.Consumer;
import java.util.function.Predicate;

/**
 * A frame callback can run ahead of ordinary Handler messages. It may borrow
 * ready input at its start, but never overtake a key, window or lifecycle event.
 * The queue lock is never held across JNI or while recycling buffers.
 */
final class PointerPipe implements PointerBatch.Sink {
    private final Predicate<Runnable> enqueue;
    private final Consumer<ByteBuffer> consume;
    private static final int FRAME_PACKETS = 4;
    private static final class Pending {
        final ByteBuffer bytes;
        final PointerBatch owner;
        final long epoch;
        Pending(ByteBuffer bytes, PointerBatch owner, long epoch) {
            this.bytes = bytes;
            this.owner = owner;
            this.epoch = epoch;
        }
    }

    private final ArrayDeque<Pending> pending = new ArrayDeque<>();
    private final Runnable dispatch = this::take;
    private long enqueued;
    private long reached; // Render thread only.

    PointerPipe(Predicate<Runnable> enqueue, Consumer<ByteBuffer> consume) {
        this.enqueue = enqueue;
        this.consume = consume;
    }

    // An import result can come from the document worker at the same time
    // as UI input. Serialize epoch selection with posting, not with rendering.
    synchronized boolean barrier(Runnable event) {
        long serial = ++enqueued;
        boolean posted = enqueue.test(() -> {
            reached = serial;
            event.run();
        });
        if (!posted) enqueued--;
        return posted;
    }

    @Override public synchronized void submit(ByteBuffer buffer, PointerBatch owner) {
        boolean folded;
        Pending added = null;
        synchronized (pending) {
            Pending tail = pending.peekLast();
            folded = tail != null && tail.epoch == enqueued && buffer.position() <= tail.bytes.remaining();
            if (folded) {
                buffer.flip();
                tail.bytes.put(buffer);
            } else {
                added = new Pending(buffer, owner, enqueued);
                pending.addLast(added);
            }
        }
        if (folded) owner.recycle(buffer);
        else if (!enqueue.test(dispatch)) {
            synchronized (pending) {
                if (!pending.removeLastOccurrence(added)) return;
            }
            owner.recycle(buffer);
        }
    }

    private boolean take() {
        Pending packet;
        synchronized (pending) {
            packet = pending.peekFirst();
            // A stale Handler callback whose packet was already delivered by
            // a frame must not dispatch a packet from a later UI epoch.
            if (packet == null || packet.epoch != reached) return false;
            pending.removeFirst();
        }
        try {
            consume.accept(packet.bytes);
        } finally {
            packet.owner.recycle(packet.bytes);
        }
        return true;
    }

    int beforeFrame() {
        int limit;
        synchronized (pending) {
            limit = Math.min(FRAME_PACKETS, pending.size());
        }
        // Snapshot and cap work: even a continuously writing pen must let
        // this frame present. The queued callbacks own everything left over.
        int count = 0;
        while (count < limit && take()) count++;
        return count;
    }
}
