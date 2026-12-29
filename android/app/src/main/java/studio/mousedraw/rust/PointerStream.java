package studio.mousedraw.rust;

import android.os.Build;
import android.view.MotionEvent;

import static studio.mousedraw.rust.PointerBatch.*;

/** Translates the MotionEvent history into one ordered native buffer per batch. */
final class PointerStream {
    private final RenderLoop render;
    private final PointerBatch batch;

    PointerStream(RenderLoop render) {
        this.render = render;
        this.batch = new PointerBatch(render::submit);
    }

    void reset() { batch.reset(); }

    private static int tool(MotionEvent e, int index) {
        return switch (e.getToolType(index)) {
            case MotionEvent.TOOL_TYPE_STYLUS -> PEN;
            case MotionEvent.TOOL_TYPE_ERASER -> ERASER;
            case MotionEvent.TOOL_TYPE_MOUSE -> MOUSE;
            default -> FINGER;
        };
    }

    private static long id(MotionEvent e, int index, int source) {
        return PointerBatch.id(e.getDeviceId(), source, e.getPointerId(index));
    }

    private static long micros(MotionEvent e, int history) {
        if (Build.VERSION.SDK_INT >= 34) {
            return (history < 0 ? e.getEventTimeNanos() : e.getHistoricalEventTimeNanos(history)) / 1000;
        }
        return 1000L * (history < 0 ? e.getEventTime() : e.getHistoricalEventTime(history));
    }

    private static float axis(MotionEvent e, int index, int history, int axis) {
        return history < 0 ? e.getAxisValue(axis, index) : e.getHistoricalAxisValue(axis, index, history);
    }

    private static int buttons(MotionEvent e, int phase, int source) {
        int pressed = e.getButtonState();
        int bits = 0;
        if ((phase == DOWN || phase == MOVE) && (source != MOUSE ||
                (pressed & MotionEvent.BUTTON_PRIMARY) != 0 || pressed == 0)) bits = 1;
        if ((pressed & (MotionEvent.BUTTON_SECONDARY | MotionEvent.BUTTON_STYLUS_PRIMARY)) != 0) bits |= 2;
        if ((pressed & MotionEvent.BUTTON_TERTIARY) != 0) bits |= 4;
        if ((pressed & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0) bits |= 8;
        return bits;
    }

    private void sample(MotionEvent e, int index, int history, int phase) {
        int source = tool(e, index);
        boolean pen = source <= ERASER;
        batch.sample(phase, source, buttons(e, phase, source), id(e, index, source), micros(e, history),
                axis(e, index, history, MotionEvent.AXIS_X), axis(e, index, history, MotionEvent.AXIS_Y),
                pen ? axis(e, index, history, MotionEvent.AXIS_PRESSURE) : 1,
                pen ? axis(e, index, history, MotionEvent.AXIS_TILT) : 0,
                pen ? axis(e, index, history, MotionEvent.AXIS_ORIENTATION) : 0);
    }

    boolean accept(MotionEvent e) {
        int at = e.getActionIndex();
        switch (e.getActionMasked()) {
            case MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> sample(e, at, -1, DOWN);
            case MotionEvent.ACTION_MOVE, MotionEvent.ACTION_HOVER_MOVE -> {
                int phase = e.getActionMasked() == MotionEvent.ACTION_MOVE ? MOVE : HOVER;
                // History is time-major, including all fingers participating in a pinch.
                for (int h = 0; h <= e.getHistorySize(); h++) {
                    int history = h < e.getHistorySize() ? h : -1;
                    for (int i = 0; i < e.getPointerCount(); i++) sample(e, i, history, phase);
                }
            }
            case MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                boolean cancelled = (e.getFlags() & MotionEvent.FLAG_CANCELED) != 0;
                if (!cancelled) {
                    for (int i = 0; i < e.getHistorySize(); i++) sample(e, at, i, MOVE);
                }
                sample(e, at, -1, cancelled ? CANCEL : UP);
            }
            case MotionEvent.ACTION_CANCEL -> {
                // A system interruption can end a real pen contact without
                // a final sample. Preserve received points, never the predicted tail.
                if ((e.getFlags() & MotionEvent.FLAG_CANCELED) == 0) {
                    for (int i = 0; i < e.getPointerCount(); i++) {
                        int source = tool(e, i);
                        if (source <= ERASER && batch.active(id(e, i, source))) {
                            batch.reset();
                            render.controls(RenderLoop.INTERRUPTED);
                            return true;
                        }
                    }
                }
                for (int i = 0; i < e.getPointerCount(); i++) sample(e, i, -1, CANCEL);
            }
            case MotionEvent.ACTION_HOVER_ENTER -> sample(e, at, -1, HOVER);
            case MotionEvent.ACTION_HOVER_EXIT -> sample(e, at, -1, LEAVE);
            case MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> {
                int phase = batch.active(id(e, at, tool(e, at))) ? MOVE : HOVER;
                sample(e, at, -1, phase);
            }
            case MotionEvent.ACTION_SCROLL -> render.scroll(e.getX(), e.getY(),
                    e.getAxisValue(MotionEvent.AXIS_HSCROLL) * 42,
                    e.getAxisValue(MotionEvent.AXIS_VSCROLL) * 42);
            default -> { return false; }
        }
        batch.flush();
        return true;
    }
}
