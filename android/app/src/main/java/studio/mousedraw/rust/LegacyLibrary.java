package studio.mousedraw.rust;

import com.google.gson.stream.JsonReader;
import com.google.gson.stream.JsonToken;

import java.io.DataInputStream;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.nio.channels.Channels;
import java.nio.channels.FileChannel;
import java.nio.file.DirectoryIteratorException;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.function.BooleanSupplier;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import static studio.mousedraw.rust.LegacyMds.Kind;
import static studio.mousedraw.rust.LegacyMds.check;

/** Explicit same-package migration. This reader never uses AtomicFile, which
 * can rename the .bak or unlink a .new just by opening the old document. */
final class LegacyLibrary {
    private static final String UUID = "[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}";
    private static final Pattern BOOK = Pattern.compile(UUID);
    private static final Pattern VERSION = Pattern.compile(
            "([0-9]{13})(?:-(pc|pad)-([0-9a-f]{64}))?\\.mdh(\\.bak)?");
    private static final Pattern ISOLATED = Pattern.compile("damaged-" + UUID + "\\.mdh(\\.bak)?");
    final Path root;
    final BooleanSupplier cancelled;

    static boolean eligible(String packageId) { return "studio.mousedraw".equals(packageId); }

    LegacyLibrary(Path privateFiles, BooleanSupplier cancelled) {
        root = privateFiles.toAbsolutePath().normalize();
        this.cancelled = cancelled;
    }

    void poll() throws InterruptedIOException {
        if (cancelled.getAsBoolean() || Thread.currentThread().isInterrupted()) {
            throw new InterruptedIOException("已取消读取");
        }
    }

    /** All path components below the trusted application directory are fixed
     * names, validated identifiers, or content hashes. Never resolve a label. */
    boolean directory(Path path) {
        if (!path.startsWith(root) || !path.normalize().equals(path)) return false;
        Path dir = root;
        if (!Files.isDirectory(dir, LinkOption.NOFOLLOW_LINKS)) return false;
        for (Path component : root.relativize(path)) {
            dir = dir.resolve(component);
            if (!Files.isDirectory(dir, LinkOption.NOFOLLOW_LINKS)) return false;
        }
        return true;
    }

    boolean file(Path path) {
        return directory(path.getParent()) && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS);
    }

    FileChannel open(Path path) throws IOException {
        poll();
        check(file(path));
        return FileChannel.open(path, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS);
    }

    interface Visitor { void visit(Path child) throws IOException; }

    void scan(Path dir, int cap, Visitor visitor) throws IOException {
        if (!directory(dir)) return;
        try (DirectoryStream<Path> entries = Files.newDirectoryStream(dir)) {
            int count = 0;
            for (Path path : entries) {
                poll();
                if (++count > cap) throw new IOException("旧工程目录过大");
                visitor.visit(path);
            }
        } catch (DirectoryIteratorException issue) {
            throw issue.getCause();
        }
    }

    static final class Catalog<T> {
        final ArrayList<T> items = new ArrayList<>();
        int rejected;
    }

    static final class Project {
        final Path dir;
        final boolean rescue;
        String label = "待恢复工程", folder = "";
        boolean pinned, bin, missingDetails;

        Project(Path dir, boolean rescue) {
            this.dir = dir;
            this.rescue = rescue;
        }

        String id() { return dir.getFileName().toString(); }

        String caption() {
            String prefix = rescue ? "工作台恢复副本" : "原生";
            if (bin) prefix += " · 回收站";
            if (pinned) prefix += " · 置顶";
            if (missingDetails) prefix += " · 名称待核对";
            return prefix + "\n" + (folder.isEmpty() ? "" : folder + " / ") + label;
        }
    }

    static String title(String raw) {
        String plain = raw.replaceAll("[\\p{Cntrl}\\p{Cf}\\\\/:*?\"<>|]", "_").trim();
        if (plain.isEmpty() || plain.equals(".") || plain.equals("..")) return "待恢复工程";
        return plain.codePointCount(0, plain.length()) <= 48
                ? plain : plain.substring(0, plain.offsetByCodePoints(0, 48));
    }

    private void details(Project p, Path path) throws IOException {
        try (FileChannel file = open(path)) {
            if (p.rescue) {
                LegacyMds.Rescue info = new LegacyMds.Rescue(
                        new DataInputStream(Channels.newInputStream(file)), p.id());
                check(file.size() - file.position() == info.length);
                p.label = title(info.label);
                return;
            }
            long length = file.size();
            check(length >= 2 && length <= 65536);
            byte[] bytes = new byte[(int) length];
            new DataInputStream(Channels.newInputStream(file)).readFully(bytes);
            try (JsonReader in = LegacyMds.json(bytes, 0, bytes.length)) {
                String name = null, folder = "";
                boolean pinned = false, bin = false;
                in.beginObject();
                while (in.hasNext()) {
                    switch (in.nextName()) {
                        case "name" -> name = in.nextString();
                        case "folder" -> {
                            if (in.peek() == JsonToken.NULL) in.nextNull();
                            else folder = in.nextString();
                        }
                        case "pinned" -> pinned = in.nextBoolean();
                        case "bin" -> bin = in.nextBoolean();
                        default -> in.skipValue();
                    }
                }
                in.endObject();
                check(in.peek() == JsonToken.END_DOCUMENT && name != null);
                p.label = title(name);
                p.folder = folder.isEmpty() ? "" : title(folder);
                p.pinned = pinned;
                p.bin = bin;
            }
        } catch (IllegalStateException | NumberFormatException bad) {
            throw new IOException("目录信息损坏");
        }
    }

    Catalog<Project> discover() throws IOException {
        poll();
        Catalog<Project> out = new Catalog<>();
        for (boolean rescue : new boolean[]{false, true}) {
            Path library = root.resolve(rescue ? "completed-mds-v1" : "native-library-v1");
            Pattern allowed = rescue ? LegacyMds.HASH : BOOK;
            scan(library, 16384, child -> {
                if (!allowed.matcher(child.getFileName().toString()).matches() || !directory(child)) return;
                String info = rescue ? "current" : "details.json";
                Path main = child.resolve(info), old = child.resolve(info + ".bak");
                if (!file(main) && !file(old) && (rescue || !hasRevision(child))) return;
                if (out.items.size() >= 4096) throw new IOException("旧工程数目过多");
                Project p = new Project(child, rescue);
                try {
                    details(p, main);
                } catch (IOException invalid) {
                    poll();
                    try {
                        details(p, old);
                    } catch (IOException missing) {
                        poll();
                        if (rescue || !hasRevision(child)) {
                            out.rejected++;
                            return;
                        }
                        p.missingDetails = true;
                        p.label += " " + p.id().substring(0, 8);
                    }
                }
                out.items.add(p);
            });
        }
        out.items.sort(Comparator.comparing((Project p) -> p.bin)
                .thenComparing(p -> !p.pinned).thenComparing(p -> p.folder)
                .thenComparing(p -> p.label).thenComparing(Project::id));
        return out;
    }

    private boolean hasRevision(Path dir) {
        for (String name : new String[]{"pending.mdh", "canvas.mds", "previous.mdh"}) {
            if (file(dir.resolve(name)) || file(dir.resolve(name + ".bak"))) return true;
        }
        return directory(dir.resolve("versions"));
    }

    static final class Edition {
        final Project project;
        final Path file;
        final Kind kind;
        final String source, signature, revisionHash;
        final int width, height, rank;
        final long bytes, revision, date;

        Edition(Project project, Path file, Kind kind, String source, int rank, long date, LegacyMds m) {
            this.project = project;
            this.file = file;
            this.kind = kind;
            this.source = source;
            this.rank = rank;
            this.signature = m.signature;
            this.revisionHash = m.rescue == null ? "" : m.rescue.revision;
            this.date = m.rescue == null ? date : m.rescue.time;
            width = m.width;
            height = m.height;
            bytes = m.bytes;
            revision = m.revision;
        }

        LegacyMds reopen(LegacyLibrary library) throws IOException {
            try (FileChannel input = library.open(file)) {
                LegacyMds m = LegacyMds.read(input, kind, project.id());
                check(signature.equals(m.signature) && (m.rescue == null || revisionHash.equals(m.rescue.revision)));
                return m;
            }
        }
    }

    private void inspect(Catalog<Edition> out, Project p, Path path, Kind kind,
                         String source, int rank, long date, long[] budget) throws IOException {
        if (!file(path)) return;
        poll();
        if (out.items.size() + out.rejected >= 512 || budget[0] <= 0) {
            throw new IOException("工程历史过大，无法安全列举");
        }
        try (FileChannel input = open(path)) {
            // A corrupt record must not bypass the per-project I/O budget.
            budget[0] -= Math.min(input.size(), LegacyMds.MAX_HEADER + 131072L);
            LegacyMds m = LegacyMds.read(input, kind, p.id());
            boolean backup = path.getFileName().toString().endsWith(".bak");
            out.items.add(new Edition(p, path, kind, source + (backup ? " · 备份" : ""),
                    rank + (backup ? 1 : 0), date, m));
        } catch (IOException invalid) {
            poll();
            out.rejected++;
        }
    }

    Catalog<Edition> editions(Project p) throws IOException {
        poll();
        Catalog<Edition> out = new Catalog<>();
        long[] budget = {256L << 20};
        for (String suffix : new String[]{"", ".bak"}) {
            if (p.rescue) {
                inspect(out, p, p.dir.resolve("current" + suffix), Kind.RESCUE, "工作台恢复副本", 0, 0, budget);
            } else {
                inspect(out, p, p.dir.resolve("pending.mdh" + suffix), Kind.JOURNAL, "当前暂存", 0, 0, budget);
                inspect(out, p, p.dir.resolve("canvas.mds" + suffix), Kind.DOCUMENT, "独立保存", 2, 0, budget);
                inspect(out, p, p.dir.resolve("previous.mdh" + suffix), Kind.JOURNAL, "上次暂存", 4, 0, budget);
            }
        }
        if (!p.rescue) {
            scan(p.dir.resolve("versions"), 2048, path -> {
                Matcher match = VERSION.matcher(path.getFileName().toString());
                if (!match.matches()) return;
                String side = match.group(2);
                String label = side == null ? "历史版本" : "保护版本 · "
                        + (side.equals("pc") ? "电脑" : "平板") + " · " + match.group(3).substring(0, 8);
                inspect(out, p, path, Kind.JOURNAL, label, 6, Long.parseLong(match.group(1)), budget);
            });
            scan(p.dir, 2048, path -> {
                if (ISOLATED.matcher(path.getFileName().toString()).matches()) {
                    inspect(out, p, path, Kind.JOURNAL, "已隔离的旧目录", 8, 0, budget);
                }
            });
        }
        // Current revisions first. A historical PC copy has its own counter
        // and must never silently take precedence over the current local work.
        out.items.sort(Comparator.comparingInt((Edition e) -> e.rank / 6)
                .thenComparing(Comparator.comparingLong((Edition e) -> e.revision).reversed())
                .thenComparingInt(e -> e.rank)
                .thenComparing(Comparator.comparingLong((Edition e) -> e.date).reversed())
                .thenComparing(e -> e.file));
        return out;
    }
}
