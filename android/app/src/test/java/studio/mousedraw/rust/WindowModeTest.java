package studio.mousedraw.rust;

import org.junit.Test;

import static org.junit.Assert.*;

public final class WindowModeTest {
    @Test public void splitTemporarilyYieldsBarsAndNeverChangesAnotherWindow() {
        WindowMode first = new WindowMode();
        WindowMode other = new WindowMode();
        assertFalse(first.target(false));
        assertTrue(first.toggle(false));
        assertTrue(first.applied(first.target(false)));
        assertTrue(first.active());
        assertFalse(first.applied(first.target(false)));
        assertFalse(other.active());
        assertFalse(other.requested());

        assertTrue(first.applied(first.target(true)));
        assertFalse(first.active());
        assertFalse(first.toggle(true));
        assertTrue(first.requested());
        assertFalse(first.target(true));

        WindowMode restored = new WindowMode();
        restored.restore(first.requested());
        assertFalse(restored.active());
        assertTrue(restored.applied(restored.target(false)));
        assertTrue(restored.active());
        assertTrue(restored.toggle(false));
        assertTrue(restored.applied(restored.target(false)));
        assertFalse(restored.active());
        assertTrue(first.requested());
    }

    @Test public void backEdgesKeepSpaceWithoutAddingBarsTwice() {
        assertEquals(24, WindowMode.side(0, 0, 24));
        assertEquals(56, WindowMode.side(56, 0, 24));
        assertEquals(48, WindowMode.side(48, 48, 48));
        assertEquals(0, WindowMode.side(0, 48, 48));
        assertEquals(84, WindowMode.side(52, 52, 84));
    }

    @Test public void mandatorySwipeAndKeyboardSurviveFullscreen() {
        assertEquals(32, WindowMode.bottom(0, 0, 32));
        assertEquals(60, WindowMode.bottom(60, 0, 32));
        assertEquals(327, WindowMode.bottom(327, 0, 32));
        assertEquals(327, WindowMode.bottom(327, 48, 48));
        assertEquals(0, WindowMode.bottom(0, 48, 48));
    }
}
