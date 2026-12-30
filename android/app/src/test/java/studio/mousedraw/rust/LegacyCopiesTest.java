package studio.mousedraw.rust;

import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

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

    private Path input(String name) throws IOException {
        Path dir = Files.createTempDirectory(cache, LegacyCopies.IMPORT);
        return Files.write(dir.resolve(name), new byte[]{3, 4, 5});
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

    @Test public void legacyRecoveryCannotClaimOrdinaryImportsOrOldProjects() throws Exception {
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

    @Test public void onlyCompletedIndependentImportsAreReleased() throws Exception {
        Path first = input("画稿.clip"), linked = input("画稿.clip"), batch = input("画稿.clip");
        Path running = input("相机.dng"), older = create("older.mds");
        copies.retainImport(first);
        copies.retainImport(linked);
        copies.retainImport(running);
        assertThrows(IOException.class, () -> copies.retainImport(older));
        assertThrows(IOException.class, () -> copies.retainImport(first));
        copies.release(first.getFileName().toString());
        copies.release(first.getParent().resolve(".").resolve(first.getFileName()).toString());
        copies.release(batch.toString());
        copies.abandon(first);
        assertTrue(Files.isRegularFile(first));
        copies.release(first.toString());
        assertFalse(Files.exists(first.getParent()));
        copies.release(first.toString());
        copies.retire();
        for (Path kept : new Path[]{linked, batch, running, older}) {
            copies.release(kept.toString());
            assertTrue(Files.isRegularFile(kept));
        }
    }

    @Test public void sameNameSameLengthAndTimeStillRequireTheIssuedFileAndFolder() throws Exception {
        Path file = input("scan.dng");
        copies.retainImport(file);
        Path replacement = Files.write(file.resolveSibling("new"), new byte[]{7, 8, 9});
        Files.setLastModifiedTime(replacement, Files.getLastModifiedTime(file));
        Files.move(replacement, file, StandardCopyOption.REPLACE_EXISTING);
        copies.release(file.toString());
        assertArrayEquals(new byte[]{7, 8, 9}, Files.readAllBytes(file));

        Path moved = input("original.mds");
        copies.retainImport(moved);
        Path folder = moved.getParent();
        Path renamed = Files.move(folder, cache.resolve("preserved"));
        Files.createDirectory(folder);
        Files.move(renamed.resolve(moved.getFileName()), moved);
        copies.release(moved.toString());
        assertTrue(Files.isRegularFile(moved));

        Path link = input("reference.png");
        copies.retainImport(link);
        Path parent = link.getParent();
        Path target = Files.move(parent, cache.resolve("retained"));
        Files.createSymbolicLink(parent, target);
        assertThrows(IOException.class, () -> new LegacyCopies(cache).retainImport(link));
        copies.release(link.toString());
        assertTrue(Files.isSymbolicLink(parent));
        assertTrue(Files.isRegularFile(target.resolve("reference.png")));
        Files.delete(parent);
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
