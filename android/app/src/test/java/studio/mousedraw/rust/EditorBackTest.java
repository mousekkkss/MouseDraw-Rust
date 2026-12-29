package studio.mousedraw.rust;

import org.junit.Test;
import static org.junit.Assert.*;

public final class EditorBackTest {
    @Test public void ordinaryBackOutsideTextIsNotConsumed() {
        EditorBack back = new EditorBack();
        assertFalse(back.down(0, 0));
        assertFalse(back.pending());
        assertEquals(0, back.up(0, false));
    }

    @Test public void switchingEditorOrCancellingNeverClosesANewDialog() {
        EditorBack back = new EditorBack();
        assertTrue(back.down(23, 0));
        assertTrue(back.down(24, 1));
        assertTrue(back.pending());
        assertEquals(0, back.up(24, false));
        assertFalse(back.pending());
        assertTrue(back.down(24, 0));
        assertEquals(0, back.up(24, true));
        assertTrue(back.down(25, 0));
        back.reset();
        assertEquals(0, back.up(25, false));
        assertTrue(back.down(26, 0));
        assertEquals(26, back.up(26, false));
        assertEquals(0, back.up(26, false));
    }
}
