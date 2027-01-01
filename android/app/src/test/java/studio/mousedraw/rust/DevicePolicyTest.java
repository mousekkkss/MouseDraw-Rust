package studio.mousedraw.rust;

import org.junit.Test;

import static org.junit.Assert.*;
import static studio.mousedraw.rust.DevicePolicy.Boost.*;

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
        for (int n = 0; n < 128; n++) policy.boost(35, target, n, INPUT, true);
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
        policy.boost(35, target, 0, INPUT, true);
        assertTrue(target.high);
        assertEquals(0, target.surfaces);
        policy.release(target);
        policy.mode(Float.NaN, null);
        policy.boost(36, target, 0, INPUT, true);
        assertTrue(target.high);
        assertEquals(0, target.surfaces);
        policy.release(target);
        policy.mode(60, new float[]{144});
        policy.boost(30, target, 0, INPUT, true);
        assertFalse(policy.elevated());
        policy.boost(31, target, 0, INPUT, true);
        assertFalse(target.high);
        assertEquals(144, target.rate, 0);
        policy.release(target);
        policy.reset();
        policy.boost(34, target, 0, INPUT, true);
        assertFalse(policy.elevated());
    }

    @Test public void batteryHeatAndRetiredSurfacesCannotKeepASecondVoteAlive() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        policy.mode(120, new float[]{60});
        policy.saving(true);
        policy.boost(35, target, 0, INPUT, true);
        assertFalse(policy.elevated());
        policy.saving(false);
        policy.thermal(2);
        policy.boost(35, target, 0, INPUT, true);
        assertFalse(policy.elevated());
        policy.thermal(0);
        policy.boost(35, target, 0, INPUT, true);
        target.rejectSurface = true;
        policy.release(target);
        assertFalse(target.high);
        assertFalse(policy.elevated());
        policy.boost(35, target, 0, INPUT, true);
        assertTrue(target.high);
        policy.release(target);
        assertFalse(target.high);
        target.rejectSurface = false;
        target.rejectView = true;
        policy.boost(35, target, 0, INPUT, true);
        assertTrue(policy.elevated());
        assertEquals(120, target.rate, 0);
        policy.release(target);
        assertEquals(0, target.rate, 0);
    }

    @Test public void fasterSeamlessModeUpgradesOnlyTheProducerWithoutExtendingItsDeadline() {
        for (int api : new int[]{31, 34, 35, 36}) {
            DevicePolicy policy = new DevicePolicy();
            Votes target = new Votes();
            assertTrue(policy.refresh(60));
            assertFalse(policy.mode(60, null));
            assertEquals(350, policy.boost(api, target, 10, INPUT, true));
            assertEquals(api >= 35 ? 0 : 60, target.rate, 0);
            assertFalse(policy.mode(60, new float[]{90, 120}));
            assertEquals(0, policy.boost(api, target, 210, REFRESH, true));
            assertEquals(120, target.rate, 0);
            assertFalse(policy.refresh(60));
            for (int t = 211; t < 360; t++) {
                assertFalse(policy.mode(t % 2 == 0 ? 119.88f : 120.1f, null));
                assertEquals(0, policy.boost(api, target, t, REFRESH, true));
            }
            assertEquals(api >= 35 ? 1 : 0, target.views);
            assertEquals(api >= 35 ? 1 : 2, target.surfaces);
            assertEquals(1, policy.cool(target, 359));
            assertEquals(0, policy.cool(target, 360));
            assertFalse(policy.elevated());
            assertFalse(policy.mode(144, null));
            assertEquals(0, policy.boost(api, target, 361, REFRESH, true));
            assertEquals(0, target.rate, 0);
        }
    }

    @Test public void firstSuccessfulVoteAfterLateModeInformationUsesOnlyTheRemainingTime() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        assertFalse(policy.mode(Float.NaN, null));
        assertEquals(0, policy.boost(31, target, 50, INPUT, true));
        assertFalse(policy.mode(120, null));
        assertEquals(100, policy.boost(31, target, 300, REFRESH, true));
        assertEquals(120, target.rate, 0);
        assertEquals(0, policy.boost(31, target, 399, INPUT, true));
        assertEquals(349, policy.cool(target, 400));
        assertEquals(0, policy.cool(target, 749));
        assertEquals(2, target.surfaces);
    }

    @Test public void continuousPacketsRetryOnlyTheFailedVoteAtMostOncePerSecond() {
        for (boolean refuseView : new boolean[]{false, true}) {
            DevicePolicy policy = new DevicePolicy();
            Votes target = new Votes();
            target.rejectView = refuseView;
            target.rejectSurface = !refuseView;
            policy.mode(120, null);
            assertEquals(350, policy.boost(35, target, 0, INPUT, true));
            for (int t = 1; t < 1000; t++) {
                assertEquals(0, policy.boost(35, target, t, INPUT, true));
                assertEquals(0, policy.boost(35, target, t, REFRESH, true));
            }
            assertEquals(1, target.views);
            assertEquals(1, target.surfaces);
            assertEquals(refuseView, !target.high);
            assertEquals(refuseView ? 120 : 0, target.rate, 0);
            target.rejectSurface = target.rejectView = false;
            assertEquals(0, policy.boost(35, target, 1000, INPUT, true));
            assertTrue(target.high);
            assertEquals(120, target.rate, 0);
            assertEquals(refuseView ? 2 : 1, target.views);
            assertEquals(refuseView ? 1 : 2, target.surfaces);
            assertEquals(0, policy.cool(target, 1350));
            assertFalse(policy.elevated());
        }
    }

    @Test public void failedUpgradeRetainsTheOldRateAndBackoffSurvivesAnIdleGap() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        policy.mode(90, null);
        assertEquals(350, policy.boost(35, target, 0, INPUT, true));
        target.rejectSurface = true;
        assertFalse(policy.mode(120, null));
        assertEquals(0, policy.boost(35, target, 50, REFRESH, true));
        assertEquals(90, target.rate, 0);
        assertFalse(policy.mode(90, null));
        target.rejectSurface = false;
        assertEquals(0, policy.cool(target, 350));
        assertEquals(0, target.rate, 0);
        policy.mode(120, null);
        assertEquals(350, policy.boost(35, target, 800, INPUT, true));
        assertEquals(3, target.surfaces);
        assertEquals(0, policy.boost(35, target, 1050, REFRESH, true));
        assertEquals(120, target.rate, 0);
        assertEquals(4, target.surfaces);
        assertEquals(0, policy.cool(target, 1150));
    }

    @Test public void downgradeFocusAndPowerTransitionsCannotResurrectReleasedVotes() {
        DevicePolicy policy = new DevicePolicy();
        Votes target = new Votes();
        policy.mode(120, null);
        assertEquals(0, policy.boost(35, target, 0, START, false));
        assertEquals(0, policy.boost(35, target, 700, INPUT, false));
        assertEquals(0, target.views + target.surfaces);
        assertEquals(100, policy.boost(35, target, 800, REFRESH, true));
        assertTrue(policy.mode(60, null));
        policy.release(target);
        assertFalse(policy.mode(144, null));
        assertEquals(0, policy.boost(35, target, 801, REFRESH, true));
        assertFalse(policy.elevated());
        policy.saving(true);
        assertEquals(0, policy.boost(35, target, 820, INPUT, true));
        policy.thermal(2);
        policy.saving(false);
        assertEquals(0, policy.boost(35, target, 830, INPUT, true));
        policy.thermal(0);
        assertEquals(0, policy.boost(35, target, 840, REFRESH, true));
        assertFalse(policy.elevated());
        assertEquals(350, policy.boost(35, target, 850, INPUT, true));
        assertEquals(144, target.rate, 0);
        policy.release(target); // focus loss or teardown
        assertEquals(0, policy.boost(35, target, 860, INPUT, false));
        assertEquals(0, policy.boost(35, target, 870, REFRESH, true));
        assertFalse(policy.elevated());
        assertEquals(4, target.views);
        assertEquals(4, target.surfaces);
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
