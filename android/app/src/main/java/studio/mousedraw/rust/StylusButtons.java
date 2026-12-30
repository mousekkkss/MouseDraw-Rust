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
    // A keyboard-like stylus and a digitizer can expose distinct device
    // IDs. A second active pen must never steal the first one's buttons.
    // Allocate only on the first side-button event, never per point.
    private static final class Latch {
        int device, keys, motion, confirmed;
        boolean left;

        void clear(int bits) {
            keys &= ~bits;
            motion &= ~bits;
            confirmed &= ~bits;
        }

        int held() { return keys | motion; }
    }

    private final Latch[] devices = new Latch[8];
    private int count, replace;

    private Latch find(int id) {
        for (int i = 0; i < count; i++) if (devices[i].device == id) return devices[i];
        return null;
    }

    private Latch vacant() {
        for (int i = 0; i < count; i++) if (devices[i].held() == 0) return devices[i];
        if (count < devices.length) {
            Latch latch = new Latch();
            devices[count++] = latch;
            return latch;
        }
        Latch oldest = devices[replace];
        replace = (replace + 1) % devices.length;
        oldest.clear(~0);
        return oldest;
    }

    void reset() {
        for (int i = 0; i < count; i++) devices[i].clear(~0);
    }

    void cancel(int device) {
        Latch entry = find(device);
        if (entry != null) entry.clear(~0);
    }

    private void update(int device, int bits, boolean down, boolean key) {
        Latch entry = find(device);
        if (entry == null) {
            if (!down) return;
            entry = vacant();
            entry.device = device;
        }
        if (down) {
            entry.left = false;
            if (key) entry.keys |= bits;
            else entry.motion |= bits;
        } else {
            entry.clear(bits);
        }
    }

    boolean key(int code, int device, boolean down) {
        int mask = switch (code) {
            case KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY -> 2;
            case KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY -> 8;
            default -> 0;
        };
        if (mask == 0) return false;
        update(device, mask, down, true);
        return true;
    }

    boolean action(int button, int device, boolean down) {
        int mask = penBits(button);
        if (mask == 0) return false;
        update(device, mask, down, false);
        return true;
    }

    boolean action(int button, int device, boolean down, int source) {
        // A generic-motion button can have TOOL_TYPE_UNKNOWN. Explicit
        // stylus codes still disambiguate it. Never hijack a mouse right click.
        int stylus = MotionEvent.BUTTON_STYLUS_PRIMARY | MotionEvent.BUTTON_STYLUS_SECONDARY;
        if (source > ERASER && (button & stylus) == 0) return false;
        return action(button, device, down);
    }

    private static int penBits(int state) {
        int mask = (state & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0 ? 8 : 0;
        if ((state & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0
                || (mask == 0 && (state & MotionEvent.BUTTON_SECONDARY) != 0)) mask |= 2;
        return mask;
    }

    // Inspect an apparent duplicate DOWN without confirming or releasing a
    // key-only barrel button. A changed button is a distinct contact sample.
    int peekPenDown(int device, int state) {
        int snapshot = penBits(state);
        Latch entry = find(device);
        int held = entry == null ? 0 : entry.held() & ~entry.confirmed;
        return 1 | snapshot | held;
    }

    int bits(int device, int source, int phase, int state) {
        if (phase == CANCEL || phase == LEAVE) {
            if (source <= ERASER) {
                Latch entry = find(device);
                if (entry != null) {
                    if (phase == CANCEL) entry.clear(~0);
                    else entry.left = true;
                }
            }
            return 0;
        }
        int contact = phase == DOWN || phase == MOVE ? 1 : 0;
        if (source == FINGER) return contact;
        if (source == MOUSE) {
            int mask = (state == 0 || (state & MotionEvent.BUTTON_PRIMARY) != 0) ? contact : 0;
            if ((state & MotionEvent.BUTTON_SECONDARY) != 0) mask |= 2;
            if ((state & MotionEvent.BUTTON_TERTIARY) != 0) mask |= 4;
            return mask;
        }
        int snapshot = penBits(state);
        Latch entry = find(device);
        if (entry == null || entry.held() == 0) return contact | snapshot;
        // LEAVE can mean contact is about to start. Preserve the held
        // button on that handoff. A fresh hover instead closes a previous
        // motion stream whose device omitted BUTTON_RELEASE.
        if (entry.left && phase == HOVER) entry.motion &= snapshot;
        entry.left = false;
        // Some digitizers omit BUTTON_RELEASE on leaving their hover range.
        // A disappearing snapshot is a release only after that driver has
        // actually confirmed the press in a snapshot. Key-only pens also work.
        entry.clear(entry.confirmed & ~snapshot);
        entry.confirmed = entry.held() & snapshot;
        return contact | snapshot | entry.held();
    }
}
