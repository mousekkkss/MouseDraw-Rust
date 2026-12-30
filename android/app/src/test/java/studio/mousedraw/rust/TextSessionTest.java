package studio.mousedraw.rust;

import org.junit.Test;
import java.util.ArrayList;
import java.util.List;
import static org.junit.Assert.*;

public final class TextSessionTest {
    @Test public void sensitivePreeditPublishesOnlyAMarkAndNeverReplaysItOnClose() {
        List<String> values = new ArrayList<>();
        TextSession session = new TextSession(19, (kind, text, editor) -> values.add(text), true);
        assertTrue(session.update(19, "fictional"));
        assertTrue(session.update(19, "fictional-more"));
        session.retire();
        assertFalse(session.finish(19));
        assertEquals(List.of("•", "•", ""), values);
    }

    @Test public void explicitCandidateAndFinishCommitOnce() {
        List<Integer> kinds = new ArrayList<>();
        List<String> values = new ArrayList<>();
        TextSession session = new TextSession(17, (kind, text, editor) -> {
            assertEquals(17, editor);
            kinds.add(kind);
            values.add(text);
        });
        assertTrue(session.update(17, "p"));
        assertTrue(session.update(17, "pin"));
        assertTrue(session.commit(17, "拼"));
        assertTrue(session.finish(17));
        session.retire();
        assertEquals(List.of(RenderLoop.IME_UPDATE, RenderLoop.IME_UPDATE, RenderLoop.IME_COMMIT), kinds);
        assertEquals(List.of("p", "pin", "拼"), values);
    }

    @Test public void finishingDisplayedCompositionKeepsTextExactlyOnce() {
        List<String> values = new ArrayList<>();
        TextSession session = new TextSession(2, (kind, text, editor) -> {
            if (kind == RenderLoop.IME_COMMIT) values.add(text);
        });
        assertTrue(session.update(2, "混合输入 abc"));
        assertTrue(session.finish(2));
        assertTrue(session.finish(2));
        assertEquals(List.of("混合输入 abc"), values);
    }

    @Test public void retiredConnectionRejectsLateCandidatesEvenForTheSameField() {
        List<Integer> kinds = new ArrayList<>();
        TextSession session = new TextSession(12, (kind, value, editor) -> kinds.add(kind));
        assertFalse(session.update(13, "wrong"));
        assertTrue(session.update(12, "ni"));
        assertFalse(session.commit(13, "你"));
        session.retire();
        session.retire();
        assertFalse(session.finish(12));
        assertFalse(session.commit(12, "你"));
        assertFalse(session.accepts(0));
        assertEquals(List.of(RenderLoop.IME_UPDATE, RenderLoop.IME_END), kinds);
    }

    @Test public void cancelledCompositionAndNewConnectionDoNotShareACommit() {
        List<String> values = new ArrayList<>();
        TextSession.Sink sink = (kind, value, editor) -> {
            if (kind == RenderLoop.IME_COMMIT) values.add(value);
        };
        TextSession first = new TextSession(30, sink);
        TextSession next = new TextSession(31, sink);
        assertTrue(first.update(30, "xing"));
        first.retire();
        assertFalse(first.finish(30));
        assertFalse(first.commit(31, "形"));
        assertTrue(next.commit(31, "字"));
        assertEquals(List.of("字"), values);
    }

    @Test public void utf16AndCodePointBackspaceAgreeOnSupplementaryCharacters() {
        TextSession session = new TextSession(1, (kind, text, editor) -> { });
        assertTrue(session.commit(1, "a画🖌"));
        assertEquals(1, session.backspaces(2, false));
        assertEquals(1, session.backspaces(1, true));
        assertTrue(session.commit(1, "🖌"));
        assertEquals(1, session.backspaces(1, true));
        assertTrue(session.commit(1, "🖌"));
        assertEquals(1, session.backspaces(1, false));
        assertTrue(session.commit(1, "a🖌"));
        assertEquals(2, session.backspaces(3, false));
        assertEquals(-1, session.backspaces(257, false));
        assertEquals(-1, session.backspaces(-1, true));
        assertTrue(session.commit(1, "🖌"));
        session.cursorMoved();
        assertEquals(2, session.backspaces(2, false));
    }

    @Test public void boundedCursorOffsetAndReplacementSize() {
        TextSession session = new TextSession(7, (kind, text, editor) -> { });
        assertEquals(0, TextSession.moveAfterCommit("汉字", 1));
        assertEquals(-2, TextSession.moveAfterCommit("字🖌", 0));
        assertEquals(-3, TextSession.moveAfterCommit("字🖌", -1));
        assertEquals(3, TextSession.moveAfterCommit("字🖌", 4));
        assertEquals(-256, TextSession.moveAfterCommit("🖌", Integer.MIN_VALUE));
        assertEquals(256, TextSession.moveAfterCommit("🖌", Integer.MAX_VALUE));
        assertTrue(session.commit(7, "稿".repeat(1000) + "🖌"));
        assertEquals(1, session.backspaces(2, false));
        assertFalse(session.update(7, "a".repeat(65537)));
        assertFalse(session.update(7, null));
        assertFalse(session.commit(7, null));
    }
}
