package studio.mousedraw.rust;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.res.AssetFileDescriptor;
import android.content.ClipData;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.StatFs;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.util.ArrayDeque;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.BooleanSupplier;
import java.util.function.Supplier;

/** Read user-selected originals once. Only an explicit Create Document can write outside the app. */
final class Documents {
    private static final int IMPORT = 481, EXPORT = 482;
    private static final String BATCH = "mousedraw:batch";
    private static final String LEGACY = "mousedraw:legacy";
    private static final long RESERVED = 64L << 20;
    private static final String PENDING = "pending-document";
    private static final String RECEIPT = "pending-export-receipt";
    private final Activity activity;
    private final ContentResolver resolver;
    private final RenderLoop renderer;
    private final ExecutorService io = Executors.newSingleThreadExecutor(task ->
            new Thread(() -> {
                android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_BACKGROUND);
                task.run();
            }, "MouseDraw files"));
    private final ArrayDeque<String> queue = new ArrayDeque<>();
    private final File privateRoot, cacheRoot;
    private final LegacyCopies copies;
    private String current;
    private byte[] receipt;
    private boolean preparing;
    private LegacyPicker legacyPicker;

    Documents(Activity activity, RenderLoop renderer, Bundle state) {
        this.activity = activity;
        this.renderer = renderer;
        resolver = activity.getContentResolver();
        privateRoot = activity.getFilesDir();
        cacheRoot = activity.getCacheDir();
        copies = new LegacyCopies(cacheRoot.toPath());
        if (state != null) {
            current = state.getString(PENDING);
            receipt = state.getByteArray(RECEIPT);
        }
    }

    void saveState(Bundle state) {
        if (current == null || preparing) return;
        state.putString(PENDING, current);
        if (receipt != null) state.putByteArray(RECEIPT, receipt);
    }
    void close() {
        if (legacyPicker != null) legacyPicker.close();
    }
    void releaseCopy(String key) {
        io.execute(() -> copies.release(key));
    }
    // The render thread calls this after dropping the native session. The
    // queue drains all outstanding handoff/cancellation work before cleanup.
    void rendererRetired() {
        io.execute(copies::retire);
        io.shutdown();
    }
    void open() { queue.add(""); next(); }
    void openBatch() { queue.add(BATCH); next(); }
    void restoreAndroid() {
        if (LEGACY.equals(current) || queue.contains(LEGACY)
                || (legacyPicker != null && legacyPicker.active())) return;
        legacyPicker = new LegacyPicker(activity, renderer, io, cacheRoot, copies, this::chooseOriginal);
        legacyPicker.choose();
    }
    private void chooseOriginal() { queue.add(LEGACY); next(); }
    void export(String path) {
        if (path.isEmpty()) {
            renderer.message(RenderLoop.STATUS, "未找到导出文件");
            return;
        }
        queue.add(path);
        next();
    }

    static String name(String candidate) {
        String safe = candidate == null ? "" : candidate.replaceAll("[\\\\/:*?\"<>|\\p{Cntrl}]", "_").trim();
        if (safe.isEmpty() || safe.equals(".") || safe.equals("..")) return "MouseDraw.mds";
        int length = safe.codePointCount(0, safe.length());
        return length <= 60 ? safe : safe.substring(safe.offsetByCodePoints(0, length - 60));
    }

    private static String mediaType(String title) {
        int dot = title.lastIndexOf('.');
        if (dot < 0) return "application/octet-stream";
        String ext = title.substring(dot + 1).toLowerCase(Locale.ROOT);
        return switch (ext) {
            case "png" -> "image/png";
            case "jpg", "jpeg" -> "image/jpeg";
            case "webp" -> "image/webp";
            case "psd" -> "image/vnd.adobe.photoshop";
            case "tif", "tiff" -> "image/tiff";
            case "zip" -> "application/zip";
            default -> "application/octet-stream";
        };
    }

    private void next() {
        if (current != null || queue.isEmpty() || activity.isFinishing() || activity.isDestroyed()) return;
        current = queue.remove();
        receipt = null;
        if (!current.isEmpty() && !BATCH.equals(current) && !LEGACY.equals(current)) {
            String path = current;
            preparing = true;
            io.execute(() -> {
                try {
                    File local = DocumentStreams.local(path, privateRoot, cacheRoot);
                    byte[] selected = DocumentStreams.capture(local);
                    activity.runOnUiThread(() -> ready(path, selected));
                } catch (IOException | RuntimeException unavailable) {
                    activity.runOnUiThread(() -> ready(path, null));
                }
            });
        } else {
            launch();
        }
    }

    private void ready(String path, byte[] selected) {
        if (!preparing || !path.equals(current) || activity.isFinishing() || activity.isDestroyed()) return;
        preparing = false;
        if (selected == null) {
            current = null;
            renderer.message(RenderLoop.STATUS, "无法确认本机副本，未开始外部导出。请重新选择");
            next();
            return;
        }
        receipt = selected;
        launch();
    }

    private void launch() {
        boolean batch = BATCH.equals(current);
        boolean legacy = LEGACY.equals(current);
        boolean importing = current.isEmpty() || batch || legacy;
        Intent request = new Intent(importing ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT);
        request.addCategory(Intent.CATEGORY_OPENABLE);
        if (importing) {
            request.setType("*/*");
            if (batch) request.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        } else {
            String title = name(new File(current).getName());
            request.setType(mediaType(title));
            request.putExtra(Intent.EXTRA_TITLE, title);
        }
        try {
            activity.startActivityForResult(request, importing ? IMPORT : EXPORT);
        } catch (RuntimeException unavailable) {
            current = null;
            receipt = null;
            if (batch) renderer.message(RenderLoop.BATCH_FILES, "");
            else if (importing && !legacy) renderer.controls(RenderLoop.OPEN_CANCELLED);
            renderer.message(RenderLoop.STATUS, "系统文件选择器不可用");
            next();
        }
    }

    /** A Rust Save As request allocates a private destination. Share follows a completed save. */
    void saveAs(String title) {
        io.execute(() -> {
            try {
                File exports = new File(privateRoot, "exports");
                Files.createDirectories(exports.toPath());
                File area = Files.createTempDirectory(exports.toPath(), "save-").toFile();
                renderer.message(RenderLoop.SAVE, new File(area, name(title)).getAbsolutePath());
            } catch (IOException | RuntimeException failure) {
                renderer.controls(RenderLoop.SAVE_CANCELLED);
                renderer.message(RenderLoop.STATUS, "无法创建本机保存位置，请检查剩余空间");
            }
        });
    }

    boolean result(int request, int status, Intent data) {
        if (request != IMPORT && request != EXPORT) return false;
        if (preparing) return true;
        String source = current;
        byte[] selected = receipt;
        boolean importing = source != null && (source.isEmpty() || BATCH.equals(source) || LEGACY.equals(source));
        if (source != null && importing != (request == IMPORT)) return true;
        current = null;
        receipt = null;
        if (request == IMPORT && BATCH.equals(source)) {
            if (status == Activity.RESULT_OK && data != null) io.execute(() -> readBatch(data));
            else renderer.message(RenderLoop.BATCH_FILES, "");
            next();
            return true;
        }
        Uri uri = data == null ? null : data.getData();
        if (request == IMPORT && LEGACY.equals(source)) {
            if (status == Activity.RESULT_OK && uri != null
                    && ContentResolver.SCHEME_CONTENT.equalsIgnoreCase(uri.getScheme())) {
                legacyPicker = new LegacyPicker(activity, renderer, io, cacheRoot, copies, this::chooseOriginal);
                legacyPicker.fromDocument(stop -> stage(uri, stop));
            } else renderer.message(RenderLoop.STATUS, "已取消导入");
            next();
            return true;
        }
        if (status == Activity.RESULT_OK && source != null && uri != null &&
                ContentResolver.SCHEME_CONTENT.equalsIgnoreCase(uri.getScheme())) {
            if (request == IMPORT && source.isEmpty()) io.execute(() -> importCopy(uri));
            if (request == EXPORT && !source.isEmpty()) io.execute(() -> writeCopy(source, selected, uri));
        } else if (request == IMPORT) {
            renderer.controls(RenderLoop.OPEN_CANCELLED);
        } else if (request == EXPORT) {
            renderer.message(RenderLoop.STATUS, "已取消导出，本机副本仍保留");
        }
        next();
        return true;
    }

    private String displayName(Uri uri, boolean legacy) {
        String display = null;
        try (Cursor cursor = resolver.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) display = cursor.getString(0);
        } catch (RuntimeException unavailable) {
            // Some providers offer only a stream and a MIME type.
        }
        return providerName(display, () -> resolver.getType(uri), legacy);
    }

    // Only the staged copy gets a suffix. Preserve a real extension even when
    // a provider incorrectly advertises the type of the embedded preview.
    static String providerName(String display, Supplier<String> type, boolean legacy) {
        String title = display == null ? "" : display.trim();
        if (title.isEmpty() || title.equals(".") || title.equals("..")) title = "MouseDraw";
        title = name(title);
        int dot = title.lastIndexOf('.');
        String suffix = dot < 0 ? "" : title.substring(dot + 1).toLowerCase(Locale.ROOT);
        if (!suffix.isEmpty() && !suffix.equals("bin") && !suffix.equals("dat")
                && !suffix.equals("tmp") && !suffix.equals("download") && !suffix.equals("raw")) {
            return dot == 0 ? name("MouseDraw" + title) : title;
        }
        String mime;
        try {
            mime = type.get();
        } catch (RuntimeException unavailable) {
            // Metadata can be unavailable while the selected stream is readable.
            mime = null;
        }
        if (mime == null) mime = "";
        int end = mime.indexOf(';');
        if (end >= 0) mime = mime.substring(0, end);
        String extension = switch (mime.trim().toLowerCase(Locale.ROOT)) {
            case "image/x-adobe-dng" -> "dng";
            case "image/x-canon-cr2" -> "cr2";
            case "image/x-canon-cr3" -> "cr3";
            case "image/x-canon-crw" -> "crw";
            case "image/x-nikon-nef" -> "nef";
            case "image/x-nikon-nrw" -> "nrw";
            case "image/x-sony-arw" -> "arw";
            case "image/x-panasonic-rw2" -> "rw2";
            case "image/x-olympus-orf" -> "orf";
            case "image/x-pentax-pef" -> "pef";
            case "image/x-samsung-srw" -> "srw";
            case "image/x-fuji-raf" -> "raf";
            case "image/png" -> "png";
            case "image/jpeg" -> "jpg";
            case "image/webp" -> "webp";
            case "image/vnd.adobe.photoshop", "image/x-photoshop" -> "psd";
            case "image/tiff" -> "tiff";
            case "application/zip" -> "zip";
            // The separate legacy picker verifies every MDS before handoff.
            // General import can identify e.g. CLIP by signature without a suffix.
            default -> legacy && suffix.isEmpty() ? "mds" : "";
        };
        if (extension.isEmpty()) return title;
        String stem = dot < 0 ? title : dot == 0 ? "MouseDraw" : title.substring(0, dot);
        return name(stem + "." + extension);
    }

    private void readBatch(Intent data) {
        LinkedHashSet<Uri> inputs = new LinkedHashSet<>();
        ArrayList<String> paths = new ArrayList<>();
        try {
            ClipData list = data.getClipData();
            if (list != null && list.getItemCount() > 500) {
                renderer.message(RenderLoop.BATCH_FILES, "");
                renderer.message(RenderLoop.STATUS, "请每次选择不超过 500 个文件");
                return;
            }
            if (list == null) inputs.add(data.getData());
            else for (int i = 0; i < list.getItemCount(); i++) inputs.add(list.getItemAt(i).getUri());
            for (Uri uri : inputs) {
                if (uri == null || !ContentResolver.SCHEME_CONTENT.equalsIgnoreCase(uri.getScheme())) continue;
                File copy = stage(uri);
                if (copy != null) paths.add(copy.getAbsolutePath());
            }
        } catch (RuntimeException failure) {
            renderer.message(RenderLoop.STATUS, "部分批处理文件无法读取");
        }
        // Only sanitized private file names cross JNI. The original URIs
        // never become durable file permissions or export destinations.
        renderer.message(RenderLoop.BATCH_FILES, String.join("\n", paths));
        int skipped = inputs.size() - paths.size();
        if (skipped > 0) renderer.message(RenderLoop.STATUS, "未导入 " + skipped + " 项，请检查权限和剩余空间");
    }

    private void importCopy(Uri uri) {
        File local = stage(uri);
        if (local != null) {
            try {
                copies.retainImport(local.toPath().toAbsolutePath());
                renderer.message(RenderLoop.OPEN, local.getAbsolutePath());
                return;
            } catch (IOException | RuntimeException unavailable) {
                // Ownership could not be established. Leave the path alone.
            }
        }
        renderer.controls(RenderLoop.OPEN_CANCELLED);
        renderer.message(RenderLoop.STATUS, "导入失败，请检查文件和剩余空间。原件未修改");
    }

    private File stage(Uri uri) {
        return stage(uri, null);
    }

    private long advertisedSize(Uri uri) {
        try (Cursor cursor = resolver.query(uri, new String[]{OpenableColumns.SIZE}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                int column = cursor.getColumnIndex(OpenableColumns.SIZE);
                if (column >= 0 && !cursor.isNull(column)) return cursor.getLong(column);
            }
        } catch (RuntimeException unavailable) {
            // Query access and stream access are independent.
        }
        return -1;
    }

    private File stage(Uri uri, BooleanSupplier cancelled) {
        boolean legacy = cancelled != null;
        File directory = null, copy = null;
        try {
            if (legacy && cancelled.getAsBoolean()) return null;
            String title = displayName(uri, legacy);
            if (legacy) {
                String lower = title.toLowerCase(Locale.ROOT);
                if (cancelled.getAsBoolean() || (!lower.endsWith(".mds") && !lower.endsWith(".zip"))) {
                    return null;
                }
                title = LegacyLibrary.title(title.substring(0, title.length() - 4))
                        + (lower.endsWith(".zip") ? ".zip" : ".mds");
            }
            directory = Files.createTempDirectory(cacheRoot.toPath(),
                    legacy ? LegacyCopies.PREFIX : LegacyCopies.IMPORT).toFile();
            copy = new File(directory, title);
            long free = new StatFs(directory.getAbsolutePath()).getAvailableBytes();
            long limit = Math.max(0, free - RESERVED);
            if (legacy) limit = Math.min(limit, LegacyMds.DOCUMENT_LIMIT);
            long advertised = advertisedSize(uri);
            if (legacy && cancelled.getAsBoolean()) throw new IOException("已停止导入");
            boolean consistent;
            try (AssetFileDescriptor source = resolver.openAssetFileDescriptor(uri, "r")) {
                if (source == null) throw new IOException("Unable to open input");
                try (InputStream in = source.createInputStream();
                        FileOutputStream out = new FileOutputStream(copy)) {
                    consistent = DocumentStreams.stage(in, out, limit, source.getDeclaredLength(), advertised, cancelled);
                    out.getFD().sync();
                }
            }
            if (!consistent) {
                renderer.message(RenderLoop.STATUS, "文件提供方报告的大小与读取结果不同。正在核对副本，请保留原件");
            }
            return copy;
        } catch (IOException | RuntimeException failed) {
            if (copy != null) copy.delete();
            if (directory != null) directory.delete();
            return null;
        }
    }

    private void writeCopy(String path, byte[] selected, Uri target) {
        try {
            File source = DocumentStreams.local(path, privateRoot, cacheRoot);
            boolean verified = DocumentStreams.publish(source, selected,
                    mode -> resolver.openOutputStream(target, mode), () -> resolver.openInputStream(target));
            renderer.message(RenderLoop.STATUS, verified
                    ? "外部副本已导出并回读核对"
                    : "文件提供方未允许回读，无法确认外部副本是否完整。请检查所选位置并保留本机副本");
        } catch (IOException | RuntimeException failed) {
            renderer.message(RenderLoop.STATUS, "外部导出未确认，源文件可能已变动或目标写入不完整。请检查所选位置并保留本机副本");
        }
    }

    static long transfer(InputStream source, OutputStream dest, long limit) throws IOException {
        return transfer(source, dest, limit, null);
    }

    static long transfer(InputStream source, OutputStream dest, long limit, BooleanSupplier cancelled)
            throws IOException {
        return DocumentStreams.copy(source, dest, limit, cancelled);
    }
}
