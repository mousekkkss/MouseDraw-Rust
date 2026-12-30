package studio.mousedraw.rust;

import android.app.Activity;
import android.app.AlertDialog;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.text.DateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/** Dialogs run on the activity thread. Enumeration, verification, copying
 * and cleanup run on Documents' serial background executor. */
final class LegacyPicker {
    interface Source { File read(BooleanSupplier cancelled); }
    private interface Job<T> { T read() throws IOException; }

    private final Activity activity;
    private final RenderLoop renderer;
    private final ExecutorService executor;
    private final Path cache;
    private AlertDialog dialog;
    private volatile boolean ended;
    private LegacyLibrary library;
    private Path staged, result;

    LegacyPicker(Activity activity, RenderLoop renderer, ExecutorService executor, File cache) {
        this.activity = activity;
        this.renderer = renderer;
        this.executor = executor;
        this.cache = cache.toPath().toAbsolutePath().normalize();
    }

    boolean active() { return !ended; }

    void close() {
        if (ended) return;
        ended = true;
        if (dialog != null) dialog.dismiss();
        dialog = null;
        // A running job will have stopped or finished before this runs.
        executor.execute(() -> {
            discard(staged);
            discard(result);
        });
    }

    private void discard(Path path) {
        if (path == null) return;
        Path dir = path.getParent();
        if (dir == null || !cache.equals(dir.getParent())) return;
        String name = dir.getFileName().toString();
        if (!name.startsWith("import-") && !name.startsWith("mds-recovery-")) return;
        try {
            Files.deleteIfExists(path);
            Files.deleteIfExists(dir);
        } catch (IOException | RuntimeException ignored) {
            // A temporary cache file might already have been reclaimed.
        }
    }

    private void cancel() {
        if (ended) return;
        close();
        renderer.message(RenderLoop.STATUS, "已取消导入，原件未改动");
    }

    private void ready(Path verified) {
        // Ownership of this new private MDS passes to the Rust importer.
        if (verified.equals(staged)) staged = null;
        if (verified.equals(result)) result = null;
        close();
        renderer.message(RenderLoop.ANDROID_COPY, verified.toString());
    }

    private void show(AlertDialog.Builder builder) {
        if (ended || activity.isDestroyed() || activity.isFinishing()) {
            close();
            return;
        }
        if (dialog != null) dialog.dismiss();
        dialog = builder.setNegativeButton("取消", (d, i) -> cancel())
                .setOnCancelListener(d -> cancel()).show();
    }

    private <T> void load(String label, Job<T> job, Consumer<T> success, Runnable retryChoice) {
        show(new AlertDialog.Builder(activity).setTitle("导入旧工程副本").setMessage(label));
        if (ended) return;
        executor.execute(() -> {
            if (ended) return;
            try {
                T value = job.read();
                activity.runOnUiThread(() -> {
                    if (ended || activity.isFinishing() || activity.isDestroyed()) return;
                    success.accept(value);
                });
            } catch (IOException | RuntimeException | OutOfMemoryError failure) {
                activity.runOnUiThread(() -> {
                    if (!ended) problem("读取或校验未通过。请检查文件是否完整、可用内存和存储空间。"
                            + "未替换原件，也未自动改用更早的版本。", retryChoice);
                });
            }
        });
    }

    private void problem(String text, Runnable choice) {
        AlertDialog.Builder builder = new AlertDialog.Builder(activity)
                .setTitle("未导入工程").setMessage(text);
        if (choice != null) builder.setPositiveButton("返回列表", (d, i) -> choice.run());
        show(builder);
    }

    void choose(Runnable openDocument) {
        boolean local = LegacyLibrary.eligible(activity.getPackageName());
        String message = "请先在旧版原生画室与完整工作台分别导出 MDS，或多选工程后导出原件 ZIP。"
                + "每次只导入一份选中的工程。请保留原应用与备份，核对图层和最近笔迹。";
        AlertDialog.Builder builder = new AlertDialog.Builder(activity)
                .setTitle("从旧版导入工程")
                .setMessage(message + (local
                        ? "\n\n本机旧工程仅列出本应用原生工程和已完成的工作台恢复副本。恢复副本可能较早。"
                        : "\n\n独立预览版只能读取你从系统文件选择器授权的副本。"))
                .setPositiveButton("选择 MDS 或 ZIP", (dialog, which) -> {
                    close();
                    openDocument.run();
                });
        if (local) builder.setNeutralButton("本机旧工程", (dialog, which) -> explore());
        show(builder);
    }

    private static String size(long bytes) {
        return bytes < 1 << 20 ? (bytes + 1023) / 1024 + " KiB"
                : String.format(Locale.ROOT, "%.1f MiB", bytes / 1048576.0);
    }

    private String count(int valid, int rejected) {
        return " · " + valid + " 项" + (rejected == 0 ? "" : " · " + rejected + " 项目录损坏");
    }

    private void explore() {
        if (!LegacyLibrary.eligible(activity.getPackageName())) {
            cancel();
            return;
        }
        // No private-library enumeration on startup or on preview builds.
        library = new LegacyLibrary(activity.getFilesDir().toPath(), () -> ended);
        load("正在只读检查旧工程目录…", library::discover, catalog -> {
            if (catalog.items.isEmpty()) {
                problem(catalog.rejected == 0 ? "未发现原生工程或已完成的恢复副本。"
                        + "请从旧版工作台分别导出需要的工程。" : "旧目录信息损坏，请选择另存的副本。", null);
                return;
            }
            String[] captions = new String[catalog.items.size()];
            for (int i = 0; i < captions.length; i++) captions[i] = catalog.items.get(i).caption();
            show(new AlertDialog.Builder(activity)
                    .setTitle("选择旧工程" + count(captions.length, catalog.rejected))
                    .setItems(captions, (d, i) -> revisions(catalog.items.get(i))));
        }, null);
    }

    private void revisions(LegacyLibrary.Project project) {
        load("正在读取可选版本，尚未复制图块…", () -> library.editions(project), catalog -> {
            if (catalog.items.isEmpty()) {
                problem("该工程没有通过目录校验的版本。可选择其他已导出的备份。", this::explore);
                return;
            }
            DateFormat format = DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT);
            String[] labels = new String[catalog.items.size()];
            for (int i = 0; i < labels.length; i++) {
                LegacyLibrary.Edition e = catalog.items.get(i);
                labels[i] = e.source + (e.revision > 0 ? " · 修订 " + e.revision : "")
                        + (e.date > 0 ? " · " + format.format(new Date(e.date)) : "")
                        + "\n" + e.width + " × " + e.height + " · " + size(e.bytes);
            }
            show(new AlertDialog.Builder(activity)
                    .setTitle(project.label + count(labels.length, catalog.rejected))
                    .setItems(labels, (d, i) -> {
                        LegacyLibrary.Edition selected = catalog.items.get(i);
                        load("正在逐块核对所选版本…",
                                () -> result = LegacyBlocks.restore(library, selected, cache),
                                this::ready, () -> revisions(project));
                    })
                    .setNeutralButton("返回工程", (d, i) -> explore()));
        }, this::explore);
    }

    void fromDocument(Source source) {
        load("正在读取你选择的工程副本…", () -> {
            File file = source.read(() -> ended);
            if (file == null) throw new IOException("原件未读取");
            staged = file.toPath().toAbsolutePath().normalize();
            if (file.getName().endsWith(".zip")) return LegacyBundle.list(staged, () -> ended);
            LegacyBundle.verify(staged, () -> ended);
            return new ArrayList<LegacyBundle.Item>();
        }, items -> {
            if (items.isEmpty()) ready(staged);
            else chooseEntry(items);
        }, null);
    }

    private void chooseEntry(ArrayList<LegacyBundle.Item> items) {
        String[] labels = new String[items.size()];
        for (int i = 0; i < labels.length; i++) {
            LegacyBundle.Item item = items.get(i);
            labels[i] = item.name + "\n" + size(item.size);
        }
        show(new AlertDialog.Builder(activity)
                .setTitle("选择一份 MDS · " + items.size() + " 项")
                .setItems(labels, (d, i) -> load("正在校验所选原件…",
                        () -> result = LegacyBundle.extract(staged, items.get(i), cache, () -> ended),
                        this::ready, () -> chooseEntry(items))));
    }
}
