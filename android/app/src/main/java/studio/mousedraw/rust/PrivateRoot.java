package studio.mousedraw.rust;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;

/** Resolve only Android's system-owned alias above this application's data. */
final class PrivateRoot {
    private PrivateRoot() {}

    static String files(String directory, String packageName) {
        // Zygote can map the primary user's credential-encrypted directory
        // through this symlink inside an isolated application's namespace.
        return files(new File(directory).toPath(), packageName, new File("/data/user/0").toPath(),
                new File("/data/data").toPath()).toString();
    }

    static Path files(Path directory, String packageName, Path alias, Path target) {
        Path owner = directory.getParent();
        if (owner == null || !alias.equals(owner.getParent())
                || !packageName.equals(owner.getFileName().toString())
                || !directory.equals(owner.resolve("files"))) return directory;
        try {
            if (Files.isSymbolicLink(alias) && Files.isDirectory(target, LinkOption.NOFOLLOW_LINKS)
                    && Files.isSameFile(alias, target)) {
                // Do not canonicalize anything below the OS alias. The gallery
                // must still detect a link in the package, files or Projects.
                return target.resolve(alias.relativize(directory));
            }
        } catch (IOException | SecurityException unavailable) {
            // Keep the original path and all ordinary root validation.
        }
        return directory;
    }
}
