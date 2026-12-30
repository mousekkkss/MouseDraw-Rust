package studio.mousedraw.rust;

import static org.junit.Assert.*;

import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.attribute.FileTime;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Random;
import java.util.concurrent.atomic.AtomicInteger;

public class DocumentStreamsTest {
    @Rule public TemporaryFolder storage = new TemporaryFolder();

    private static byte[] payload() {
        byte[] bytes = new byte[614_911];
        new Random(499).nextBytes(bytes);
        return bytes;
    }

    private File create(byte[] bytes) throws IOException {
        File file = storage.newFile();
        Files.write(file.toPath(), bytes);
        return file;
    }

    @Test public void declaredRangeMustBeExactButMetadataMayDescribeCompressedStorage() throws Exception {
        byte[] bytes = payload();
        for (long reported : new long[] {-1, 0, 500, bytes.length, bytes.length * 2L}) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            boolean consistent = DocumentStreams.stage(new ByteArrayInputStream(bytes), out, bytes.length,
                    -1, reported, null);
            assertEquals(reported <= 0 || reported == bytes.length, consistent);
            assertArrayEquals(bytes, out.toByteArray());
        }
        assertThrows(IOException.class, () -> DocumentStreams.stage(new ByteArrayInputStream(bytes),
                new ByteArrayOutputStream(), Long.MAX_VALUE, bytes.length + 1, 0, null));
        assertThrows(IOException.class, () -> DocumentStreams.stage(new ByteArrayInputStream(bytes),
                new ByteArrayOutputStream(), Long.MAX_VALUE, bytes.length - 1, bytes.length, null));
        assertThrows(IOException.class, () -> DocumentStreams.stage(new ByteArrayInputStream(bytes),
                new ByteArrayOutputStream(), 100, bytes.length, 0, null));
        assertThrows(IOException.class, () -> DocumentStreams.stage(new ByteArrayInputStream(new byte[0]),
                new ByteArrayOutputStream(), Long.MAX_VALUE, -1, -1, null));
    }

    @Test public void verifyOnlyAfterCloseAndReadEveryByteIncludingTheTail() throws Exception {
        byte[] bytes = payload();
        File f = create(bytes);
        byte[] ticket = DocumentStreams.capture(f);
        AtomicInteger closed = new AtomicInteger();
        ByteArrayOutputStream out = new ByteArrayOutputStream() {
            @Override public void close() throws IOException { super.close(); closed.incrementAndGet(); }
        };
        assertTrue(DocumentStreams.publish(f, ticket, mode -> {
            assertEquals("wt", mode);
            return out;
        }, () -> {
            assertEquals(1, closed.get());
            return new ByteArrayInputStream(out.toByteArray());
        }));
        assertArrayEquals(bytes, out.toByteArray());
        for (int delta : new int[] {-1, 0, 1}) {
            byte[] altered = Arrays.copyOf(bytes, bytes.length + delta);
            if (delta == 0) altered[altered.length / 2] ^= 1;
            assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket,
                    mode -> new ByteArrayOutputStream(), () -> new ByteArrayInputStream(altered)));
        }
        assertArrayEquals(bytes, Files.readAllBytes(f.toPath()));
    }

    @Test public void createOnlyProviderNeedsReadbackForVerifiedStatus() throws Exception {
        File f = create(payload());
        byte[] ticket = DocumentStreams.capture(f);
        ArrayList<String> modes = new ArrayList<>();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        assertFalse(DocumentStreams.publish(f, ticket, mode -> {
            modes.add(mode);
            if (mode.equals("wt")) throw new FileNotFoundException();
            return out;
        }, () -> { throw new SecurityException(); }));
        assertEquals(Arrays.asList("wt", "w"), modes);
        assertArrayEquals(payload(), out.toByteArray());
        assertFalse(DocumentStreams.publish(f, ticket, mode -> new ByteArrayOutputStream(), () -> null));
    }

    @Test public void denialNullOutputAndCloseFailureNeverTriggerASecondWrite() throws Exception {
        File f = create(payload());
        byte[] ticket = DocumentStreams.capture(f);
        AtomicInteger calls = new AtomicInteger();
        DocumentStreams.Verification never = () -> { throw new AssertionError("read on failed output"); };
        assertThrows(SecurityException.class, () -> DocumentStreams.publish(f, ticket,
                mode -> { calls.incrementAndGet(); throw new SecurityException(); }, never));
        assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket,
                mode -> { calls.incrementAndGet(); return null; }, never));
        assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket, mode -> {
            calls.incrementAndGet();
            return new ByteArrayOutputStream() {
                @Override public void close() throws IOException { throw new IOException("provider close failed"); }
            };
        }, never));
        assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket, mode -> {
            calls.incrementAndGet();
            return new OutputStream() {
                @Override public void write(int value) throws IOException { throw new IOException("full"); }
            };
        }, never));
        assertEquals(4, calls.get());
    }

    @Test public void changedRevisionAndLostReceiptAreRejectedBeforeOpeningTheTarget() throws Exception {
        byte[] bytes = payload();
        File f = create(bytes);
        FileTime original = Files.getLastModifiedTime(f.toPath());
        byte[] ticket = DocumentStreams.capture(f);
        DocumentStreams.Destination never = mode -> { throw new AssertionError("opened destination"); };
        assertThrows(IOException.class, () -> DocumentStreams.publish(f, null, never, () -> null));
        for (int changed : new int[] {4, 4096 + 19, bytes.length - 1}) {
            byte[] replacement = bytes.clone();
            replacement[changed] ^= 1;
            Files.write(f.toPath(), replacement);
            Files.setLastModifiedTime(f.toPath(), original);
            assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket, never, () -> null));
        }
        assertThrows(IOException.class, () -> DocumentStreams.publish(create(bytes), ticket, never, () -> null));
    }

    @Test public void changedSourceDuringTransferCannotReportSuccess() throws Exception {
        byte[] bytes = payload();
        File f = create(bytes);
        byte[] ticket = DocumentStreams.capture(f);
        assertThrows(IOException.class, () -> DocumentStreams.publish(f, ticket,
                mode -> new ByteArrayOutputStream() {
                    @Override public void close() throws IOException {
                        byte[] next = bytes.clone();
                        next[4096] ^= 1;
                        Files.write(f.toPath(), next);
                    }
                }, () -> new ByteArrayInputStream(bytes)));
    }

    @Test public void sourceCannotEscapePrivateRootsOrReferToAnEmptyFile() throws IOException {
        File files = storage.newFolder("files");
        File cache = storage.newFolder("cache");
        File other = storage.newFolder("files-next");
        File denied = new File(other, "note");
        Files.write(denied.toPath(), payload());
        assertThrows(IOException.class, () -> DocumentStreams.local(denied.getPath(), files, cache));
        assertThrows(IOException.class, () -> DocumentStreams.local(
                new File(files, "../files-next/note").getPath(), files, cache));
        assertThrows(IOException.class, () -> DocumentStreams.capture(storage.newFile()));
        File staged = new File(cache, "draft");
        Files.write(staged.toPath(), payload());
        assertEquals(staged.getCanonicalFile(), DocumentStreams.local(staged.getAbsolutePath(), files, cache));
    }
}
