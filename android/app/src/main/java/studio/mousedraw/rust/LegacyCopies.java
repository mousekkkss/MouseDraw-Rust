package studio.mousedraw.rust;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;

/** Owned exclusively by Documents' I/O executor. A completion message is
 * a lookup key only. Never turn an arbitrary message into a filesystem path. */
final class LegacyCopies {
    static final String PREFIX = "mds-recovery-";
    static final String IMPORT = "import-";
    private final Path cache;
    private final Map<String, Claim> issued = new HashMap<>();
    // Ordinary imports may also be used for fonts, linked contents, etc.
    // Forgetting a claim is safe. Only an explicit reader acknowledgement
    // of a completed independent import can consume one of these files.
    private final Map<String, Claim> ordinary = new LinkedHashMap<>();

    private static final class Claim {
        final Path path;
        final BasicFileAttributes original;
        final Object folderKey;

        Claim(Path path, BasicFileAttributes original) throws IOException {
            this.path = path;
            this.original = original;
            this.folderKey = folderKey(path);
        }

        private static Object folderKey(Path path) throws IOException {
            return Files.readAttributes(path.getParent(), BasicFileAttributes.class,
                    LinkOption.NOFOLLOW_LINKS).fileKey();
        }

        boolean unchanged(BasicFileAttributes now) throws IOException {
            return folderKey != null && folderKey.equals(folderKey(path))
                    && original.fileKey() != null && Objects.equals(original.fileKey(), now.fileKey())
                    && original.creationTime().equals(now.creationTime())
                    && original.size() == now.size()
                    && original.lastModifiedTime().equals(now.lastModifiedTime());
        }
    }

    LegacyCopies(Path cache) { this.cache = cache.toAbsolutePath().normalize(); }

    private BasicFileAttributes own(Path path, String prefix) throws IOException {
        Path folder = path.getParent();
        if (folder == null || !cache.equals(folder.getParent()) || !path.normalize().equals(path)
                || !folder.getFileName().toString().startsWith(prefix)
                || !Files.isDirectory(cache, LinkOption.NOFOLLOW_LINKS)
                || !Files.isDirectory(folder, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("不是本次导入的临时副本");
        }
        BasicFileAttributes attributes = Files.readAttributes(path, BasicFileAttributes.class,
                LinkOption.NOFOLLOW_LINKS);
        if (!attributes.isRegularFile()) throw new IOException("临时副本类型无效");
        return attributes;
    }

    void retain(Path path) throws IOException {
        if (!path.getFileName().toString().endsWith(".mds") || issued.containsKey(path.toString())) {
            throw new IOException("重复交付的旧工程副本");
        }
        issued.put(path.toString(), new Claim(path, own(path, PREFIX)));
    }

    void retainImport(Path path) throws IOException {
        if (ordinary.containsKey(path.toString())) throw new IOException("重复交付的导入副本");
        Claim added = new Claim(path, own(path, IMPORT));
        if (ordinary.size() >= 1024) ordinary.remove(ordinary.keySet().iterator().next());
        ordinary.put(path.toString(), added);
    }

    void release(String key) {
        Claim claim = issued.remove(key);
        if (claim != null) {
            erase(claim.path, claim, PREFIX);
            return;
        }
        Claim input = ordinary.remove(key);
        if (input != null) erase(input.path, input, IMPORT);
    }

    void retire() {
        for (Claim claim : new ArrayList<>(issued.values())) erase(claim.path, claim, PREFIX);
        issued.clear();
        // No acknowledgement can arrive now. Do not infer that the
        // contents were embedded from a file name or an Activity lifecycle.
        ordinary.clear();
    }

    // Only for the actual paths returned by our own staging jobs before
    // handoff, never a value received from a renderer or file provider.
    void abandon(Path path) {
        if (path != null) erase(path, issued.remove(path.toString()), PREFIX);
    }

    private void erase(Path path, Claim claim, String prefix) {
        try {
            BasicFileAttributes current = own(path, prefix);
            if (claim != null && !claim.unchanged(current)) return;
            Files.deleteIfExists(path);
            Files.deleteIfExists(path.getParent()); // succeeds only when empty
        } catch (IOException | RuntimeException ignored) {
            // A removed, replaced or nonempty directory is left alone.
        }
    }
}
