package studio.mousedraw.rust;

import static org.junit.Assert.*;
import org.junit.Test;

public final class ViewportChangeTest {
    @Test public void missingFirstGeometryIsDistinctFromAnExplicitZeroExtent() {
        ViewportChange v = new ViewportChange();
        assertTrue(v.needsInitialSize());
        assertFalse(v.drawable());
        v.update(2560, 1600, 2.125f);
        assertFalse(v.needsInitialSize());
        assertTrue(v.drawable());
        v.update(0, 0, 2.125f);
        assertFalse(v.needsInitialSize());
        assertFalse(v.acceptsInput(true, true));
        v.reset();
        assertTrue(v.needsInitialSize());
        v.update(0, 1600, 2.125f);
        assertFalse(v.needsInitialSize());
        assertFalse(v.drawable());
    }

    @Test public void shiftingAUniformGestureMarginRetiresOldLocalCoordinatesOnlyOnce() {
        ViewportChange v = new ViewportChange();
        assertFalse(v.positionChanged(28, 24));
        assertFalse(v.update(1260, 720, 1.5f));
        assertFalse(v.positionChanged(28, 24));
        assertFalse(v.update(1260, 720, 1.5f));
        assertTrue(v.positionChanged(0, 24));
        assertFalse(v.positionChanged(0, 24));
        assertTrue(v.positionChanged(0, 52));
        assertFalse(v.positionChanged(0, 52));
        v.reset();
        assertFalse(v.positionChanged(42, 60));
        assertFalse(v.update(1260, 720, 1.5f));
        assertFalse(v.positionChanged(42, 60));
    }

    @Test public void halfTurnOrSameSizeDisplayMoveEndsContactButRateOnlyChangeDoesNot() {
        ViewportChange viewport = new ViewportChange();
        DevicePolicy policy = new DevicePolicy();
        assertFalse(viewport.update(2560, 1600, 2.125f));
        assertFalse(viewport.displayChanged(0, 1));
        assertTrue(policy.refresh(60));
        assertTrue(policy.refresh(120));
        assertFalse(viewport.displayChanged(0, 1));
        assertTrue(viewport.displayChanged(0, 3));
        assertFalse(viewport.update(2560, 1600, 2.125f));
        assertFalse(viewport.displayChanged(0, 3));
        assertTrue(viewport.displayChanged(4, 3));
        assertFalse(viewport.displayChanged(4, 3));
        assertFalse(viewport.displayChanged(-1, 0));
        assertFalse(viewport.displayChanged(4, 8));
        assertTrue(viewport.displayChanged(4, 0));
        viewport.reset();
        assertFalse(viewport.update(2560, 1600, 2.125f));
        assertFalse(viewport.displayChanged(0, 1));
    }

    @Test public void inputCannotBeginWhilePausedOrBetweenSurfaceLifetimes() {
        ViewportChange viewport = new ViewportChange();
        assertFalse(viewport.acceptsInput(true, true));
        viewport.update(720, 1280, 1.75f);
        assertTrue(viewport.acceptsInput(true, true));
        assertFalse(viewport.acceptsInput(false, true));
        assertFalse(viewport.acceptsInput(true, false));
        viewport.update(720, 0, 1.75f);
        assertFalse(viewport.acceptsInput(true, true));
        viewport.update(1280, 720, 1.75f);
        assertTrue(viewport.acceptsInput(true, true));
        viewport.reset();
        assertFalse(viewport.acceptsInput(true, true));
    }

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
