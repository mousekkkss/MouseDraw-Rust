package studio.mousedraw.rust;

import android.view.KeyEvent;

/** Text-only shortcuts. Leave shifted typography commands and AltGr intact. */
final class KeyboardCommands {
    private KeyboardCommands() { }

    static int clipboard(int code, int mask) {
        boolean command = (mask & 10) != 0 && (mask & 1) == 0;
        boolean plain = command && (mask & 4) == 0;
        boolean shift = mask == 4;
        if (code == KeyEvent.KEYCODE_PASTE || (command && code == KeyEvent.KEYCODE_V)
                || (shift && code == KeyEvent.KEYCODE_INSERT)) return RenderLoop.EDIT_PASTE;
        if (code == KeyEvent.KEYCODE_COPY || (plain && (code == KeyEvent.KEYCODE_C
                || code == KeyEvent.KEYCODE_INSERT))) return RenderLoop.EDIT_COPY;
        if (code == KeyEvent.KEYCODE_CUT || (plain && code == KeyEvent.KEYCODE_X)
                || (shift && code == KeyEvent.KEYCODE_FORWARD_DEL)) return RenderLoop.EDIT_CUT;
        return 0;
    }
}
