package studio.mousedraw.rust;

import android.os.Build;
import android.view.MotionEvent;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * One reusable scratch buffer, private to the UI dispatcher. Native code reads
 * the very same MotionEvent, once. The render queue only sees PointerBatch.
 */
final class PenSamples {
    static final int STRIDE = 32, ROWS = 128;
    private static volatile boolean enabled;
    final ByteBuffer data = ByteBuffer.allocateDirect(STRIDE * ROWS).order(ByteOrder.nativeOrder());
    private int selected = -1, live;

    // Resolve optional symbols once on the render thread, never during a stroke.
    static void install() {
        if (Build.VERSION.SDK_INT < 31) return;
        try {
            enabled = available();
        } catch (RuntimeException | LinkageError unavailable) {
            enabled = false;
        }
    }

    static boolean useful(int sdk, int history) {
        // API 31–33 expose sub-ms timestamps only through the NDK. For
        // newer systems a single unbuffered point is cheaper to read in Java.
        return sdk >= 31 && history >= 0 && history < ROWS && (sdk < 34 || history >= 2);
    }

    void capture(MotionEvent e, int index, int history) {
        selected = -1;
        if (!enabled || index < 0 || !useful(Build.VERSION.SDK_INT, history)) return;
        try {
            if (read(e, index, history, data)) {
                select(index, history, e.getEventTime(), e.getX(index), e.getY(index));
            }
        } catch (RuntimeException | LinkageError unavailable) {
            enabled = false;
        }
    }

    // A vendor may apply different display transforms to Java and NDK
    // coordinates. If either clock or location differs, use Java throughout.
    boolean select(int index, int history, long millis, float x, float y) {
        selected = -1;
        if (index < 0 || history < 0 || history >= ROWS) return false;
        int offset = history * STRIDE;
        if (!Float.isFinite(x) || !Float.isFinite(y)
                || data.getLong(offset) / 1000 != millis
                || data.getFloat(offset + 8) != x || data.getFloat(offset + 12) != y) return false;
        selected = index;
        live = offset;
        return true;
    }

    int offset(int index, int history) {
        if (selected < 0 || index != selected) return -1;
        if (history == -1) return live;
        return history >= 0 && history < live / STRIDE ? history * STRIDE : -1;
    }

    void emit(PointerBatch output, int offset, int phase, int source, int buttons, long id) {
        output.sample(phase, source, buttons, id, data.getLong(offset),
                data.getFloat(offset + 8), data.getFloat(offset + 12),
                data.getFloat(offset + 16), data.getFloat(offset + 20), data.getFloat(offset + 24));
    }

    private static native boolean available();
    private static native boolean read(MotionEvent event, int index, int history, ByteBuffer into);
}
