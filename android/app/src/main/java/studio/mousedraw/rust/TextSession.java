package studio.mousedraw.rust;

/** Owned by one InputConnection. Never retain or request the document text. */
final class TextSession {
    interface Sink { void send(int kind, String text, int editor); }
    private final int editor;
    private final Sink sink;
    private final boolean sensitive;
    private boolean open = true;
    private String draft;
    // UTF-16 widths, newest at the end. Enough to handle a backspace across
    // a supplementary character without retaining any committed text.
    private final byte[] widths = new byte[256];
    private int used;

    TextSession(int editor, Sink sink) {
        this(editor, sink, false);
    }

    TextSession(int editor, Sink sink, boolean sensitive) {
        this.editor = editor;
        this.sink = sink;
        this.sensitive = sensitive;
    }

    boolean accepts(int current) { return open && current > 0 && current == editor; }

    boolean update(int current, CharSequence text) {
        if (!accepts(current) || text == null || text.length() > 65536) return false;
        draft = text.toString();
        sink.send(RenderLoop.IME_UPDATE, sensitive && !draft.isEmpty() ? "•" : draft, editor);
        return true;
    }

    boolean commit(int current, CharSequence text) {
        if (!accepts(current) || text == null || text.length() > 1_048_576) return false;
        String value = text.toString();
        draft = null;
        remember(value);
        sink.send(RenderLoop.IME_COMMIT, value, editor);
        return true;
    }

    boolean finish(int current) {
        if (!accepts(current)) return false;
        if (draft == null) return true;
        // finishComposingText preserves the displayed composition. No
        // additional text is inserted after an explicit commitText.
        return commit(current, draft);
    }

    void retire() {
        if (!open) return;
        open = false;
        used = 0;
        if (draft != null) {
            draft = null;
            sink.send(RenderLoop.IME_END, "", editor);
        }
    }

    void cursorMoved() { used = 0; }

    private void remember(String text) {
        if (text.isEmpty()) return;
        int from = Math.max(0, text.length() - widths.length);
        int reserve = text.length() - from;
        int keep = Math.min(used, widths.length - reserve);
        if (keep != used) System.arraycopy(widths, used - keep, widths, 0, keep);
        used = keep;
        for (int i = from; i < text.length();) {
            int width = Character.charCount(text.codePointAt(i));
            widths[used++] = (byte) width;
            i += width;
        }
    }

    int backspaces(int before, boolean codePoints) {
        if (before < 0 || before > 256) return -1;
        int n = 0;
        while (before > 0 && used > 0) {
            int units = widths[--used];
            before -= codePoints ? 1 : units;
            n++;
        }
        return n + Math.max(0, before);
    }

    static int moveAfterCommit(CharSequence text, int cursor) {
        if (cursor > 0) return Math.min(256, cursor - 1);
        return Math.max(-256, Math.max(cursor, -256) - Character.codePointCount(text, 0, text.length()));
    }
}
