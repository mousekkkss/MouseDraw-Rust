package studio.mousedraw.rust;

import android.view.KeyEvent;
import org.junit.Test;
import static org.junit.Assert.*;

public final class KeyboardCommandsTest {
    @Test public void plainCommandsAndAlternateClipboardKeys() {
        assertEquals(RenderLoop.EDIT_CUT, KeyboardCommands.clipboard(KeyEvent.KEYCODE_X, 2));
        assertEquals(RenderLoop.EDIT_COPY, KeyboardCommands.clipboard(KeyEvent.KEYCODE_C, 8));
        assertEquals(RenderLoop.EDIT_PASTE, KeyboardCommands.clipboard(KeyEvent.KEYCODE_V, 2));
        assertEquals(RenderLoop.EDIT_COPY, KeyboardCommands.clipboard(KeyEvent.KEYCODE_INSERT, 2));
        assertEquals(RenderLoop.EDIT_CUT, KeyboardCommands.clipboard(KeyEvent.KEYCODE_FORWARD_DEL, 4));
        assertEquals(RenderLoop.EDIT_PASTE, KeyboardCommands.clipboard(KeyEvent.KEYCODE_INSERT, 4));
        assertEquals(RenderLoop.EDIT_PASTE, KeyboardCommands.clipboard(KeyEvent.KEYCODE_PASTE, 0));
    }

    @Test public void typographyAndAltGrDoNotReachClipboard() {
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_C, 2 | 4));
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_X, 2 | 4));
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_C, 2 | 1));
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_V, 2 | 1));
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_DEL, 4));
        assertEquals(0, KeyboardCommands.clipboard(KeyEvent.KEYCODE_E, 0));
    }
}
