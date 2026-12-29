package studio.mousedraw.rust;

import android.view.KeyEvent;
import android.view.MotionEvent;

import static studio.mousedraw.rust.PointerBatch.*;

/**
 * A pen may report its barrel over MotionEvent, KeyEvent, or both.
 * Keep a device-scoped latch for explicit events, never for a point's
 * button snapshot. Either release path clears a duplicated press.
 */
final class StylusButtons {
    private int device, held, confirmed;

    void reset() { held = confirmed = 0; }

    void cancel(int device) {
        if (device == this.device) reset();
    }

    private void update(int device, int bits, boolean down) {
        if (this.device != device) {
            if (!down) return;
            this.device = device;
            reset();
        }
        if (down) held |= bits;
        else {
            held &= ~bits;
            confirmed &= ~bits;
        }
    }

    boolean key(int code, int device, boolean down) {
        int mask = switch (code) {
            case KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY -> 2;
            case KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY -> 8;
            default -> 0;
        };
        if (mask == 0) return false;
        update(device, mask, down);
        return true;
    }

    boolean action(int button, int device, boolean down) {
        int mask = penBits(button);
        if (mask == 0) return false;
        update(device, mask, down);
        return true;
    }

    private static int penBits(int state) {
        int mask = (state & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0 ? 8 : 0;
        if ((state & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0
                || (mask == 0 && (state & MotionEvent.BUTTON_SECONDARY) != 0)) mask |= 2;
        return mask;
    }

    int bits(int device, int source, int phase, int state) {
        if (phase == CANCEL || phase == LEAVE) return 0;
        int contact = phase == DOWN || phase == MOVE ? 1 : 0;
        if (source == FINGER) return contact;
        if (source == MOUSE) {
            int mask = (state == 0 || (state & MotionEvent.BUTTON_PRIMARY) != 0) ? contact : 0;
            if ((state & MotionEvent.BUTTON_SECONDARY) != 0) mask |= 2;
            if ((state & MotionEvent.BUTTON_TERTIARY) != 0) mask |= 4;
            return mask;
        }
        int snapshot = penBits(state);
        if (this.device != device) return contact | snapshot;
        // Some digitizers omit BUTTON_RELEASE on leaving their hover range.
        // A disappearing snapshot is a release only after that driver has
        // actually confirmed the press in a snapshot. Key-only pens also work.
        held &= ~confirmed | snapshot;
        confirmed = held & snapshot;
        return contact | snapshot | held;
    }
}
