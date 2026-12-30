package studio.mousedraw.rust;

import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InterruptedIOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.Channels;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;
import java.util.function.BooleanSupplier;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

import static studio.mousedraw.rust.LegacyMds.check;

/** Narrow reader for original-project ZIPs exported by the two old galleries.
 * No directory extraction. The only output is one explicitly selected MDS. */
final class LegacyBundle {
    private LegacyBundle() {}
    private static final int MAX_FILES = 1024;
    private static final int MAX_DIRECTORY = 2 << 20;

    static final class Item {
        final String name;
        final long size, crc, packed;
        final int method;
        Item(String name, long size, long crc, long packed, int method) {
            this.name = name;
            this.size = size;
            this.crc = crc;
            this.packed = packed;
            this.method = method;
        }
    }

    private static void poll(BooleanSupplier stopped) throws InterruptedIOException {
        if (stopped.getAsBoolean() || Thread.currentThread().isInterrupted()) {
            throw new InterruptedIOException("已停止导入");
        }
    }

    private static ByteBuffer read(FileChannel file, long offset, int length) throws IOException {
        ByteBuffer data = ByteBuffer.allocate(length).order(ByteOrder.LITTLE_ENDIAN);
        while (data.hasRemaining()) {
            int n = file.read(data, offset);
            check(n > 0);
            offset += n;
        }
        data.flip();
        return data;
    }

    private static int word(ByteBuffer b, int pos) { return b.getShort(pos) & 65535; }
    private static long dword(ByteBuffer b, int pos) { return b.getInt(pos) & 0xffffffffL; }

    /** Reject ZIP64, split, encrypted, nested and ambiguous archives before
     * ZipFile can allocate an unbounded central-directory index. Both old
     * exporters produce flat regular files with no archive comment. */
    static ArrayList<Item> list(Path copy, BooleanSupplier stopped) throws IOException {
        poll(stopped);
        ArrayList<Item> items = new ArrayList<>();
        Set<String> names = new HashSet<>();
        try (FileChannel input = FileChannel.open(copy, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
            long length = input.size();
            check(length >= 22 && length <= LegacyMds.DOCUMENT_LIMIT);
            ByteBuffer e = read(input, length - 22, 22);
            int count = word(e, 10);
            long start = dword(e, 16), size = dword(e, 12);
            check(e.getInt(0) == 0x06054b50 && e.getInt(4) == 0 && word(e, 20) == 0
                    && count > 0 && count <= MAX_FILES && count == word(e, 8)
                    && size >= 46L * count && size <= MAX_DIRECTORY && start + size == length - 22);
            ByteBuffer entries = read(input, start, (int) size);
            int at = 0;
            long previousEnd = 0, expanded = 0;
            for (int index = 0; index < count; index++) {
                poll(stopped);
                check(at <= size - 46 && entries.getInt(at) == 0x02014b50);
                int nameLength = word(entries, at + 28);
                int extra = word(entries, at + 30), comment = word(entries, at + 32);
                int next = at + 46 + nameLength + extra + comment;
                int flags = word(entries, at + 8), method = word(entries, at + 10);
                long attributes = dword(entries, at + 38);
                int mode = (int) (attributes >>> 16) & 0170000;
                check(next <= size && nameLength > 0 && nameLength <= 1024
                        && extra <= 8192 && comment <= 4096 && word(entries, at + 34) == 0
                        && (flags & ~0x80e) == 0 && (method == ZipEntry.STORED || method == ZipEntry.DEFLATED)
                        && (mode == 0 || mode == 0100000) && (attributes & 0x10) == 0);
                String name = java.nio.charset.StandardCharsets.UTF_8.newDecoder()
                        .decode(ByteBuffer.wrap(entries.array(), at + 46, nameLength)).toString();
                String folded = name.toLowerCase(Locale.ROOT);
                check(!name.equals(".") && !name.equals("..") && !name.contains("/")
                        && !name.contains("\\") && !name.contains(":")
                        && !name.matches("(?s).*[\\p{Cntrl}\\p{Cf}].*") && names.add(folded));
                long local = dword(entries, at + 42);
                long raw = dword(entries, at + 24), packed = dword(entries, at + 20);
                long crc = dword(entries, at + 16);
                expanded += raw;
                check(expanded <= LegacyMds.DOCUMENT_LIMIT && raw <= Math.max(1L << 20, packed * 256)
                        && (method != ZipEntry.STORED || raw == packed)
                        && local >= previousEnd && local + 30 + nameLength <= start);
                ByteBuffer fixed = read(input, local, 30 + nameLength);
                check(fixed.getInt(0) == 0x04034b50 && word(fixed, 6) == flags
                        && word(fixed, 8) == method && word(fixed, 26) == nameLength);
                for (int i = 0; i < nameLength; i++) {
                    check(fixed.get(30 + i) == entries.get(at + 46 + i));
                }
                if ((flags & 8) == 0) {
                    check(dword(fixed, 14) == crc && dword(fixed, 18) == packed && dword(fixed, 22) == raw);
                }
                previousEnd = local + 30 + nameLength + word(fixed, 28) + packed;
                check(previousEnd <= start);
                if (folded.endsWith(".mds") && name.length() > 4 && raw > 48) {
                    items.add(new Item(name, raw, crc, packed, method));
                }
                at = next;
            }
            check(at == size && !items.isEmpty());
        }
        return items;
    }

    static void verify(Path copy, BooleanSupplier stopped) throws IOException {
        poll(stopped);
        try (FileChannel file = FileChannel.open(copy, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
            LegacyMds m = LegacyMds.read(file, LegacyMds.Kind.DOCUMENT, "");
            DataInputStream input = new DataInputStream(Channels.newInputStream(file));
            byte[] block = new byte[LegacyMds.MAX_BLOCK];
            MessageDigest digest = LegacyMds.digest();
            for (int i = 0; i < m.count; i++) {
                poll(stopped);
                int n = m.size(i);
                input.readFully(block, 0, n);
                digest.update(block, 0, n);
                check(LegacyMds.hex(digest.digest(), 0).equals(m.hash(i)));
            }
            check(file.position() == file.size());
        }
    }

    static Path extract(Path copy, Item selection, Path cache, BooleanSupplier stopped) throws IOException {
        // The catalog may have been displayed for a while. Do not trust new
        // lengths, names or CRCs from a replaced file.
        boolean found = false;
        for (Item item : list(copy, stopped)) {
            if (item.name.equals(selection.name) && item.size == selection.size && item.crc == selection.crc
                    && item.method == selection.method && item.packed == selection.packed) found = true;
        }
        check(found && Files.isDirectory(cache, LinkOption.NOFOLLOW_LINKS)
                && cache.toFile().getUsableSpace() >= selection.size + (64L << 20));
        String name = LegacyLibrary.title(selection.name.substring(0, selection.name.length() - 4));
        Path stage = Files.createTempDirectory(cache, LegacyCopies.PREFIX);
        Path file = stage.resolve("copy.part"), result = stage.resolve(name + ".mds");
        boolean created = false, complete = false;
        try {
            try (ZipFile archive = new ZipFile(copy.toFile())) {
                ZipEntry entry = archive.getEntry(selection.name);
                check(entry != null && !entry.isDirectory() && entry.getSize() == selection.size
                        && entry.getCompressedSize() == selection.packed && entry.getCrc() == selection.crc
                        && entry.getMethod() == selection.method);
                try (InputStream input = archive.getInputStream(entry);
                     FileChannel output = FileChannel.open(file, StandardOpenOption.CREATE_NEW,
                             StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                    created = true;
                    byte[] buffer = new byte[128 * 1024];
                    CRC32 crc = new CRC32();
                    long remaining = selection.size;
                    while (remaining > 0) {
                        poll(stopped);
                        int n = input.read(buffer, 0, (int) Math.min(buffer.length, remaining));
                        check(n > 0);
                        crc.update(buffer, 0, n);
                        ByteBuffer part = ByteBuffer.wrap(buffer, 0, n);
                        while (part.hasRemaining()) check(output.write(part) > 0);
                        remaining -= n;
                    }
                    check(input.read() == -1 && crc.getValue() == selection.crc);
                    output.force(true);
                }
            }
            verify(file, stopped);
            poll(stopped);
            Files.move(file, result);
            complete = true;
            return result;
        } finally {
            if (!complete) {
                if (created) Files.deleteIfExists(file);
                Files.deleteIfExists(stage);
            }
        }
    }
}
