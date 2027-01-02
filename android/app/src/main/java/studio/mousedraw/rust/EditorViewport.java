package studio.mousedraw.rust;

/** Physical pixels relative to the unshifted SurfaceView. Holds no text. */
final class EditorViewport {
    private int session, top, height, covered;

    void focus(int next) {
        if (next == session) return;
        session = next;
        top = height = 0;
    }

    boolean line(int owner, int y, int lineHeight) {
        if (owner <= 0 || owner != session || lineHeight <= 0) return false;
        top = y;
        height = lineHeight;
        return true;
    }

    void insets(int keyboard, int reserved) {
        covered = Math.max(0, keyboard - reserved);
    }

    int offset(int surfaceHeight) {
        if (height <= 0 || surfaceHeight <= 0 || covered == 0) return 0;
        int visible = Math.max(1, surfaceHeight - covered);
        // Leave one text line for the field border and composing popup.
        // Never shift past the top of the line or expose an empty gap.
        long overflow = (long) top + 2L * height - visible;
        return (int) Math.max(0L, Math.min(overflow, Math.min(top, surfaceHeight - visible)));
    }
}
