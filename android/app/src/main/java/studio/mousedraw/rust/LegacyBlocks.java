package studio.mousedraw.rust;

import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.channels.Channels;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.util.HashSet;
import java.util.Set;
import java.util.regex.Pattern;

import static studio.mousedraw.rust.LegacyMds.Kind;
import static studio.mousedraw.rust.LegacyMds.check;

/** Restores one selected header. Never substitute a different version just
 * because a payload was missing. Every alternate source must match the same
 * block digest and length inside this exact project. */
final class LegacyBlocks implements AutoCloseable {
    private static final Pattern PACK = Pattern.compile("[a-f0-9]{64}\\.mdp");
    private static final int PACK_BYTES = 12 << 20, PACK_ENTRIES = 128;
    private static final long RESERVE = 64L << 20;
    private final LegacyLibrary library;
    private final LegacyLibrary.Edition edition;
    private final LegacyMds plan;
    private final byte[] scratch = new byte[LegacyMds.MAX_BLOCK];
    private final MessageDigest sha = LegacyMds.digest();
    private Slice[] packs, documents;
    private FileChannel source;
    private Path sourcePath;

    private static final class Slice {
        final Path path;
        final long offset;
        final Slice next;
        Slice(Path path, long offset, Slice next) {
            this.path = path;
            this.offset = offset;
            this.next = next;
        }
    }

    private LegacyBlocks(LegacyLibrary library, LegacyLibrary.Edition edition) throws IOException {
        this.library = library;
        this.edition = edition;
        plan = edition.reopen(library);
    }

    static Path restore(LegacyLibrary library, LegacyLibrary.Edition edition, Path cache) throws IOException {
        Path base = cache.toAbsolutePath().normalize();
        check(!base.startsWith(library.root) && Files.isDirectory(base, LinkOption.NOFOLLOW_LINKS));
        // Only an exclusively created file in a new private cache directory is
        // writable. No copying, repairing or garbage collection inside a book.
        try (LegacyBlocks blocks = new LegacyBlocks(library, edition)) {
            check(base.toFile().getUsableSpace() >= blocks.plan.bytes + RESERVE);
            Path stage = Files.createTempDirectory(base, LegacyCopies.PREFIX);
            Path partial = stage.resolve("copy.part");
            String name = LegacyLibrary.title(edition.project.label);
            Path complete = stage.resolve(name + ".mds");
            boolean created = false, done = false;
            try {
                try (FileChannel output = FileChannel.open(partial, StandardOpenOption.CREATE_NEW,
                        StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                    created = true;
                    blocks.write(Channels.newOutputStream(output));
                    check(output.size() == edition.bytes);
                    output.force(true);
                }
                library.poll();
                blocks.close();
                Files.move(partial, complete);
                done = true;
                return complete;
            } finally {
                if (!done) {
                    if (created) Files.deleteIfExists(partial);
                    Files.deleteIfExists(stage);
                }
            }
        }
    }

    private void write(OutputStream out) throws IOException {
        MessageDigest whole = plan.rescue != null ? LegacyMds.digest() : null;
        out.write(plan.header);
        if (whole != null) whole.update(plan.header);
        long position = plan.header.length;
        for (int i = 0; i < plan.count; i++) {
            library.poll();
            int length = plan.size(i);
            if (!fetch(i, position, length)) throw new IOException("旧版工程缺少校验通过的数据块");
            out.write(scratch, 0, length);
            if (whole != null) whole.update(scratch, 0, length);
            position += length;
        }
        check(position == plan.bytes);
        if (whole != null) check(LegacyMds.hex(whole.digest(), 0).equals(edition.revisionHash));
    }

    private boolean fetch(int i, long offset, int length) throws IOException {
        Path dir = edition.project.dir;
        if (edition.kind == Kind.RESCUE) {
            String key = plan.hash(i);
            return verify(dir.resolve(key), 0, length, i, true)
                    || verify(dir.resolve(key + ".bak"), 0, length, i, true);
        }
        if (edition.kind == Kind.DOCUMENT && verify(edition.file, offset, length, i, false)) return true;
        // A healthy standalone file never needs a fallback index. A healthy
        // journal can be recovered without parsing another large MDS header.
        if (packs == null) indexPacks();
        for (Slice s = packs[i]; s != null; s = s.next) {
            if (verify(s.path, s.offset, length, i, false)) return true;
        }
        if (documents != null && fromDocument(i, length)) return true;
        if (verify(dir.resolve("objects").resolve(plan.hash(i)), 0, length, i, true)) return true;
        if (documents == null) {
            indexDocuments();
            return fromDocument(i, length);
        }
        return false;
    }

    private boolean fromDocument(int i, int length) throws IOException {
        for (Slice s = documents[i]; s != null; s = s.next) {
            if (verify(s.path, s.offset, length, i, false)) return true;
        }
        return false;
    }

    private static void read(FileChannel input, long at, ByteBuffer buffer) throws IOException {
        while (buffer.hasRemaining()) {
            int n = input.read(buffer, at);
            check(n > 0);
            at += n;
        }
    }

    private boolean verify(Path path, long offset, int length, int index, boolean exact)
            throws IOException {
        try {
            if (!path.equals(sourcePath)) {
                close();
                source = library.open(path);
                sourcePath = path;
            }
            if (exact && source.size() != length) return false;
            read(source, offset, ByteBuffer.wrap(scratch, 0, length));
            sha.update(scratch, 0, length);
            return plan.matches(index, sha.digest());
        } catch (IOException unreadable) {
            library.poll();
            return false;
        }
    }

    @Override public void close() throws IOException {
        if (source != null) {
            FileChannel old = source;
            source = null;
            sourcePath = null;
            old.close();
        }
    }

    private void register(Slice[] slots, Path path, byte[] directory, int digest, long offset, int length) {
        int i = plan.lookup(directory, digest);
        if (i < 0 || plan.size(i) != length) return;
        Slice head = slots[i];
        // Two complete documents and up to two copies in packs may supply
        // the same digest. No path or digest text is allocated per lookup.
        if (head == null || head.next == null) slots[i] = new Slice(path, offset, head);
    }

    private void indexDocuments() throws IOException {
        documents = new Slice[plan.count];
        Path dir = edition.project.dir;
        for (String name : new String[]{"canvas.mds.bak", "canvas.mds"}) {
            Path path = dir.resolve(name);
            if (path.equals(edition.file) || !library.file(path)) continue;
            try (FileChannel in = library.open(path)) {
                LegacyMds saved = LegacyMds.read(in, Kind.DOCUMENT, edition.project.id());
                long pos = saved.header.length;
                for (int i = 0; i < saved.count; i++) {
                    if ((i & 511) == 0) library.poll();
                    register(documents, path, saved.header, saved.digestOffset(i), pos, saved.size(i));
                    pos += saved.size(i);
                }
            } catch (IOException invalid) {
                library.poll();
            }
        }
    }

    private void indexPacks() throws IOException {
        packs = new Slice[plan.count];
        library.scan(edition.project.dir.resolve("packs"), 8192, path -> {
            if (!PACK.matcher(path.getFileName().toString()).matches()) return;
            try (FileChannel in = library.open(path)) {
                indexPack(path, in);
            } catch (IOException invalid) {
                // A damaged pack need not make an unrelated revision unreadable.
                library.poll();
            }
        });
    }

    private void indexPack(Path path, FileChannel in) throws IOException {
        // Packs have a big-endian trailing table, addressed by the table's
        // SHA-256. The payload digest is checked separately before writing.
        long length = in.size();
        check(length >= 42 && length <= PACK_BYTES + 36 * PACK_ENTRIES + 4);
        ByteBuffer count = ByteBuffer.allocate(4);
        read(in, length - 4, count);
        int n = count.getInt(0);
        check(n > 0 && n <= PACK_ENTRIES);
        ByteBuffer table = ByteBuffer.allocate(36 * n + 4);
        long limit = length - table.capacity();
        check(limit >= 2L * n && limit <= PACK_BYTES);
        read(in, limit, table);
        check(table.getInt(36 * n) == n
                && path.getFileName().toString().equals(LegacyMds.sha(table.array()) + ".mdp"));
        Set<ByteBuffer> keys = new HashSet<>();
        int total = 0;
        for (int i = 0; i < n; i++) {
            int size = table.getInt(i * 36 + 32);
            check(keys.add(ByteBuffer.wrap(table.array(), i * 36, 32))
                    && size >= 2 && size <= LegacyMds.MAX_BLOCK);
            total += size;
        }
        check(total == limit);
        long pos = 0;
        for (int i = 0; i < n; i++) {
            int size = table.getInt(i * 36 + 32);
            register(packs, path, table.array(), i * 36, pos, size);
            pos += size;
        }
    }
}
