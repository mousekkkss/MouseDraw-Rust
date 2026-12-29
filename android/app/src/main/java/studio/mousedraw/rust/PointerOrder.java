package studio.mousedraw.rust;

import android.view.MotionEvent;

import static studio.mousedraw.rust.PointerBatch.*;

/** Routes pointer indices, never stable IDs, in historical time order.
 * Injecting the source event avoids allocating a closure for each dispatch. */
final class PointerOrder {
    private PointerOrder() {}

    interface Sink<T> { void sample(T event, int index, int history, int phase); }

    static <T> boolean emit(T event, Sink<T> sink, int action, int at,
                            int count, int history, boolean rejected) {
        if (count < 1 || at < 0 || at >= count || history < 0) return false;
        switch (action) {
            case MotionEvent.ACTION_DOWN -> sink.sample(event, at, -1, DOWN);
            case MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                boolean down = action == MotionEvent.ACTION_POINTER_DOWN;
                // Preserve coalesced points belonging to other contacts. The new
                // pointer was not down in history. A rejected pointer adds no ink.
                for (int h = 0; h < history; h++) {
                    for (int i = 0; i < count; i++) {
                        if (i != at || (!down && !rejected)) sink.sample(event, i, h, MOVE);
                    }
                }
                // Other pointers can move at precisely the moment of this
                // transition. Deliver that sample before rebasing a pinch, or
                // the live pen position disappears when a palm lifts.
                for (int i = 0; i < count; i++) {
                    if (i != at) sink.sample(event, i, -1, MOVE);
                }
                sink.sample(event, at, -1, down ? DOWN : rejected ? CANCEL : UP);
            }
            case MotionEvent.ACTION_MOVE, MotionEvent.ACTION_HOVER_MOVE -> {
                int phase = action == MotionEvent.ACTION_MOVE ? MOVE : HOVER;
                for (int h = 0; h <= history; h++) {
                    for (int i = 0; i < count; i++) sink.sample(event, i, h == history ? -1 : h, phase);
                }
            }
            case MotionEvent.ACTION_CANCEL -> {
                for (int i = 0; i < count; i++) sink.sample(event, i, -1, CANCEL);
            }
            case MotionEvent.ACTION_HOVER_ENTER -> sink.sample(event, at, -1, HOVER);
            case MotionEvent.ACTION_HOVER_EXIT -> sink.sample(event, at, -1, LEAVE);
            default -> { return false; }
        }
        return true;
    }
}
