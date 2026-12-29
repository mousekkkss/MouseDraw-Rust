package studio.mousedraw.rust;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Random;

import static org.junit.Assert.*;

public class DocumentsTest {
    @Test public void providerDisplayNameStaysInsidePrivateDirectory() {
        for (String value : new String[]{null, "", ".", "..", " /../name.mds", "a\\b\r\n:2026.mds"}) {
            String cleaned = Documents.name(value);
            assertFalse(cleaned.contains("/"));
            assertFalse(cleaned.contains("\\"));
            assertFalse(cleaned.contains("\n"));
            assertFalse(cleaned.equals(".") || cleaned.equals(".."));
        }
        String longName = Documents.name("画🎨".repeat(100) + ".mds");
        assertTrue(longName.endsWith(".mds"));
        assertEquals(60, longName.codePointCount(0, longName.length()));
        assertFalse(Character.isLowSurrogate(longName.charAt(0)));
    }

    @Test public void partialReadsPreserveEveryByte() throws IOException {
        byte[] pixels = new byte[600_031];
        new Random(128).nextBytes(pixels);
        InputStream source = new ByteArrayInputStream(pixels) {
            @Override public int read(byte[] dest, int start, int count) {
                return super.read(dest, start, Math.min(503, count));
            }
        };
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        assertEquals(pixels.length, Documents.transfer(source, output, pixels.length));
        assertArrayEquals(pixels, output.toByteArray());
    }

    @Test public void rejectOversizedAndNonProgressingStreams() {
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        assertThrows(IOException.class, () -> Documents.transfer(
                new ByteArrayInputStream(new byte[1024]), output, 1023));
        assertEquals(0, output.size());
        InputStream broken = new InputStream() {
            @Override public int read() { return 0; }
            @Override public int read(byte[] bytes) { return 0; }
        };
        assertThrows(IOException.class, () -> Documents.transfer(broken, output, Long.MAX_VALUE));
    }
}
