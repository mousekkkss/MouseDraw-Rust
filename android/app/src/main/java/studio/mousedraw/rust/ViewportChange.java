package studio.mousedraw.rust;

/**
 * Coordinate changes are detected on the same thread that owns input IDs.
 * The renderer may later coalesce viewport messages, but it must never
 * coalesce away an intervening change to the input coordinate system.
 */
final class ViewportChange {
    private int width, height;
    private float density = 1;
    private int display = -1, rotation = -1;
    private int left, top;
    private boolean positioned, sizeReported;

    int width() { return width; }
    int height() { return height; }
    float density() { return density; }
    boolean drawable() { return width > 0 && height > 0; }
    boolean needsInitialSize() { return !sizeReported; }
    boolean acceptsInput(boolean active, boolean valid) {
        return active && valid && drawable();
    }

    // A taskbar, Back strip or cutout can move to the opposite side while
    // the Surface keeps its exact size, rotation and display density.
    boolean positionChanged(int x, int y) {
        boolean changed = positioned && drawable() && (x != left || y != top);
        left = x;
        top = y;
        positioned = true;
        return changed;
    }

    // A half-turn and moving a window between identical screens may leave
    // width, height and density untouched. A refresh-rate-only notification
    // must never interrupt the stroke. These values never leave this View.
    boolean displayChanged(int id, int turns) {
        if (id < 0 || turns < 0 || turns > 3) return false;
        boolean changed = drawable() && display >= 0 && (display != id || rotation != turns);
        display = id;
        rotation = turns;
        return changed;
    }

    boolean update(int w, int h, float scale) {
        sizeReported = true;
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
        display = rotation = -1;
        positioned = false;
        sizeReported = false;
    }
}
