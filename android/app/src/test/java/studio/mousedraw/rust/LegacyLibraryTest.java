package studio.mousedraw.rust;

import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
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

import static org.junit.Assert.*;

/** Synthetic single-tile documents only. No Context, WebView, NDK or device. */
public class LegacyLibraryTest {
    @Rule public TemporaryFolder temp = new TemporaryFolder();
    private static final String BOOK = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    private static final byte[] HI = {0, 20, 60, 90, (byte) 255}, LO = {0, 8, 2, 6, 0};
    private static final byte[] ASSET = {7, 11, 13, 17, 19, 23};
    private Path files, cache, book;
    private LegacyLibrary library;

    @Before public void create() throws Exception {
        files = temp.newFolder("old").toPath();
        cache = temp.newFolder("new").toPath();
        book = Files.createDirectories(files.resolve("native-library-v1").resolve(BOOK));
        library = new LegacyLibrary(files, () -> false);
    }

    private static byte[] utf8(String text) { return text.getBytes(StandardCharsets.UTF_8); }

    private static byte[] hash(byte[] bytes) throws Exception {
        return MessageDigest.getInstance("SHA-256").digest(bytes);
    }

    private static String hex(byte[] bytes) throws Exception {
        StringBuilder text = new StringBuilder();
        for (byte b : hash(bytes)) text.append(Integer.toHexString(256 + (b & 255)).substring(1));
        return text.toString();
    }

    private static byte[] join(byte[]... parts) throws IOException {
        ByteArrayOutputStream all = new ByteArrayOutputStream();
        for (byte[] bytes : parts) all.write(bytes);
        return all.toByteArray();
    }

    private static void crc(byte[] bytes) {
        CRC32 sum = new CRC32();
        sum.update(bytes, 16, bytes.length - 16);
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).putInt(12, (int) sum.getValue());
    }

    private static byte[] header(int revision, boolean deep) throws Exception {
        byte[] json = utf8("{\"dpi\":300,\"width\":1,\"height\":1,\"nativeRevision\":" + revision
                + ",\"layers\":[{\"id\":\"a\",\"name\":\"合成\",\"image\":0}],"
                + (deep ? "\"depth\":16,\"assets\":[{\"parts\":[2],\"size\":6}]," : "")
                + "\"unknown\":{\"v\":[null,42,\"保留\"]}}");
        byte[][] blocks = deep ? new byte[][]{HI, LO, ASSET} : new byte[][]{LO};
        int planes = deep ? 2 : 1;
        int length = 48 + json.length + planes * 4 + blocks.length * 36;
        ByteBuffer h = ByteBuffer.allocate(length).order(ByteOrder.LITTLE_ENDIAN);
        h.put(new byte[]{77,68,83,26,48,48,48,49}).putInt(length).putInt(0);
        h.putInt(json.length).putInt(0).putInt(blocks.length).putInt(planes);
        h.putShort((short) 256).putShort((short) (deep ? 3 : 0));
        h.putShort((short) 1).putShort((short) 1).putFloat(300).putShort((short) 1).putShort((short) 0);
        h.put(json);
        for (int i = 0; i < planes; i++) h.putInt(i);
        for (byte[] b : blocks) h.putInt(b.length).put(hash(b));
        crc(h.array());
        return h.array();
    }

    private Path pack(byte[] advertised, byte[] actual) throws Exception {
        byte[] table = ByteBuffer.allocate(40).put(hash(advertised)).putInt(advertised.length).putInt(1).array();
        Path dir = Files.createDirectories(book.resolve("packs"));
        return Files.write(dir.resolve(hex(table) + ".mdp"), join(actual, table));
    }

    private Path loose(byte[] data) throws Exception {
        Path dir = Files.createDirectories(book.resolve("objects"));
        return Files.write(dir.resolve(hex(data)), data);
    }

    private LegacyLibrary.Project first() throws Exception {
        LegacyLibrary.Catalog<LegacyLibrary.Project> catalog = library.discover();
        assertEquals(1, catalog.items.size());
        return catalog.items.get(0);
    }

    private LegacyLibrary.Edition current() throws Exception {
        return library.editions(first()).items.get(0);
    }

    private void emptyCache() throws Exception {
        try (DirectoryStream<Path> all = Files.newDirectoryStream(cache)) {
            assertFalse(all.iterator().hasNext());
        }
    }

    @Test public void journalCombinesPackLooseAndStandaloneWithoutChangingAnyOriginal() throws Exception {
        byte[] pending = header(9, true), old = join(header(3, false), LO);
        Files.write(book.resolve("pending.mdh"), pending);
        Files.write(book.resolve("previous.mdh"), header(2, false));
        Files.write(book.resolve("canvas.mds"), old);
        Files.write(book.resolve("details.json"), utf8("{"));
        Files.write(book.resolve("details.json.bak"),
                utf8("{\"name\":\"页一\",\"folder\":\"练习\",\"pinned\":true,\"bin\":true}"));
        Path pack = pack(HI, HI), loose = loose(ASSET);
        byte[] original = Files.readAllBytes(pack);
        LegacyLibrary.Project project = first();
        assertEquals("练习", project.folder);
        assertTrue(project.pinned && project.bin);
        LegacyLibrary.Catalog<LegacyLibrary.Edition> entries = library.editions(project);
        assertEquals(3, entries.items.size());
        assertEquals(9, entries.items.get(0).revision);
        assertEquals(3, entries.items.get(1).revision);
        Path out = LegacyBlocks.restore(library, entries.items.get(0), cache);
        assertTrue(out.startsWith(cache));
        assertEquals("页一.mds", out.getFileName().toString());
        assertArrayEquals(join(pending, HI, LO, ASSET), Files.readAllBytes(out));
        assertArrayEquals(pending, Files.readAllBytes(book.resolve("pending.mdh")));
        assertArrayEquals(old, Files.readAllBytes(book.resolve("canvas.mds")));
        assertArrayEquals(original, Files.readAllBytes(pack));
        assertArrayEquals(ASSET, Files.readAllBytes(loose));
        assertArrayEquals(utf8("{"), Files.readAllBytes(book.resolve("details.json")));
        assertTrue(Files.exists(book.resolve("details.json.bak")));
        Path again = LegacyBlocks.restore(library, entries.items.get(0), cache);
        assertNotEquals(out, again);
        assertArrayEquals(Files.readAllBytes(out), Files.readAllBytes(again));
    }

    @Test public void oldProtectedVersionsStaySeparateAndNeverReplaceALocalRevision() throws Exception {
        Path versions = Files.createDirectory(book.resolve("versions"));
        String pair = hex(HI);
        for (String side : Arrays.asList("pc", "pad")) {
            String name = "1700000000000-" + side + "-" + pair + ".mdh";
            Files.write(versions.resolve(name), header(side.equals("pc") ? 77 : 55, false));
        }
        Files.write(book.resolve("pending.mdh.bak"), header(1, false));
        Files.write(book.resolve("pending.mdh.new"), header(99, false));
        Files.write(versions.resolve("not-a-version.mdh"), header(80, false));
        loose(LO);
        LegacyLibrary.Catalog<LegacyLibrary.Edition> entries = library.editions(first());
        assertEquals(3, entries.items.size());
        assertEquals(1, entries.items.get(0).revision);
        assertTrue(entries.items.get(1).source.contains("电脑"));
        assertTrue(entries.items.get(2).source.contains("平板"));
        assertArrayEquals(join(header(77, false), LO),
                Files.readAllBytes(LegacyBlocks.restore(library, entries.items.get(1), cache)));
    }

    private Path rescue(String key, String rev) throws Exception {
        Path dir = Files.createDirectories(files.resolve("completed-mds-v1").resolve(hex(utf8(key))));
        byte[] data = header(5, false);
        try (DataOutputStream out = new DataOutputStream(Files.newOutputStream(dir.resolve("current")))) {
            out.writeUTF(key);
            out.writeUTF(rev);
            out.writeLong(data.length + LO.length);
            out.writeLong(1700000000000L);
            out.writeInt(data.length);
            out.write(data);
        }
        Files.write(dir.resolve(hex(LO)), LO);
        return dir;
    }

    @Test public void modifiedUtfAndRescueDigestAreCheckedWithoutOpeningAStoredPath() throws Exception {
        byte[] full = join(header(5, false), LO);
        String key = "fictional/../../测试\uD83D\uDD8C.mds";
        Path dir = rescue(key, hex(full));
        LegacyLibrary.Edition edition = current();
        assertEquals(1700000000000L, edition.date);
        Path out = LegacyBlocks.restore(library, edition, cache);
        assertTrue(out.startsWith(cache));
        assertEquals("测试\uD83D\uDD8C.mds", out.getFileName().toString());
        assertArrayEquals(full, Files.readAllBytes(out));
        assertTrue(Files.exists(dir.resolve("current")));
        assertTrue(Files.exists(dir.resolve(hex(LO))));
    }

    @Test public void aRescueWithValidBlocksButWrongWholeFileDigestIsNotPublished() throws Exception {
        rescue("demo/a.mds", hex(HI));
        LegacyLibrary.Edition edition = current();
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, edition, cache));
        emptyCache();
    }

    @Test public void packFooterAndPayloadHaveIndependentIntegrityChecks() throws Exception {
        Files.write(book.resolve("pending.mdh"), header(8, false));
        Path bad = pack(LO, HI);
        LegacyLibrary.Edition edition = current();
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, edition, cache));
        emptyCache();
        byte[] data = Files.readAllBytes(bad);
        System.arraycopy(LO, 0, data, 0, LO.length);
        Files.write(bad, data);
        Files.move(bad, bad.resolveSibling(hex(HI) + ".mdp"));
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, edition, cache));
        emptyCache();
        loose(LO);
        assertArrayEquals(join(header(8, false), LO),
                Files.readAllBytes(LegacyBlocks.restore(library, edition, cache)));
    }

    @Test public void corruptOrChangedHeadersNeverFallbackToARandomOlderSave() throws Exception {
        Path live = Files.write(book.resolve("pending.mdh"), header(11, false));
        byte[] crcFailure = header(3, false);
        crcFailure[12] ^= 1;
        Files.write(book.resolve("previous.mdh"), crcFailure);
        byte[] badRef = header(10, false);
        badRef[badRef.length - 40] = 1;
        crc(badRef);
        Files.write(book.resolve("canvas.mds"), join(badRef, LO));
        LegacyLibrary.Catalog<LegacyLibrary.Edition> entries = library.editions(first());
        assertEquals(2, entries.rejected);
        assertEquals(1, entries.items.size());
        Files.write(live, header(12, false));
        loose(LO);
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, entries.items.get(0), cache));
        emptyCache();
    }

    @Test public void brokenLargeAndTruncatedHeadersCannotAllocateAnUnboundedBuffer() throws Exception {
        byte[] bad = header(34, false);
        ByteBuffer.wrap(bad).order(ByteOrder.LITTLE_ENDIAN).putInt(8, Integer.MAX_VALUE);
        Files.write(book.resolve("pending.mdh"), bad);
        Files.write(book.resolve("pending.mdh.bak"), Arrays.copyOf(header(10, false), 48));
        Files.write(book.resolve("canvas.mds"), header(9, false));
        LegacyLibrary.Catalog<LegacyLibrary.Edition> catalog = library.editions(first());
        assertTrue(catalog.items.isEmpty());
        assertEquals(3, catalog.rejected);
    }

    @Test public void inPlaceDirectoryLookupComparesEveryDigestByteAndKeepsOriginalOrder() throws Exception {
        byte[] data = header(7, true);
        int at = data.length - 3 * 36 + 4;
        for (int i = 0; i < 3; i++) Arrays.fill(data, at + i * 36, at + i * 36 + 32, (byte) 0);
        data[at + 31] = (byte) 255;
        data[at + 36 + 31] = 1;
        data[at + 72 + 31] = 42;
        crc(data);
        Path file = Files.write(book.resolve("pending.mdh"), data);
        LegacyMds parsed = current().reopen(library);
        assertArrayEquals(data, parsed.header);
        for (int i = 0; i < 3; i++) {
            int offset = at + 36 * i;
            assertEquals(i, parsed.lookup(data, offset));
            byte[] digest = Arrays.copyOfRange(data, offset, offset + 32);
            assertTrue(parsed.matches(i, digest));
            digest[0] = 1;
            assertEquals(-1, parsed.lookup(digest, 0));
        }
        assertEquals(-1, parsed.lookup(data, data.length - 31));
        data[at + 31] = 42;
        crc(data);
        Files.write(file, data);
        assertEquals(1, library.editions(first()).rejected);
    }

    @Test public void aMissingSelectedBlockNeverRollsBackToTheOlderCompleteRevision() throws Exception {
        Files.write(book.resolve("canvas.mds"), join(header(3, false), LO));
        Files.write(book.resolve("pending.mdh"), header(4, true));
        loose(HI);
        LegacyLibrary.Catalog<LegacyLibrary.Edition> entries = library.editions(first());
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, entries.items.get(0), cache));
        emptyCache();
        Path earlier = LegacyBlocks.restore(library, entries.items.get(1), cache);
        assertArrayEquals(join(header(3, false), LO), Files.readAllBytes(earlier));
    }

    @Test public void revokedWorkDropsOnlyItsOwnTemporaryFile() throws Exception {
        byte[] source = join(header(3, false), LO);
        Files.write(book.resolve("canvas.mds"), source);
        LegacyLibrary.Edition edition = current();
        AtomicInteger calls = new AtomicInteger();
        LegacyLibrary cancel = new LegacyLibrary(files, () -> calls.incrementAndGet() >= 4);
        assertThrows(InterruptedIOException.class, () -> LegacyBlocks.restore(cancel, edition, cache));
        emptyCache();
        assertArrayEquals(source, Files.readAllBytes(book.resolve("canvas.mds")));
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, edition, files));
    }

    @Test public void independentPreviewAndLinksNeverReadOtherDirectories() throws Exception {
        assertFalse(LegacyLibrary.eligible("studio.mousedraw.preview"));
        assertFalse(LegacyLibrary.eligible("studio.mousedraw.rust"));
        assertTrue(LegacyLibrary.eligible("studio.mousedraw"));
        Path unrelated = temp.newFolder("unrelated").toPath();
        Files.write(unrelated.resolve("pending.mdh"), header(5, false));
        Files.write(unrelated.resolve(hex(LO)), LO);
        Files.createSymbolicLink(book.resolve("pending.mdh"), unrelated.resolve("pending.mdh"));
        Files.createSymbolicLink(book.resolve("objects"), unrelated);
        Files.createSymbolicLink(book.resolveSibling("bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee"), unrelated);
        assertTrue(library.discover().items.isEmpty());
        Files.write(book.resolve("previous.mdh"), header(6, false));
        LegacyLibrary.Edition edition = current();
        assertThrows(IOException.class, () -> LegacyBlocks.restore(library, edition, cache));
        emptyCache();
        assertArrayEquals(LO, Files.readAllBytes(unrelated.resolve(hex(LO))));
    }
}
