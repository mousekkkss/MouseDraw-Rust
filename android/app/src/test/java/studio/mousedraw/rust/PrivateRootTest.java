package studio.mousedraw.rust;

import org.junit.Assume;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

public final class PrivateRootTest {
    @Rule public TemporaryFolder temp = new TemporaryFolder();
    private static final String APP = "example.preview";

    private Path link(String name, Path to) throws IOException {
        try {
            return Files.createSymbolicLink(temp.getRoot().toPath().resolve(name), to);
        } catch (IOException | UnsupportedOperationException unavailable) {
            // A Windows JVM can lack the privilege to create test links.
            if (java.io.File.separatorChar == '\\') Assume.assumeNoException(unavailable);
            throw unavailable;
        }
    }

    @Test public void systemAliasResolvesTheExistingProjectWithoutFollowingALinkInFiles() throws Exception {
        Path data = temp.newFolder("data").toPath();
        Path alias = link("primary", data);
        Path app = Files.createDirectory(data.resolve(APP));
        Path files = Files.createDirectory(app.resolve("files"));
        Path project = Files.createDirectory(files.resolve("Projects")).resolve("test.mds");
        Files.write(project, new byte[] {1, 2, 3});
        Path supplied = alias.resolve(APP).resolve("files");
        Path resolved = PrivateRoot.files(supplied, APP, alias, data);
        assertEquals(files, resolved);
        assertTrue(Files.isSameFile(supplied.resolve("Projects/test.mds"),
                resolved.resolve("Projects/test.mds")));
        Path elsewhere = temp.newFolder("unrelated").toPath();
        Files.createSymbolicLink(files.resolve("redirect"), elsewhere);
        assertEquals(files.resolve("redirect"),
                PrivateRoot.files(supplied, APP, alias, data).resolve("redirect"));
        assertTrue(Files.isSymbolicLink(resolved.resolve("redirect")));
        assertEquals(supplied.resolve("redirect"),
                PrivateRoot.files(supplied.resolve("redirect"), APP, alias, data));
    }

    @Test public void aLinkedFilesDirectoryRemainsVisibleToTheGalleryValidator() throws Exception {
        Path data = temp.newFolder("data").toPath();
        Path alias = link("primary", data);
        Path app = Files.createDirectory(data.resolve(APP));
        Path files = Files.createSymbolicLink(app.resolve("files"), temp.newFolder("other").toPath());
        Path resolved = PrivateRoot.files(alias.resolve(APP).resolve("files"), APP, alias, data);
        assertEquals(files, resolved);
        assertTrue(Files.isSymbolicLink(resolved));
    }

    @Test public void otherUsersPackagesOrUnprovenAliasesKeepTheirOriginalRoot() throws Exception {
        Path data = temp.newFolder("data").toPath();
        Path other = temp.newFolder("secondary").toPath();
        Path alias = link("primary", data);
        Path supplied = alias.resolve(APP).resolve("files");
        assertEquals(supplied, PrivateRoot.files(supplied, "example.other", alias, data));
        assertEquals(supplied, PrivateRoot.files(supplied, APP, alias, other));
        Path secondary = other.resolve(APP).resolve("files");
        assertEquals(secondary, PrivateRoot.files(secondary, APP, alias, data));
        assertEquals(secondary, PrivateRoot.files(secondary, APP, other, data));
        assertEquals(supplied, PrivateRoot.files(supplied, APP, alias, link("chain", data)));
    }
}
