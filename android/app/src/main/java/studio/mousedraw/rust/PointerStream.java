package studio.mousedraw.rust;

import android.os.Build;
import android.view.InputDevice;
import android.view.MotionEvent;
import java.util.function.BooleanSupplier;

import static studio.mousedraw.rust.PointerBatch.*;

/** Translates the MotionEvent history into one ordered native buffer per batch. */
final class PointerStream implements PointerOrder.Sink<MotionEvent> {
    private final RenderLoop render;
    private final PointerBatch batch;
    private final BooleanSupplier windowLostFocus;
    private final StylusButtons buttons = new StylusButtons();
    private final PenSamples samples = new PenSamples();
    private int device, buttonState, penIndex, penTool;
    private long penId;
    private float density = 1;

    PointerStream(RenderLoop render, BooleanSupplier windowLostFocus) {
        this.render = render;
        this.windowLostFocus = windowLostFocus;
        this.batch = new PointerBatch(render::submit);
    }

    boolean contact() { return batch.contact(); }
    void policy(int packed) { batch.policy(packed); }

    void density(float value) {
        density = Float.isFinite(value) && value > 0 ? value : 1;
    }

    static boolean immediate(MotionEvent e) {
        int index = e.getActionIndex();
        return index >= 0 && index < e.getPointerCount() && tool(e, index) != FINGER;
    }

    void reset() {
        batch.reset();
        buttons.reset();
    }

    boolean endCoordinates() {
        buttons.reset();
        return batch.endCoordinates();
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

    private static long javaMicros(MotionEvent e, int history) {
        if (Build.VERSION.SDK_INT >= 34) {
            return (history < 0 ? e.getEventTimeNanos() : e.getHistoricalEventTimeNanos(history)) / 1000;
        }
        return 1000L * (history < 0 ? e.getEventTime() : e.getHistoricalEventTime(history));
    }

    private static float axis(MotionEvent e, int index, int history, int axis) {
        return history < 0 ? e.getAxisValue(axis, index) : e.getHistoricalAxisValue(axis, index, history);
    }

    private void prepare(MotionEvent e, int at, int source, int count, int history, int action) {
        device = e.getDeviceId();
        buttonState = e.getButtonState();
        penIndex = source <= ERASER ? at : -1;
        penTool = source;
        // The active pen can move from pointer index 1 to 0 as a palm lifts.
        // Cache indices only for the lifetime of this particular event.
        if (penIndex < 0 && count > 1) {
            for (int i = 0; i < count; i++) {
                if (i == at) continue;
                int candidate = tool(e, i);
                if (candidate <= ERASER) {
                    penIndex = i;
                    penTool = candidate;
                    break;
                }
            }
        }
        if (penIndex >= 0) penId = id(e, penIndex, penTool);
        samples.capture(e, action == MotionEvent.ACTION_CANCEL ? -1 : penIndex, history);
    }

    @Override public void sample(MotionEvent e, int index, int history, int phase) {
        int source = index == penIndex ? penTool : tool(e, index);
        boolean pen = source <= ERASER;
        long pointer = index == penIndex ? penId : PointerBatch.id(device, source, e.getPointerId(index));
        int offset = samples.offset(index, history);
        long time = offset < 0 ? javaMicros(e, history) : samples.data.getLong(offset);
        if (pen && offset < 0 && Build.VERSION.SDK_INT < 34) time = batch.roundedPenTime(device, time);
        int mask = snapshot(batch, buttons, source, phase, pointer, time, buttonState);
        if (mask < 0) return;
        if (offset >= 0) {
            samples.emit(batch, offset, phase, source, mask, pointer, time);
            return;
        }
        if (source == FINGER && (phase == DOWN || phase == MOVE)) {
            if (phase == DOWN && e.getActionMasked() == MotionEvent.ACTION_POINTER_DOWN
                    && !batch.hasFinger(device)) return;
            if (batch.recentPen(time) && e.isFromSource(InputDevice.SOURCE_TOUCHSCREEN)
                    && batch.rejectBroad(phase, axis(e, index, history, MotionEvent.AXIS_TOUCH_MAJOR),
                    axis(e, index, history, MotionEvent.AXIS_TOUCH_MINOR), density)) {
                batch.sample(CANCEL, FINGER, 0, pointer, time, Float.NaN, Float.NaN, 0, 0, 0);
                return;
            }
        }
        batch.sample(phase, source, mask, pointer, time,
                axis(e, index, history, MotionEvent.AXIS_X), axis(e, index, history, MotionEvent.AXIS_Y),
                pen ? axis(e, index, history, MotionEvent.AXIS_PRESSURE) : 1,
                pen ? axis(e, index, history, MotionEvent.AXIS_TILT) : 0,
                pen ? axis(e, index, history, MotionEvent.AXIS_ORIENTATION) : 0, Build.VERSION.SDK_INT < 34);
    }

    static int snapshot(PointerBatch batch, StylusButtons buttons, int source, int phase,
                        long pointer, long time, int state) {
        int device = (int) (pointer >> 32);
        // Filter before applying the snapshot: an earlier move with an
        // empty mask cannot release a button confirmed by a later sample.
        if (source <= ERASER) {
            if ((phase == HOVER || phase == LEAVE) && batch.staleHover(device, time)) return -1;
            if (phase == MOVE && batch.stalePenMove(pointer, time)) return -1;
        }
        return buttons.bits(device, source, phase, state);
    }

    private void interrupt() {
        batch.interrupt();
        render.controls(RenderLoop.INTERRUPTED);
    }

    // Called after the stream-age checks. A task switch ends the last real
    // pen segment even when its CANCEL beats the lifecycle callbacks. Never
    // turn a rejected pointer-up or a different device's cancel into ink.
    static boolean endPenOnWindowLoss(PointerBatch batch, int action, int penIndex,
                                      long penId, BooleanSupplier windowLostFocus) {
        if (action != MotionEvent.ACTION_CANCEL || penIndex < 0 || !batch.active(penId)) return false;
        if (!windowLostFocus.getAsBoolean()) return false;
        return batch.endCoordinates();
    }

    static boolean oldContact(PointerBatch batch, int action, int device, int source, long downMillis) {
        return switch (action) {
            case MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_MOVE,
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_CANCEL ->
                    batch.olderStream(device, source, downMillis);
            default -> false;
        };
    }

    private boolean repeatedDown(MotionEvent e, int at, int source) {
        int offset = samples.offset(at, -1);
        long time = offset < 0 ? javaMicros(e, -1) : samples.data.getLong(offset);
        return batch.repeatedPenDown(penId, source, e.getDownTime(), time,
                buttons.peekPenDown(device, buttonState), e.getX(at), e.getY(at),
                e.getPressure(at), e.getAxisValue(MotionEvent.AXIS_TILT, at), e.getOrientation(at));
    }

    boolean accept(MotionEvent e) {
        int action = e.getActionMasked(), at = e.getActionIndex(), count = e.getPointerCount();
        if (at < 0 || at >= count) return false;
        int source = tool(e, at);
        boolean rejected = (e.getFlags() & MotionEvent.FLAG_CANCELED) != 0;
        int history = e.getHistorySize();
        if (action != MotionEvent.ACTION_SCROLL && action != MotionEvent.ACTION_BUTTON_PRESS
                && action != MotionEvent.ACTION_BUTTON_RELEASE) {
            prepare(e, at, source, count, history, action);
            // Reuse of a pointer ID must not let a delayed UP/CANCEL end
            // the new stroke. Reject before orphan recovery, button latches
            // and family cancellation. Equal/unknown times remain valid.
            if (batch.contact()) {
                long downTime = e.getDownTime();
                if (oldContact(batch, action, device, source, downTime)) return true;
                // A family cancellation can name only a finger, even in a
                // packet carrying historical samples for an active pen.
                if (penIndex >= 0 && source > ERASER
                        && oldContact(batch, action, device, penTool, downTime)) return true;
                if (endPenOnWindowLoss(batch, action, penIndex, penId, windowLostFocus)) {
                    buttons.reset();
                    render.controls(RenderLoop.INTERRUPTED);
                    return true;
                }
            }
            // Never deduplicate movement or drop another pointer's history.
            if (action == MotionEvent.ACTION_DOWN && source <= ERASER && count == 1
                    && history == 0 && batch.active(penId) && repeatedDown(e, at, source)) return true;
        }
        switch (action) {
            case MotionEvent.ACTION_SCROLL -> {
                render.scroll(e.getX(), e.getY(), e.getAxisValue(MotionEvent.AXIS_HSCROLL) * 42,
                        e.getAxisValue(MotionEvent.AXIS_VSCROLL) * 42);
                return true;
            }
            case MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> {
                // A side button is not a new position or a pressure sample.
                // The mapper uses the held state on the next actual point.
                return buttons.action(e.getActionButton(), e.getDeviceId(),
                        action == MotionEvent.ACTION_BUTTON_PRESS, source);
            }
            case MotionEvent.ACTION_DOWN, MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                if (!Float.isFinite(e.getX(at)) || !Float.isFinite(e.getY(at))) return true;
                // Some digitizers resume hover after leaving their sensing area
                // without an UP. Keep the last real contact, never paint a
                // synthetic segment to the new hover or down coordinates.
                int offset = samples.offset(at, -1);
                long time = offset >= 0 ? samples.data.getLong(offset) : javaMicros(e, -1);
                if (source <= ERASER && batch.orphan(penId, time,
                        action == MotionEvent.ACTION_DOWN)) interrupt();
                if (action == MotionEvent.ACTION_DOWN && source == FINGER && batch.lostPen(time)) {
                    buttons.reset();
                    interrupt();
                }
            }
            default -> { }
        }
        boolean accepted = PointerOrder.emit(e, this, action, at, count, history, rejected);
        if (source != MOUSE && (action == MotionEvent.ACTION_DOWN
                || action == MotionEvent.ACTION_POINTER_DOWN)) {
            batch.markStream(source == FINGER ? id(e, at, source) : penId, e.getDownTime());
        }
        if (action == MotionEvent.ACTION_CANCEL) {
            // A device may report only its primary pointer on cancellation.
            // Do not let a simultaneous finger stream cancel an unrelated pen.
            batch.cancelFamily(device, source, javaMicros(e, -1));
            if (source <= ERASER) buttons.cancel(device);
        }
        batch.flush();
        return accepted;
    }
}
