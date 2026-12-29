package studio.mousedraw.rust;

import static org.junit.Assert.*;
import org.junit.Test;

public final class ViewportChangeTest {
    @Test public void densityChangeEndsOldCoordinatesOnceWithoutNewPixelDimensions() {
        ViewportChange viewport = new ViewportChange();
        assertFalse(viewport.drawable());
        assertFalse(viewport.update(1280, 720, 2f));
        assertTrue(viewport.drawable());
        assertFalse(viewport.update(1280, 720, 2f));
        assertTrue(viewport.update(1280, 720, 2.125f));
        assertFalse(viewport.update(1280, 720, 2.125f));
        assertEquals(2.125f, viewport.density(), 0);
        viewport.reset();
        assertFalse(viewport.drawable());
        assertFalse(viewport.update(720, 1280, 1.75f));
    }

    @Test public void oldInputEndsEvenIfTheRendererSkipsAnIntermediateSize() {
        FrameGate gate = new FrameGate();
        gate.resume(gate.activityChanged());
        ViewportChange viewport = new ViewportChange();
        assertFalse(viewport.update(1400, 960, 2f));
        assertTrue(gate.useWindow(gate.windowChanged()));
        boolean firstBoundary = viewport.update(760, 960, 2f);
        long intermediate = gate.windowChanged();
        boolean secondBoundary = viewport.update(1400, 960, 2f);
        long newest = gate.windowChanged();
        assertTrue(firstBoundary && secondBoundary);
        assertFalse(gate.useWindow(intermediate));
        assertTrue(gate.useWindow(newest));
        assertTrue(gate.live());
        assertEquals(1400, viewport.width());
        assertEquals(960, viewport.height());
    }

    @Test public void disappearingWindowAndInvalidDensityCannotCarryAnOldTransform() {
        ViewportChange viewport = new ViewportChange();
        assertFalse(viewport.update(640, 360, 1f));
        assertFalse(viewport.update(640, 360, Float.NaN));
        assertEquals(1f, viewport.density(), 0);
        assertTrue(viewport.update(0, 0, 1f));
        assertFalse(viewport.drawable());
        assertFalse(viewport.update(1200, 800, 2f));
        assertTrue(viewport.update(1200, 800, Float.POSITIVE_INFINITY));
        assertFalse(viewport.update(1200, 800, -1f));
    }
}
