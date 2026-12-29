package studio.mousedraw.rust;

import android.os.Build;
import android.view.InputDevice;
import android.view.MotionEvent;

import static studio.mousedraw.rust.PointerBatch.*;

/** Translates the MotionEvent history into one ordered native buffer per batch. */
final class PointerStream implements PointerOrder.Sink<MotionEvent> {
    private final RenderLoop render;
    private final PointerBatch batch;
    private final StylusButtons buttons = new StylusButtons();

    PointerStream(RenderLoop render) {
        this.render = render;
        this.batch = new PointerBatch(render::submit);
    }

    boolean contact() { return batch.contact(); }

    void reset() {
        batch.reset();
        buttons.reset();
    }

    boolean stylusKey(int code, int device, boolean down) {
        return buttons.key(code, device, down);
    }

    private static int tool(MotionEvent e, int index) {
        return switch (e.getToolType(index)) {
            case MotionEvent.TOOL_TYPE_STYLUS -> PEN;
            case MotionEvent.TOOL_TYPE_ERASER -> ERASER;
            case MotionEvent.TOOL_TYPE_MOUSE -> MOUSE;
            case MotionEvent.TOOL_TYPE_UNKNOWN -> e.isFromSource(InputDevice.SOURCE_STYLUS)
                    ? PEN : e.isFromSource(InputDevice.SOURCE_MOUSE) ? MOUSE : FINGER;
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

    @Override public void sample(MotionEvent e, int index, int history, int phase) {
        int source = tool(e, index);
        boolean pen = source <= ERASER;
        int mask = buttons.bits(e.getDeviceId(), source, phase, e.getButtonState());
        batch.sample(phase, source, mask, id(e, index, source), micros(e, history),
                axis(e, index, history, MotionEvent.AXIS_X), axis(e, index, history, MotionEvent.AXIS_Y),
                pen ? axis(e, index, history, MotionEvent.AXIS_PRESSURE) : 1,
                pen ? axis(e, index, history, MotionEvent.AXIS_TILT) : 0,
                pen ? axis(e, index, history, MotionEvent.AXIS_ORIENTATION) : 0);
        if (pen && phase == CANCEL) buttons.reset();
    }

    private void interrupt() {
        batch.reset();
        render.controls(RenderLoop.INTERRUPTED);
    }

    boolean accept(MotionEvent e) {
        int action = e.getActionMasked(), at = e.getActionIndex(), count = e.getPointerCount();
        if (at < 0 || at >= count) return false;
        int source = tool(e, at);
        boolean rejected = (e.getFlags() & MotionEvent.FLAG_CANCELED) != 0;
        switch (action) {
            case MotionEvent.ACTION_SCROLL -> {
                render.scroll(e.getX(), e.getY(), e.getAxisValue(MotionEvent.AXIS_HSCROLL) * 42,
                        e.getAxisValue(MotionEvent.AXIS_VSCROLL) * 42);
                return true;
            }
            case MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> {
                // A side button is not a new position or a pressure sample.
                // The mapper uses the held state on the next actual point.
                if (source <= ERASER) {
                    return buttons.action(e.getActionButton(), e.getDeviceId(),
                            action == MotionEvent.ACTION_BUTTON_PRESS);
                }
                return false;
            }
            case MotionEvent.ACTION_CANCEL -> {
                if (!rejected) {
                    for (int i = 0; i < count; i++) {
                        int family = tool(e, i);
                        if (family <= ERASER && batch.active(id(e, i, family))) {
                            buttons.reset();
                            interrupt();
                            return true;
                        }
                    }
                }
            }
            case MotionEvent.ACTION_DOWN, MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                // Some digitizers resume hover after leaving their sensing area
                // without an UP. Keep the last real contact, never paint a
                // synthetic segment to the new hover or down coordinates.
                if (source <= ERASER && batch.orphan(id(e, at, source), micros(e, -1),
                        action == MotionEvent.ACTION_DOWN)) interrupt();
            }
            default -> { }
        }
        boolean accepted = PointerOrder.emit(e, this, action, at, count, e.getHistorySize(), rejected);
        batch.flush();
        return accepted;
    }
}
