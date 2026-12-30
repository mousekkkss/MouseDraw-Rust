package studio.mousedraw.rust;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Objects;
import java.util.function.BooleanSupplier;

/** Bounded SAF transfers. No URI, path or document bytes are retained here. */
final class DocumentStreams {
    private static final int SAMPLE = 8192;
    private DocumentStreams() {}

    interface Destination {
        OutputStream open(String mode) throws IOException;
    }

    interface Verification {
        InputStream open() throws IOException;
    }

    private static MessageDigest digest() {
        try { return MessageDigest.getInstance("SHA-256"); }
        catch (NoSuchAlgorithmException unavailable) { throw new AssertionError(unavailable); }
    }

    static long copy(InputStream source, OutputStream dest, long limit, BooleanSupplier cancelled)
            throws IOException {
        return pump(source, dest, limit, cancelled, null);
    }

    private static long pump(InputStream source, OutputStream dest, long limit,
                             BooleanSupplier cancelled, MessageDigest hash) throws IOException {
        byte[] block = new byte[256 * 1024];
        long written = 0;
        while (true) {
            if (cancelled != null && cancelled.getAsBoolean()) throw new IOException("已停止导入");
            int count = source.read(block);
            if (count == -1) return written;
            if (count <= 0 || count > block.length || count > limit - written) {
                throw new IOException("Invalid stream or insufficient storage");
            }
            if (dest != null) dest.write(block, 0, count);
            if (hash != null) hash.update(block, 0, count);
            written += count;
        }
    }

    /** An explicit descriptor range is binding. Query metadata can be stale,
     * omitted or refer to compressed storage instead of the readable stream. */
    static boolean stage(InputStream in, OutputStream out, long limit, long range, long advertised,
                         BooleanSupplier cancelled) throws IOException {
        if (in == null || limit <= 0 || range > limit) throw new IOException("Invalid input length");
        long bytes = copy(in, out, range > 0 ? range : limit, cancelled);
        if (bytes == 0 || range > 0 && bytes != range) throw new IOException("Short document");
        return advertised <= 0 || advertised == bytes;
    }

    static File local(String path, File files, File cache) throws IOException {
        File requested = new File(path);
        if (!requested.isAbsolute() || Files.isSymbolicLink(requested.toPath())) {
            throw new IOException("Invalid export path");
        }
        Path item = requested.getCanonicalFile().toPath();
        if (!item.startsWith(files.getCanonicalFile().toPath())
                && !item.startsWith(cache.getCanonicalFile().toPath())) {
            throw new IOException("Invalid export location");
        }
        return item.toFile();
    }

    private static BasicFileAttributes attributes(File file) throws IOException {
        BasicFileAttributes a = Files.readAttributes(file.toPath(), BasicFileAttributes.class,
                LinkOption.NOFOLLOW_LINKS);
        if (!a.isRegularFile() || a.size() <= 0) throw new IOException("Missing source");
        return a;
    }

    private static void sample(FileChannel channel, long offset, int count, MessageDigest digest)
            throws IOException {
        ByteBuffer bytes = ByteBuffer.allocate(count);
        while (bytes.hasRemaining()) {
            if (channel.read(bytes, offset + bytes.position()) <= 0) throw new IOException("Source changed");
        }
        digest.update(bytes.array());
    }

    // A picker can remain open while a new native revision is committed.
    // Include both MDS superblocks and the file tail. The complete payload
    // is hashed in flight below, without a third full read of a large source.
    private static byte[] receipt(File file, BasicFileAttributes before, FileChannel channel)
            throws IOException {
        long length = before.size();
        if (channel.size() != length) throw new IOException("Source changed");
        MessageDigest hash = digest();
        hash.update(file.getPath().getBytes(StandardCharsets.UTF_8));
        hash.update(ByteBuffer.allocate(8).putLong(length).array());
        if (before.fileKey() != null) {
            hash.update(ByteBuffer.allocate(4).putInt(before.fileKey().hashCode()).array());
        }
        hash.update(before.lastModifiedTime().toString().getBytes(StandardCharsets.UTF_8));
        int first = (int) Math.min(SAMPLE, length);
        sample(channel, 0, first, hash);
        int last = (int) Math.min(SAMPLE, length - first);
        if (last > 0) sample(channel, length - last, last, hash);
        BasicFileAttributes after = attributes(file);
        if (after.size() != length || !before.lastModifiedTime().equals(after.lastModifiedTime())
                || !Objects.equals(before.fileKey(), after.fileKey())) {
            throw new IOException("Source changed");
        }
        return hash.digest();
    }

    static byte[] capture(File file) throws IOException {
        BasicFileAttributes before = attributes(file);
        try (FileInputStream in = new FileInputStream(file)) {
            return receipt(file, before, in.getChannel());
        }
    }

    private static OutputStream destination(Destination output) throws IOException {
        OutputStream opened;
        try {
            opened = output.open("wt");
        } catch (FileNotFoundException | IllegalArgumentException | UnsupportedOperationException unsupported) {
            // Some create-only providers implement just "w". Never retry a
            // security exception, a null result, a partial write or a failed close.
            opened = output.open("w");
        }
        if (opened == null) throw new IOException("Destination unavailable");
        return opened;
    }

    /** True only after exact length and SHA-256 readback. False means the
     * provider closed the output but cannot grant immediate read access. */
    static boolean publish(File file, byte[] selected, Destination output, Verification verification)
            throws IOException {
        if (selected == null || selected.length != 32) throw new IOException("Missing source receipt");
        BasicFileAttributes before = attributes(file);
        MessageDigest sent = digest();
        long length = before.size();
        try (FileInputStream in = new FileInputStream(file)) {
            if (!MessageDigest.isEqual(selected, receipt(file, before, in.getChannel()))) {
                throw new IOException("Source changed before export");
            }
            try (OutputStream out = destination(output)) {
                if (pump(in, out, length, null, sent) != length) throw new IOException("Short source");
                out.flush();
            }
            if (!MessageDigest.isEqual(selected, receipt(file, before, in.getChannel()))) {
                throw new IOException("Source changed during export");
            }
        }

        InputStream opened;
        try {
            opened = verification.open();
        } catch (IOException | SecurityException | IllegalArgumentException | UnsupportedOperationException noRead) {
            return false;
        }
        if (opened == null) return false;
        MessageDigest received = digest();
        try (InputStream in = opened) {
            if (pump(in, null, length, null, received) != length
                    || !MessageDigest.isEqual(sent.digest(), received.digest())) {
                throw new IOException("Destination content differs");
            }
        }
        return true;
    }
}
