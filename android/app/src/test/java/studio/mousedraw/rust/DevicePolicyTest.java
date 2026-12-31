package studio.mousedraw.rust;

import org.junit.Test;

import static org.junit.Assert.*;

public class DevicePolicyTest {
    @Test public void lowBatteryHintsYieldOnlyOffExternalPower() {
        assertTrue(DevicePolicy.lowOnBattery(0, true, -1, -1));
        assertTrue(DevicePolicy.lowOnBattery(0, false, 30, 200));
        assertFalse(DevicePolicy.lowOnBattery(0, false, 31, 200));
        assertFalse(DevicePolicy.lowOnBattery(0, false, -1, 100));
        assertFalse(DevicePolicy.lowOnBattery(0, false, 0, 0));
        assertFalse(DevicePolicy.lowOnBattery(0, false, Integer.MAX_VALUE, Integer.MAX_VALUE));
        assertFalse(DevicePolicy.lowOnBattery(-1, true, 2, 100));
        for (int source : new int[] {1, 2, 4, 8}) {
            assertFalse(DevicePolicy.lowOnBattery(source, true, 2, 100));
        }
    }

    private static final class Votes implements DevicePolicy.RateTarget {
        int views, surfaces;
        boolean high, rejectView, rejectSurface;
        float rate;

        @Override public void viewBoost(boolean enabled) {
            views++;
            if (rejectView) throw new IllegalStateException();
            high = enabled;
        }
        @Override public void surfaceRate(float hz) {
            surfaces++;
            if (rejectSurface) throw new IllegalArgumentException();
            rate = hz;
        }
    }

    @Test public void api35VotesForTheProducerWithoutChangingTheReportedDisplayClock() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        assertTrue(policy.refresh(60));
        assertFalse(policy.mode(60, new float[]{90, 120, Float.NaN, 0, 900}));
        for (int n = 0; n < 128; n++) policy.boost(35, target);
        assertTrue(policy.elevated());
        assertTrue(target.high);
        assertEquals(120, target.rate, 0);
        assertEquals(1, target.views);
        assertEquals(1, target.surfaces);
        assertFalse(policy.refresh(60));
        assertTrue(policy.refresh(120));
        assertFalse(policy.mode(120, new float[]{60, 90}));
        assertFalse(policy.mode(119.88f, new float[]{60, 90}));
        assertTrue(policy.mode(60, new float[]{48}));
        policy.release(target);
        policy.release(target);
        assertFalse(target.high);
        assertEquals(0, target.rate, 0);
        assertEquals(2, target.views);
        assertEquals(2, target.surfaces);
    }

    @Test public void slowOrUnavailableDisplayKeepsCategoryFallbackAndNoUnadvertisedRate() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        policy.mode(59.94f, new float[]{24, 60});
        policy.boost(35, target);
        assertTrue(target.high);
        assertEquals(0, target.surfaces);
        policy.release(target);
        policy.mode(Float.NaN, null);
        policy.boost(36, target);
        assertTrue(target.high);
        assertEquals(0, target.surfaces);
        policy.release(target);
        policy.mode(60, new float[]{144});
        policy.boost(30, target);
        assertFalse(policy.elevated());
        policy.boost(31, target);
        assertFalse(target.high);
        assertEquals(144, target.rate, 0);
        policy.release(target);
        policy.reset();
        policy.boost(34, target);
        assertFalse(policy.elevated());
    }

    @Test public void batteryHeatAndRetiredSurfacesCannotKeepASecondVoteAlive() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        policy.mode(120, new float[]{60});
        policy.saving(true);
        policy.boost(35, target);
        assertFalse(policy.elevated());
        policy.saving(false);
        policy.thermal(2);
        policy.boost(35, target);
        assertFalse(policy.elevated());
        policy.thermal(0);
        policy.boost(35, target);
        target.rejectSurface = true;
        policy.release(target);
        assertFalse(target.high);
        assertFalse(policy.elevated());
        policy.boost(35, target);
        assertTrue(target.high);
        policy.release(target);
        assertFalse(target.high);
        target.rejectSurface = false;
        target.rejectView = true;
        policy.boost(35, target);
        assertTrue(policy.elevated());
        assertEquals(120, target.rate, 0);
        policy.release(target);
        assertEquals(0, target.rate, 0);
    }

    @Test public void actualRatesAreReportedIndependentlyFromTheBoostRequest() {
        DevicePolicy policy = new DevicePolicy();
        assertTrue(policy.refresh(59.94f));
        assertFalse(policy.refresh(59.941f));
        assertTrue(policy.refresh(60));
        assertFalse(policy.refresh(0));
        assertFalse(policy.refresh(Float.NaN));
        assertTrue(policy.refresh(120));
        assertEquals(144, DevicePolicy.seamless(60, new float[] { -1,90,144,Float.NaN,120 }), 0);
        assertEquals(0, DevicePolicy.seamless(Float.NaN, new float[] { 0,Float.POSITIVE_INFINITY }), 0);
        assertFalse(policy.refresh(120));
        policy.reset();
        assertTrue(policy.refresh(120));
    }

    @Test public void coolingCannotOverrideBatterySaverOrForceAHighRefreshRate() {
        DevicePolicy policy = new DevicePolicy();
        assertTrue(policy.thermal(0));
        assertFalse(policy.thermal(0));
        assertFalse(policy.constrained());
        assertTrue(policy.thermal(2));
        assertTrue(policy.constrained());
        assertFalse(policy.thermal(7));
        assertTrue(policy.constrained());
        policy.saving(true);
        assertTrue(policy.thermal(1));
        assertTrue(policy.constrained());
        policy.saving(false);
        assertFalse(policy.constrained());
        assertTrue(policy.thermal(6));
        assertTrue(policy.constrained());
    }

    @Test public void switchingToFilePickerAloneIsNotMemoryPressure() {
        assertFalse(DevicePolicy.pressure(5));
        assertTrue(DevicePolicy.pressure(10));
        assertTrue(DevicePolicy.pressure(15));
        assertFalse(DevicePolicy.pressure(20));
        assertTrue(DevicePolicy.pressure(40));
        assertTrue(DevicePolicy.pressure(80));
        assertEquals(0, DevicePolicy.mib(-1));
        assertEquals(6144, DevicePolicy.mib((6L << 30) + 128));
        assertEquals(1 << 24, DevicePolicy.mib(Long.MAX_VALUE));
    }
}
