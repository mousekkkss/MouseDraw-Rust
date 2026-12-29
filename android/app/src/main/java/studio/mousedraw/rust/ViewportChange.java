package studio.mousedraw.rust;

/**
 * Coordinate changes are detected on the same thread that owns input IDs.
 * The renderer may later coalesce viewport messages, but it must never
 * coalesce away an intervening change to the input coordinate system.
 */
final class ViewportChange {
    private int width, height;
    private float density = 1;

    int width() { return width; }
    int height() { return height; }
    float density() { return density; }
    boolean drawable() { return width > 0 && height > 0; }

    boolean update(int w, int h, float scale) {
        if (!Float.isFinite(scale) || scale <= 0) scale = 1;
        boolean changed = drawable() && (width != w || height != h || density != scale);
        width = w;
        height = h;
        density = scale;
        return changed;
    }

    void reset() {
        width = height = 0;
        density = 1;
    }
}
