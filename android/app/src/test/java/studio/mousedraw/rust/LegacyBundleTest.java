package studio.mousedraw.rust;

import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import static org.junit.Assert.*;

public class LegacyBundleTest {
    @Rule public TemporaryFolder temp = new TemporaryFolder();
    private Path archive, destination;

    @Before public void init() throws Exception {
        archive = temp.newFile("input.zip").toPath();
        destination = temp.newFolder("copies").toPath();
    }

    private static byte[] project(int shade) throws Exception {
        byte[] json = ("{\"width\":3,\"height\":2,\"dpi\":72,\"layers\":[{\"image\":0,"
                + "\"id\":\"synthetic\"}],\"extension\":[12,\"合成\"]}").getBytes(StandardCharsets.UTF_8);
        byte[] block = {0, (byte) shade, 46, 58, 0};
        int size = 48 + json.length + 40;
        ByteBuffer b = ByteBuffer.allocate(size + block.length).order(ByteOrder.LITTLE_ENDIAN);
        b.put(new byte[]{77,68,83,26,48,48,48,49}).putInt(size).putInt(0);
        b.putInt(json.length).putInt(0).putInt(1).putInt(1);
        b.putShort((short) 256).putShort((short) 0).putShort((short) 3).putShort((short) 2);
        b.putFloat(72).putShort((short) 1).putShort((short) 0).put(json).putInt(0);
        b.putInt(block.length).put(MessageDigest.getInstance("SHA-256").digest(block));
        CRC32 crc = new CRC32();
        crc.update(b.array(), 16, size - 16);
        b.putInt(12, (int) crc.getValue());
        b.put(block);
        return b.array();
    }

    private static void entry(ZipOutputStream zip, String title, byte[] data, boolean stored)
            throws IOException {
        ZipEntry item = new ZipEntry(title);
        if (stored) {
            CRC32 crc = new CRC32();
            crc.update(data);
            item.setMethod(ZipEntry.STORED);
            item.setSize(data.length);
            item.setCompressedSize(data.length);
            item.setCrc(crc.getValue());
        }
        zip.putNextEntry(item);
        zip.write(data);
        zip.closeEntry();
    }

    private void one(String name, byte[] data) throws Exception {
        try (ZipOutputStream zip = new ZipOutputStream(Files.newOutputStream(archive))) {
            entry(zip, name, data, true);
        }
    }

    private void emptyDestination() throws IOException {
        try (DirectoryStream<Path> dirs = Files.newDirectoryStream(destination)) {
            assertFalse(dirs.iterator().hasNext());
        }
    }

    private static int central(ByteBuffer b) {
        return b.getInt(b.capacity() - 6);
    }

    @Test public void originalArchivesListOnlyProjectsAndMaterializeOnlyThePickedOne() throws Exception {
        try (ZipOutputStream zip = new ZipOutputStream(Files.newOutputStream(archive))) {
            zip.setLevel(0);
            entry(zip, "外部文件.png", new byte[]{4,5,6}, true);
            entry(zip, "合成一.MDS", project(31), true);
            entry(zip, "合成二.mds", project(89), false);
        }
        byte[] input = Files.readAllBytes(archive);
        var items = LegacyBundle.list(archive, () -> false);
        assertEquals(2, items.size());
        assertEquals(ZipEntry.STORED, items.get(0).method);
        assertEquals(ZipEntry.DEFLATED, items.get(1).method);
        emptyDestination();
        Path copy = LegacyBundle.extract(archive, items.get(1), destination, () -> false);
        assertTrue(copy.startsWith(destination));
        assertEquals("合成二.mds", copy.getFileName().toString());
        assertArrayEquals(project(89), Files.readAllBytes(copy));
        assertFalse(Files.exists(copy.resolveSibling("合成一.MDS")));
        assertFalse(Files.exists(copy.resolveSibling("外部文件.png")));
        assertArrayEquals(input, Files.readAllBytes(archive));
        Path web = LegacyBundle.extract(archive, items.get(0), destination, () -> false);
        assertEquals("合成一.mds", web.getFileName().toString());
        assertArrayEquals(project(31), Files.readAllBytes(web));
    }

    @Test public void namesNeverBecomePathsAndCaseAliasesAreRejected() throws Exception {
        for (String name : new String[]{"../cross.mds", "/root.mds", "D:out.mds", "a/b.mds",
                "a\\b.mds", "a\u202eb.mds", "control\nname.mds"}) {
            one(name, project(1));
            assertThrows(IOException.class, () -> LegacyBundle.list(archive, () -> false));
        }
        try (ZipOutputStream zip = new ZipOutputStream(Files.newOutputStream(archive))) {
            entry(zip, "sheet.mds", project(1), true);
            entry(zip, "SHEET.MDS", project(2), true);
        }
        assertThrows(IOException.class, () -> LegacyBundle.list(archive, () -> false));
        assertFalse(Files.exists(destination.resolveSibling("cross.mds")));
        emptyDestination();
    }

    @Test public void rejectsUnixLinkEncryptedSplitTruncatedAndOversizedIndexesBeforeReadingPayloads()
            throws Exception {
        one("demo.mds", project(13));
        byte[] clean = Files.readAllBytes(archive);
        for (int mutation = 0; mutation < 7; mutation++) {
            ByteBuffer bytes = ByteBuffer.wrap(clean.clone()).order(ByteOrder.LITTLE_ENDIAN);
            int at = central(bytes);
            switch (mutation) {
                case 0 -> bytes.putInt(at + 38, 0120000 << 16);
                case 1 -> bytes.putShort(at + 8, (short) 1);
                case 2 -> bytes.putShort(clean.length - 18, (short) 1);
                case 3 -> bytes.putInt(at + 24, Integer.MAX_VALUE);
                case 4 -> bytes.putShort(clean.length - 12, (short) 65535);
                case 5 -> bytes.put(30, (byte) 'x');
                case 6 -> bytes.putInt(at + 42, -1);
            }
            Files.write(archive, bytes.array());
            assertThrows(IOException.class, () -> LegacyBundle.list(archive, () -> false));
        }
        Files.write(archive, Arrays.copyOf(clean, clean.length - 2));
        assertThrows(IOException.class, () -> LegacyBundle.list(archive, () -> false));
        emptyDestination();
    }

    @Test public void validOuterCrcCannotMaskCorruptProjectDataAndViceVersa() throws Exception {
        byte[] malformed = project(20);
        malformed[malformed.length - 1] ^= 1;
        one("sheet.mds", malformed);
        var wrongDigest = LegacyBundle.list(archive, () -> false).get(0);
        assertThrows(IOException.class,
                () -> LegacyBundle.extract(archive, wrongDigest, destination, () -> false));
        emptyDestination();
        // A valid MDS inserted into an old ZIP with a mismatched CRC.
        ByteBuffer b = ByteBuffer.wrap(Files.readAllBytes(archive)).order(ByteOrder.LITTLE_ENDIAN);
        int n = central(b);
        b.put(n - 1, (byte) (b.get(n - 1) ^ 1));
        Files.write(archive, b.array());
        assertThrows(IOException.class,
                () -> LegacyBundle.extract(archive, wrongDigest, destination, () -> false));
        emptyDestination();
    }

    @Test public void replacementAndCancellationDoNotPublishAPartialCopy() throws Exception {
        one("page.mds", project(2));
        var old = LegacyBundle.list(archive, () -> false).get(0);
        one("page.mds", project(3));
        assertThrows(IOException.class,
                () -> LegacyBundle.extract(archive, old, destination, () -> false));
        var current = LegacyBundle.list(archive, () -> false).get(0);
        AtomicInteger calls = new AtomicInteger();
        assertThrows(InterruptedIOException.class,
                () -> LegacyBundle.extract(archive, current, destination, () -> calls.incrementAndGet() >= 4));
        emptyDestination();
    }

    @Test public void directFileVerificationChecksEveryBlockAndCopyCancellationStopsAtChunkBoundaries()
            throws Exception {
        Path selected = temp.newFile("selected.mds").toPath();
        byte[] data = project(44);
        Files.write(selected, data);
        LegacyBundle.verify(selected, () -> false);
        data[data.length - 1] ^= 1;
        Files.write(selected, data);
        assertThrows(IOException.class, () -> LegacyBundle.verify(selected, () -> false));
        ByteArrayInputStream input = new ByteArrayInputStream(new byte[300000]);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        assertThrows(IOException.class, () -> Documents.transfer(input, out, 300000, () -> out.size() != 0));
        assertTrue(out.size() > 0 && out.size() < 300000);
        assertTrue(input.available() > 0);
    }
}
