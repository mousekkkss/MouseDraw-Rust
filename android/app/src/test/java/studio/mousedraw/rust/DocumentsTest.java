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

    @Test public void explicitSuffixWinsWithoutAnotherProviderQuery() {
        for (String title : new String[]{"plan.CLIP", "photo.NEF", "a.ORA", "普通.tif",
                "a.psd", "pic.jpeg", "work.mds", "work.zip"}) {
            assertEquals(title, Documents.providerName(title, () -> {
                throw new AssertionError("Unexpected provider call");
            }, false));
        }
        assertEquals("MouseDraw.clip", Documents.providerName(".clip", () -> "image/jpeg", false));
    }

    @Test public void restoreCameraExtensionsOnlyFromSpecificTypes() {
        for (String pair : new String[]{"adobe-dng", "canon-cr2", "canon-cr3", "canon-crw",
                "nikon-nef", "nikon-nrw", "sony-arw", "panasonic-rw2", "olympus-orf",
                "pentax-pef", "samsung-srw", "fuji-raf"}) {
            String suffix = "." + pair.substring(pair.indexOf('-') + 1);
            for (String title : new String[]{"相机", "相机.", "相机.BIN", "相机.raw", "相机.tmp"}) {
                assertEquals("相机" + suffix, Documents.providerName(title, () -> "image/x-" + pair, false));
            }
        }
        assertEquals("MouseDraw.arw", Documents.providerName(null, () -> " IMAGE/X-Sony-ARW ; mode=1", false));
        assertEquals("MouseDraw.tiff", Documents.providerName("", () -> "image/tiff", false));
        assertEquals("opaque", Documents.providerName("opaque", () -> "application/octet-stream", false));
        assertEquals("MouseDraw", Documents.providerName(null, () -> null, false));
        assertEquals("opaque", Documents.providerName("opaque", () -> {
            throw new SecurityException();
        }, false));
        assertEquals("frame", Documents.providerName("frame", () -> "image/x-adobe-dng/../x", false));
        String safe = Documents.providerName("测🎨".repeat(40) + "/frame", () -> "image/x-nikon-nef", false);
        assertFalse(safe.contains("/"));
        assertTrue(safe.endsWith("_frame.nef"));
        assertEquals(60, safe.codePointCount(0, safe.length()));
        assertFalse(Character.isLowSurrogate(safe.charAt(0)));
    }

    @Test public void legacyPickerRetainsItsOwnVerifiedMdsAndZipRoute() {
        assertEquals("MouseDraw.mds", Documents.providerName(null, () -> null, true));
        assertEquals("备份.zip", Documents.providerName("备份", () -> "application/zip", true));
        assertEquals("照片.dng", Documents.providerName("照片", () -> "image/x-adobe-dng", true));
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
