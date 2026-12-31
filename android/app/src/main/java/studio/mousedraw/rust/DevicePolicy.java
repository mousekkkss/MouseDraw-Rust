package studio.mousedraw.rust;

import android.content.ComponentCallbacks2;
import android.os.PowerManager;

/** Event-driven policy. Never poll system services from a pointer or frame callback. */
final class DevicePolicy {
    interface RateTarget {
        void viewBoost(boolean enabled);
        void surfaceRate(float hz);
    }

    private float reported;
    private float compatibleHz, requestedSurfaceHz;
    private boolean viewHigh;
    private int thermal = -1;
    private boolean saving;

    void reset() {
        reported = 0;
        compatibleHz = 0;
        thermal = -1;
        saving = false;
    }

    boolean refresh(float hz) {
        if (!Float.isFinite(hz) || hz < 1 || hz > 1000 || Math.abs(hz - reported) < 0.01f) return false;
        reported = hz;
        return true;
    }

    static float seamless(float current, float[] compatible) {
        float result = Float.isFinite(current) && current >= 24 && current <= 480 ? current : 0;
        if (compatible == null) return result;
        for (float hz : compatible) {
            if (Float.isFinite(hz) && hz >= 24 && hz > result && hz <= 480) result = hz;
        }
        return result;
    }

    boolean mode(float current, float[] alternatives) {
        float next = seamless(current, alternatives);
        // A display may report a fractional 119.88 Hz for the advertised
        // 120 Hz mode. Do not bounce between request and release.
        boolean incompatible = next + 0.5f < requestedSurfaceHz;
        compatibleHz = next;
        return incompatible;
    }

    boolean elevated() { return viewHigh || requestedSurfaceHz > 0; }

    // The compositor can present a native buffer without invalidating the
    // parent View. Keep the API 35 category vote, and independently vote on
    // that producer only when the display advertises a fast seamless mode.
    // Neither preference changes the measured refresh rate.
    void boost(int api, RateTarget target) {
        if (api < 31 || constrained() || elevated()) return;
        if (api >= 35) {
            try {
                target.viewBoost(true);
                viewHigh = true;
            } catch (RuntimeException unsupported) { /* Surface may still work. */ }
        }
        if (compatibleHz > (api >= 35 ? 60 : 0)) {
            try {
                target.surfaceRate(compatibleHz);
                requestedSurfaceHz = compatibleHz;
            } catch (RuntimeException unavailable) { /* Keep any successful View vote. */ }
        }
    }

    void release(RateTarget target) {
        if (requestedSurfaceHz > 0) {
            requestedSurfaceHz = 0;
            try { target.surfaceRate(0); }
            catch (RuntimeException retired) { /* The Surface may already be gone. */ }
        }
        if (viewHigh) {
            viewHigh = false;
            try { target.viewBoost(false); }
            catch (RuntimeException retired) { /* The View may already be detached. */ }
        }
    }

    boolean thermal(int status) {
        if (status < 0 || status > PowerManager.THERMAL_STATUS_SHUTDOWN || thermal == status) return false;
        thermal = status;
        return true;
    }

    void saving(boolean enabled) { saving = enabled; }

    // Only background work sees this hint. Keep the current pointer rate
    // unless the OS saver or thermal status independently requests a change.
    static boolean lowOnBattery(int plugged, boolean low, int level, int scale) {
        if (plugged != 0) return false;
        return low || (level >= 0 && scale > 0 && level <= scale
                && (long) level * 100 <= (long) scale * 15);
    }

    boolean constrained() {
        return saving || thermal >= PowerManager.THERMAL_STATUS_MODERATE;
    }

    static boolean pressure(int level) {
        // UI_HIDDEN alone is routine (e.g. opening a document picker). It must
        // not irreversibly reduce the user's undo history.
        return level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND
                || (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW
                && level < ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN);
    }

    static int mib(long bytes) {
        // Keep integers exactly representable in the signal's float fields.
        return (int) Math.max(0, Math.min(1L << 24, bytes >> 20));
    }
}
