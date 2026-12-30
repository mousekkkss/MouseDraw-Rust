package studio.mousedraw.rust;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;

/** Owned exclusively by Documents' I/O executor. A completion message is
 * a lookup key only. Never turn an arbitrary message into a filesystem path. */
final class LegacyCopies {
    static final String PREFIX = "mds-recovery-";
    private final Path cache;
    private final Map<String, Claim> issued = new HashMap<>();

    private static final class Claim {
        final Path path;
        final BasicFileAttributes original;

        Claim(Path path, BasicFileAttributes original) {
            this.path = path;
            this.original = original;
        }

        boolean unchanged(BasicFileAttributes now) {
            return Objects.equals(original.fileKey(), now.fileKey())
                    && original.size() == now.size()
                    && original.lastModifiedTime().equals(now.lastModifiedTime());
        }
    }

    LegacyCopies(Path cache) { this.cache = cache.toAbsolutePath().normalize(); }

    private BasicFileAttributes own(Path path) throws IOException {
        Path folder = path.getParent();
        if (folder == null || !cache.equals(folder.getParent()) || !path.normalize().equals(path)
                || !folder.getFileName().toString().startsWith(PREFIX)
                || !Files.isDirectory(cache, LinkOption.NOFOLLOW_LINKS)
                || !Files.isDirectory(folder, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("不是旧工程临时副本");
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
        issued.put(path.toString(), new Claim(path, own(path)));
    }

    void release(String key) {
        Claim claim = issued.remove(key);
        if (claim != null) erase(claim.path, claim);
    }

    void retire() {
        for (Claim claim : new ArrayList<>(issued.values())) erase(claim.path, claim);
        issued.clear();
    }

    // Only for the actual paths returned by our own staging jobs before
    // handoff, never a value received from a renderer or file provider.
    void abandon(Path path) {
        if (path != null) erase(path, issued.remove(path.toString()));
    }

    private void erase(Path path, Claim claim) {
        try {
            BasicFileAttributes current = own(path);
            if (claim != null && !claim.unchanged(current)) return;
            Files.deleteIfExists(path);
            Files.deleteIfExists(path.getParent()); // succeeds only when empty
        } catch (IOException | RuntimeException ignored) {
            // A removed, replaced or nonempty directory is left alone.
        }
    }
}
