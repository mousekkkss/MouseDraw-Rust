package studio.mousedraw.rust;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.BasicFileAttributes;
import java.nio.file.attribute.FileTime;

/** Built only into the disposable emulator test APK. Creates every file it checks. */
public final class ImportSmoke {
    private final Path cache;
    private final LegacyCopies copies;
    private final Path first, replaced, pending;

    public ImportSmoke(Path cacheRoot) throws IOException {
        cache = Files.createTempDirectory(cacheRoot, "synthetic-stage-");
        copies = new LegacyCopies(cache);
        first = create();
        replaced = create();
        // Match even on providers whose timestamp setter truncates subsecond precision.
        Files.setLastModifiedTime(replaced, FileTime.fromMillis(1_700_000_000_000L));
        pending = create();
    }

    private Path create() throws IOException {
        Path dir = Files.createTempDirectory(cache, LegacyCopies.IMPORT);
        return Files.write(dir.resolve("synthetic.clip"), new byte[]{3, 4, 5});
    }

    private static BasicFileAttributes attributes(Path path) throws IOException {
        return Files.readAttributes(path, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
    }

    public void verifyIdentity() throws IOException {
        for (Path path : new Path[]{first, first.getParent()}) {
            Object key = attributes(path).fileKey();
            if (key == null || !key.equals(attributes(path).fileKey())) throw new AssertionError();
        }
        copies.retainImport(first);
        copies.retainImport(replaced);
        copies.retainImport(pending);
    }

    public void verifyRelease() throws IOException {
        copies.release(first.toString());
        copies.release(first.toString());
        if (!Files.notExists(first.getParent(), LinkOption.NOFOLLOW_LINKS)
                || !attributes(replaced).isRegularFile() || !attributes(pending).isRegularFile()) {
            throw new AssertionError();
        }
    }

    public void verifyPreservation() throws IOException {
        // Create before replacing to avoid immediate inode reuse. The new file
        // has the original name, byte length and modification time.
        BasicFileAttributes original = attributes(replaced);
        Path fresh = Files.write(replaced.resolveSibling("new"), new byte[]{7, 8, 9});
        Files.setLastModifiedTime(fresh, original.lastModifiedTime());
        Files.move(fresh, replaced, StandardCopyOption.REPLACE_EXISTING);
        BasicFileAttributes after = attributes(replaced);
        if (original.fileKey().equals(after.fileKey()) || original.size() != after.size()
                || !original.lastModifiedTime().equals(after.lastModifiedTime())) throw new AssertionError();
        copies.release(replaced.toString());
        copies.retire();
        if (!after.fileKey().equals(attributes(replaced).fileKey())
                || !attributes(pending).isRegularFile()) throw new AssertionError();
        // Teardown touches only the two fixtures created above. Empty directory
        // removal fails closed if anything else appeared during the test.
        for (Path fixture : new Path[]{replaced, pending}) {
            Files.delete(fixture);
            Files.delete(fixture.getParent());
        }
        Files.delete(cache);
    }
}
