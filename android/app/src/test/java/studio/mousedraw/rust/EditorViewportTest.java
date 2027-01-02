package studio.mousedraw.rust;

import org.junit.Test;
import static org.junit.Assert.*;

public final class EditorViewportTest {
    @Test public void landscapeKeyboardKeepsTheLineVisibleWithoutResizingTheForm() {
        EditorViewport view = new EditorViewport();
        view.focus(1);
        assertTrue(view.line(1, 735, 25));
        assertEquals(0, view.offset(1200));
        for (int ime : new int[] {80, 300, 720, 720, 830, 720, 300, 0}) {
            view.insets(ime, 80);
            int up = view.offset(1200);
            assertEquals(Math.max(0, 785 - (1200 - Math.max(0, ime - 80))), up);
            assertTrue(735 - up >= 0);
            assertTrue(760 - up <= 1200 - Math.max(0, ime - 80));
        }
        assertEquals(0, view.offset(1200));
    }

    @Test public void switchingFieldsAndReturningFromBackRejectStaleGeometry() {
        EditorViewport view = new EditorViewport();
        view.insets(680, 40);
        view.focus(3);
        assertTrue(view.line(3, 875, 22));
        assertTrue(view.offset(1100) > 0);
        view.focus(4);
        assertFalse(view.line(3, 875, 22));
        assertTrue(view.line(4, 126, 22));
        assertEquals(0, view.offset(1100));
        assertTrue(view.line(4, 900, 22));
        assertEquals(484, view.offset(1100));
        assertEquals(0, view.offset(2100));
        view.focus(0);
        assertFalse(view.line(4, 900, 22));
        assertEquals(0, view.offset(1100));
    }

    @Test public void floatingImeAndVeryShortWindowsHaveBoundedOffset() {
        EditorViewport view = new EditorViewport();
        view.focus(9);
        view.line(9, 184, 20);
        view.insets(0, 32);
        assertEquals(0, view.offset(200));
        view.insets(300, 0);
        assertEquals(184, view.offset(200));
        assertEquals(0, view.offset(0));
        view.line(9, Integer.MAX_VALUE, Integer.MAX_VALUE);
        assertEquals(199, view.offset(200));
    }
}
