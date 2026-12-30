package studio.mousedraw.rust;

import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

import static org.junit.Assert.*;

public class LegacyCopiesTest {
    @Rule public TemporaryFolder temp = new TemporaryFolder();
    private Path cache;
    private LegacyCopies copies;

    @Before public void create() throws Exception {
        cache = temp.newFolder("local-cache").toPath();
        copies = new LegacyCopies(cache);
    }

    private Path create(String name) throws IOException {
        Path dir = Files.createTempDirectory(cache, LegacyCopies.PREFIX);
        return Files.write(dir.resolve(name), new byte[]{0, 1, 2});
    }

    @Test public void onlyExactAcknowledgementReleasesOneIssuedCopy() throws Exception {
        Path first = create("一.mds"), second = create("二.mds"), unrelated = create("三.mds");
        copies.retain(first);
        copies.retain(second);
        copies.release(first.getFileName().toString());
        copies.release(first.getParent().resolve(".").resolve("一.mds").toString());
        copies.release(unrelated.toString());
        assertTrue(Files.isRegularFile(first));
        copies.release(first.toString());
        assertFalse(Files.exists(first.getParent()));
        copies.release(first.toString());
        assertTrue(Files.isRegularFile(second));
        copies.retire();
        assertFalse(Files.exists(second.getParent()));
        assertTrue(Files.isRegularFile(unrelated));
    }

    @Test public void ordinaryImportsAndOldProjectsCannotBeClaimedOrRemoved() throws Exception {
        Path elsewhere = temp.newFile("old.mds").toPath();
        Path ordinary = Files.createTempDirectory(cache, "import-").resolve("a.mds");
        Files.write(ordinary, new byte[]{4});
        for (Path p : new Path[]{elsewhere, ordinary}) {
            assertThrows(IOException.class, () -> copies.retain(p));
            copies.release(p.toString());
            copies.abandon(p);
            assertTrue(Files.exists(p));
        }
        Path zip = create("selected.zip");
        assertThrows(IOException.class, () -> copies.retain(zip));
        copies.abandon(zip);
        assertFalse(Files.exists(zip.getParent()));
    }

    @Test public void cancellationAfterVerificationRetiresOnlyTheActualFile() throws Exception {
        Path issued = create("copy.mds");
        Path sibling = Files.write(issued.resolveSibling("other"), new byte[]{2});
        copies.retain(issued);
        copies.abandon(issued);
        assertFalse(Files.exists(issued));
        copies.retire();
        assertTrue(Files.isRegularFile(sibling));
    }

    @Test public void replacementAndLinkRacesDoNotRedirectCleanup() throws Exception {
        Path changed = create("replace.mds");
        copies.retain(changed);
        Files.write(changed, new byte[]{9});
        copies.release(changed.toString());
        assertArrayEquals(new byte[]{9}, Files.readAllBytes(changed));
        Path old = temp.newFile("original.mds").toPath();
        Path link = create("redirect.mds");
        copies.retain(link);
        Files.delete(link);
        Files.createSymbolicLink(link, old);
        copies.retire();
        assertTrue(Files.isSymbolicLink(link));
        assertTrue(Files.isRegularFile(old));
    }
}
