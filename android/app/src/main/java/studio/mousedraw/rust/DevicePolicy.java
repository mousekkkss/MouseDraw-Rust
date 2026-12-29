package studio.mousedraw.rust;

import android.content.ComponentCallbacks2;
import android.os.PowerManager;

/** Event-driven policy. Never poll system services from a pointer or frame callback. */
final class DevicePolicy {
    private float reported;
    private int thermal = -1;
    private boolean saving;

    void reset() {
        reported = 0;
        thermal = -1;
        saving = false;
    }

    boolean refresh(float hz) {
        if (!Float.isFinite(hz) || hz < 1 || hz > 1000 || Math.abs(hz - reported) < 0.01f) return false;
        reported = hz;
        return true;
    }

    static float seamless(float current, float[] compatible) {
        float result = Float.isFinite(current) && current > 0 && current <= 1000 ? current : 0;
        for (float hz : compatible) {
            if (Float.isFinite(hz) && hz > result && hz <= 1000) result = hz;
        }
        return result;
    }

    boolean thermal(int status) {
        if (status < 0 || status > PowerManager.THERMAL_STATUS_SHUTDOWN || thermal == status) return false;
        thermal = status;
        return true;
    }

    void saving(boolean enabled) { saving = enabled; }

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
