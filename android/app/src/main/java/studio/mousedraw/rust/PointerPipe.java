package studio.mousedraw.rust;

import java.nio.ByteBuffer;
import java.util.function.Consumer;

/**
 * If a render pass is busy, adjacent pointer packets can share one JNI call.
 * A lifecycle, keyboard or file event always seals the preceding packet. The
 * render thread relinquishes the queue lock before entering native code.
 */
final class PointerPipe implements PointerBatch.Sink {
    private final Consumer<Runnable> enqueue;
    private final Consumer<ByteBuffer> consume;
    private ByteBuffer tail;

    PointerPipe(Consumer<Runnable> enqueue, Consumer<ByteBuffer> consume) {
        this.enqueue = enqueue;
        this.consume = consume;
    }

    synchronized void barrier() { tail = null; }

    @Override public synchronized void submit(ByteBuffer buffer, PointerBatch owner) {
        if (tail != null && buffer.position() <= tail.remaining()) {
            buffer.flip();
            tail.put(buffer);
            owner.recycle(buffer);
            return;
        }
        tail = buffer;
        enqueue.accept(() -> {
            synchronized (this) {
                if (tail == buffer) tail = null;
            }
            try {
                consume.accept(buffer);
            } finally {
                owner.recycle(buffer);
            }
        });
    }
}
