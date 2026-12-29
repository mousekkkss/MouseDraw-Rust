package studio.mousedraw.rust;

/** Pair a legacy pre-IME Back key with the editor that received its press. */
final class EditorBack {
    private int pressed;

    boolean down(int editor, int repeats) {
        if (repeats == 0) pressed = editor;
        return pressed > 0;
    }

    boolean pending() { return pressed > 0; }

    int up(int editor, boolean cancelled) {
        int before = pressed;
        pressed = 0;
        return !cancelled && before == editor ? before : 0;
    }

    void reset() { pressed = 0; }
}
