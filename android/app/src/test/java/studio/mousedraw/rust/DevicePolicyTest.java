package studio.mousedraw.rust;

import org.junit.Test;

import static org.junit.Assert.*;

public class DevicePolicyTest {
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
