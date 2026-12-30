package studio.mousedraw.rust;

/** Per-Activity preference. Never changes display settings or another task's window. */
final class WindowMode {
    private boolean requested;
    private boolean applied;

    void restore(boolean fullscreen) { requested = fullscreen; }
    boolean requested() { return requested; }
    boolean active() { return applied; }
    boolean target(boolean multiWindow) { return requested && !multiWindow; }

    boolean toggle(boolean multiWindow) {
        if (multiWindow) return false;
        requested = !requested;
        return true;
    }

    boolean applied(boolean fullscreen) {
        if (applied == fullscreen) return false;
        applied = fullscreen;
        return true;
    }

    // A side navigation bar can occupy the gesture inset itself. Only
    // reserve an additional strip for a Back gesture extending beyond it.
    static int side(int visible, int stableBar, int gesture) {
        return Math.max(visible, gesture > stableBar ? gesture : 0);
    }

    // Keep the mandatory Home swipe area in gesture navigation. A hidden
    // button bar has a tappable area and need not shrink the drawing area.
    static int bottom(int visible, int tappable, int mandatory) {
        return tappable > 0 ? visible : Math.max(visible, mandatory);
    }
}
