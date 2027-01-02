package studio.mousedraw.rust.smoke;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.SystemClock;
import android.util.Base64;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.PixelCopy;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.inspector.WindowInspector;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.Predicate;

import studio.mousedraw.rust.ImportSmoke;

/**
 * Platform instrumentation, built into the separate emulator test APK only.
 * Coordinates are relative to the application SurfaceView, excluding system
 * insets. No screen image or injected input is written to storage.
 */
public final class PreviewSmoke extends Instrumentation {
    private String previewPackage;
    private static final String ACTIVITY = "studio.mousedraw.rust.StudioActivity";
    private volatile Activity activity;
    private volatile Activity destroyed;
    private String phase;
    private String cover;
    private File project;
    private String stage = "startup";
    private volatile int pauses, resumes, instances;
    private volatile int surfaceStatus, width, height;

    @Override public void onCreate(Bundle args) {
        super.onCreate(args);
        previewPackage = getTargetContext().getPackageName();
        check(previewPackage.matches("studio[.]mousedraw[.]rust[.]preview(?:[.]r[1-9][0-9]{3,19})?"));
        phase = args.getString("mdPhase", "");
        cover = args.getString("mdThumb", "normal");
        start();
    }

    @Override public void callActivityOnPause(Activity target) {
        super.callActivityOnPause(target);
        if (ACTIVITY.equals(target.getClass().getName())) pauses++;
    }

    @Override public void callActivityOnDestroy(Activity target) {
        super.callActivityOnDestroy(target);
        if (target == activity) destroyed = target;
    }

    @Override public void callActivityOnResume(Activity target) {
        super.callActivityOnResume(target);
        if (ACTIVITY.equals(target.getClass().getName()) && previewPackage.equals(target.getPackageName())) {
            // A cold emulator can finish applying its configuration during
            // launch. The activity returned by startActivitySync can then
            // already be retired. Follow the actual resumed app window.
            if (target != activity) instances++;
            activity = target;
            resumes++;
        }
    }

    private static void check(boolean value) {
        if (!value) throw new AssertionError();
    }

    private void progress(String name, int value) {
        Bundle status = new Bundle();
        status.putString("mdSmoke", name + "." + value);
        sendStatus(1, status);
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            check(previewPackage.equals(getTargetContext().getPackageName()));
            check(probing() || "save".equals(phase) || "read".equals(phase)
                    || "continue".equals(phase) || "verify".equals(phase));
            // Only metadata in this disposable installation. No file body
            // is opened by the test, even in extended verification.
            File root = getTargetContext().getFilesDir().getCanonicalFile();
            project = new File(root, "Projects/未命名工程.mds");
            check(project.getCanonicalFile().equals(project));
            if (probing()) prepareProbe(root);
            if ("save".equals(phase)) check(!project.exists());
            else check(project.isFile() && project.length() > 0);
            int pid = Process.myPid();
            progress("started", pid);
            runScenario();
            if ("save".equals(phase)) {
                // Check before another process can create a fresh pair. A
                // failed lock could otherwise silently lose every change.
                stage = "settings";
                for (String name : new String[] {"preferences.json", "preferences.previous.json"}) {
                    File file = new File(root, name);
                    check(file.getCanonicalFile().equals(file) && file.isFile()
                            && file.length() > 0 && file.length() <= 8L * 1024 * 1024);
                }
                progress(stage, 1);
            }
            check(pid == Process.myPid());
            progress("alive", pid);
            result.putString("mdSmokeResult", "passed");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable failure) {
            // Keep the workflow log free of arbitrary exception text or device data.
            int line = 0;
            for (StackTraceElement entry : failure.getStackTrace()) {
                if (getClass().getName().equals(entry.getClassName()) && entry.getLineNumber() > 0) {
                    line = entry.getLineNumber();
                    break;
                }
            }
            if (probing() && traceFile != null) {
                try { reportOpenTrace(); }
                catch (Exception ignored) { progress("trace_unavailable", 1); }
            }
            progress("failed_" + stage, line);
            progress("last_surface", surfaceStatus);
            progress("last_width", width);
            progress("last_height", height);
            progress("last_pauses", pauses);
            progress("last_resumes", resumes);
            progress("last_instances", instances);
            try { reportWindow(); }
            catch (Exception unavailable) { progress("last_capture", 0); }
            result.putString("mdSmokeResult", "failed");
            finish(Activity.RESULT_CANCELED, result);
        }
    }

    private boolean probing() {
        return "open_tap".equals(phase) || "open_key".equals(phase);
    }

    // Only the hosted, disposable AVD receives the generated androidTest asset.
    private File traceFile;
    private void prepareProbe(File root) throws Exception {
        check(previewPackage.contains(".preview.r") && android.os.Build.SUPPORTED_ABIS[0].equals("x86_64"));
        File gate = new File(root, "open.cover");
        if ("hold".equals(cover)) {
            check("open_key".equals(phase) && (gate.isFile() || gate.createNewFile()));
        } else if (gate.isFile()) {
            check(gate.delete());
        }
        traceFile = new File(root, "open.trace");
        File marker = new File(root, "open.synthetic");
        if (!marker.isFile()) {
            check(!project.exists() && !traceFile.exists());
            Files.createDirectories(project.getParentFile().toPath());
            try (InputStream source = getContext().getAssets().open("layered.mds")) {
                check(Files.copy(source, project.toPath()) > 8192);
            }
            check(marker.createNewFile());
        } else {
            check(project.isFile() && traceFile.delete());
        }
    }

    private String trace() throws Exception {
        if (!traceFile.isFile()) return "";
        check(traceFile.length() < 8192);
        return new String(Files.readAllBytes(traceFile.toPath()), StandardCharsets.US_ASCII);
    }

    private void waitTrace(String key) throws Exception {
        long until = SystemClock.uptimeMillis() + 45000;
        while (SystemClock.uptimeMillis() < until) {
            String events = trace();
            check(!events.contains("mismatch "));
            if (events.contains(key)) return;
            SystemClock.sleep(60);
        }
        throw new AssertionError();
    }

    private void control(int key, boolean shift) {
        int modifiers = KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON;
        if (shift) modifiers |= KeyEvent.META_SHIFT_ON | KeyEvent.META_SHIFT_LEFT_ON;
        long when = SystemClock.uptimeMillis();
        for (int action : new int[] { KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP }) {
            sendKeySync(new KeyEvent(when, SystemClock.uptimeMillis(), action, key, 0, modifiers));
        }
    }

    @SuppressWarnings("deprecation")
    private void paintLayers(Frame frame) throws Exception {
        stage = "original";
        waitTrace("original ");
        stage = "layered_ink";
        long start = SystemClock.uptimeMillis();
        for (int i = 0; i < 24; i++) {
            // During each of eight independent contacts send an actual
            // Activity trim callback. Never re-send or skip a stroke.
            float y = frame.top + frame.height * (.265f + .020f * i);
            float x = frame.left + frame.width * .395f;
            long down = SystemClock.uptimeMillis();
            point(down, MotionEvent.ACTION_DOWN, true, x, y, .6f);
            for (int j = 1; j <= 12; j++) {
                SystemClock.sleep(12);
                point(down, MotionEvent.ACTION_MOVE, true, x + frame.width * .017f * j, y,
                        1f - Math.abs(6 - j) * .07f);
                if (j == 5 && i % 3 == 1) {
                    runOnMainSync(() -> activity.onTrimMemory(
                        android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW));
                }
            }
            SystemClock.sleep(12);
            point(down, MotionEvent.ACTION_UP, true, x + frame.width * .22f, y, 0f);
            waitTrace("cursor " + (i + 1) + "\n");
            if ((i + 1) % 8 == 0) progress("contacts", i + 1);
        }
        waitTrace("painted ");
        progress("painting_ms", (int)(SystemClock.uptimeMillis() - start));
        progress("pss_painted_kib", (int) android.os.Debug.getPss());
        stage = "undo";
        control(KeyEvent.KEYCODE_Z, false);
        waitTrace("undone ");
        stage = "redo";
        // Both supported profiles use Ctrl+Shift+Z. Ctrl+Y is proof
        // colors in the default profile.
        control(KeyEvent.KEYCODE_Z, true);
        waitTrace("redone ");
        stage = "save_ink";
        control(KeyEvent.KEYCODE_S, false);
        waitTrace("verified_save ");
    }

    private void openOnce(Frame gallery) throws Exception {
        stage = "open_probe";
        waitTrace("card ");
        if ("hold".equals(cover)) waitTrace("thumb_hold ");
        if ("ready".equals(cover)) waitTrace("thumb_ready ");
        Frame card = await(true, f -> f.openX > 0 && f.openY > 0);
        progress("card_focus", card.boardFocused ? 1 : 0);
        progress("old_ready", card.projectCard() ? 1 : 0);
        progress("old_paper", card.paper);
        progress("pss_before_kib", (int) android.os.Debug.getPss());
        long begin = SystemClock.uptimeMillis();
        if ("open_key".equals(phase)) sendKeyDownUpSync(KeyEvent.KEYCODE_ENTER);
        else tap(card.openX, card.openY);
        progress("dispatch_ms", (int)(SystemClock.uptimeMillis() - begin));
        boolean shown = false;
        Frame opened = null;
        boolean wouldRetry = false;
        boolean tracked = false;
        long firstChanged = -1;
        long stale = 0, oldAt = 0, observedAt = 0;
        long ui = 0, copy = 0, inspect = 0, attempts = 0;
        // No second activation. Separately test the old visual predicate.
        while (SystemClock.uptimeMillis() - begin < 65_000) {
            SystemClock.sleep(80);
            long before = SystemClock.uptimeMillis();
            Frame frame = read(true);
            long returned = SystemClock.uptimeMillis();
            long elapsed = returned - begin;
            if (frame != null) {
                attempts++;
                ui += frame.requested - before;
                copy += frame.available - frame.requested;
                inspect += returned - frame.available;
                if (frame.openX != 0) stale = elapsed;
            }
            if (frame == null) continue;
            boolean changed = frame.differsFrom(card);
            if (changed && firstChanged < 0) firstChanged = elapsed;
            if (!tracked && elapsed >= 2500) {
                wouldRetry = frame.projectCard() && !changed;
                oldAt = elapsed;
                tracked = true;
            }
            if (trace().contains("presented ") && changed && frame.openX == 0) {
                observedAt = frame.requested - begin;
                progress("observed_ms", (int)elapsed);
                progress("old_loaded", !frame.projectCard() && frame.paper > 75
                        && frame.middle >= 150 && frame.lower >= 150 && frame.bands >= 6 ? 1 : 0);
                opened = frame;
                shown = true;
                break;
            }
        }
        if (firstChanged >= 0) progress("changed_ms", (int)firstChanged);
        progress("would_retry", wouldRetry ? 1 : 0);
        progress("checked_at_ms", (int)oldAt);
        progress("last_card_ms", (int)stale);
        progress("fresh_request_ms", (int)observedAt);
        progress("good_reads", (int)attempts);
        progress("ui_ms", (int)ui);
        progress("copy_ms", (int)copy);
        progress("inspect_ms", (int)inspect);
        progress("pss_after_kib", (int) android.os.Debug.getPss());
        check(shown && opened != null);
        if ("open_tap".equals(phase)) paintLayers(opened);
        else {
            stage = "reopen_ink";
            waitTrace("verified_reopen ");
        }
        check(reportOpenTrace());
    }

    // Preserve the same fixed, numeric trace on unsuccessful launches too.
    private boolean reportOpenTrace() throws Exception {
        int entered = 0, activated = 0, decoded = 0, presented = 0;
        for (String line : trace().split("\n")) {
            if (!line.matches("[a-z_]{1,20} [0-9]{1,9}")) continue;
            String[] fields = line.split(" ");
            if (!"cursor".equals(fields[0])) progress("trace_" + fields[0], Integer.parseInt(fields[1]));
            if (fields[0].equals("enter")) entered++;
            if (fields[0].equals("activate")) activated++;
            if (fields[0].equals("decoded")) decoded++;
            if (fields[0].equals("presented")) presented++;
        }
        return activated == 1 && decoded == 1 && presented == 1
                && entered == ("open_key".equals(phase) ? 1 : 0);
    }

    private void runScenario() throws Exception {
        UiAutomation system = getUiAutomation();
        check(system != null && system.setRotation(UiAutomation.ROTATION_FREEZE_90));
        Intent launch = new Intent(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .setClassName(previewPackage, ACTIVITY)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        Activity launched = startActivitySync(launch);
        check(launched != null && activity != null);

        stage = "gallery";
        requestOrientation(true);
        Frame gallery = await(true, f -> f.width >= 1000 && f.height >= 520);
        progress(stage, gallery.levels);
        if (probing()) {
            openOnce(gallery);
            return;
        }
        if (!"save".equals(phase)) {
            Frame loaded = verifyReopened("verify".equals(phase) ? warmStart(launch, gallery) : gallery);
            if ("continue".equals(phase)) continueDrawing(loaded);
            if ("verify".equals(phase)) {
                stage = "allfour";
                check(loaded.fourStrokes());
                progress(stage, loaded.added);
                verifySwatch(verifyFullscreen(loaded));
                ensureSettled();
                stage = "cache_identity";
                ImportSmoke inputs = new ImportSmoke(getTargetContext().getCacheDir().toPath());
                inputs.verifyIdentity();
                progress(stage, 1);
                stage = "cache_release";
                inputs.verifyRelease();
                progress(stage, 1);
                stage = "cache_preserve";
                inputs.verifyPreservation();
                progress(stage, 1);
            }
            return;
        }
        // The pinned 160 dpi AVD uses the landscape gallery header.
        float tabX = Math.min(65, gallery.width * .035f) + 220 + 84 + 13 + 54;
        tap(gallery.left + tabX, gallery.top + 25);

        stage = "canvas";
        Frame blank = await(true, f -> f.paper > 75 && f.red < 180 && f.differsFrom(gallery));
        progress(stage, blank.paper);
        stage = "ink";
        draw(blank, .47f);
        Frame ink = await(true, f -> f.red > blank.red + 110 && f.bands >= 6);
        progress(stage, ink.red - blank.red);

        stage = "portrait";
        check(system.setRotation(UiAutomation.ROTATION_FREEZE_0));
        requestOrientation(false);
        Frame portrait = await(false, f -> f.height > ink.height && f.paper > 50 && f.red >= 35);
        progress(stage, portrait.red);

        stage = "landscape";
        check(system.setRotation(UiAutomation.ROTATION_FREEZE_90));
        requestOrientation(true);
        Frame restored = await(true, f -> f.paper > 65 && f.red >= 70 && f.bands >= 4);
        progress(stage, restored.red);

        stage = "background";
        int beforePause = pauses;
        int beforeResume = resumes;
        runOnMainSync(() -> activity.moveTaskToBack(true));
        long until = SystemClock.uptimeMillis() + 8000;
        while (pauses == beforePause && SystemClock.uptimeMillis() < until) SystemClock.sleep(75);
        check(pauses > beforePause);
        progress(stage, pauses);
        // Reopen the same singleTop launch activity through the OS launcher path.
        SystemClock.sleep(600);
        stage = "foreground";
        try (InputStream input = new ParcelFileDescriptor.AutoCloseInputStream(
                system.executeShellCommand("am start -W -a android.intent.action.MAIN "
                        + "-c android.intent.category.LAUNCHER -n " + previewPackage + "/" + ACTIVITY))) {
            byte[] discard = new byte[256];
            while (input.read(discard) != -1) { /* Consume without logging. */ }
        }
        Frame resumed = await(true, f -> resumes > beforeResume && f.red >= 70 && f.bands >= 4);
        progress(stage, resumed.red);

        stage = "baseline";
        long previous = awaitFirstSave();
        progress(stage, 1);
        // A stale last frame is insufficient. Require a new stroke in a
        // separate band after the GPU surface has been handed back.
        stage = "redraw";
        draw(resumed, .60f);
        Frame finalFrame = await(true, f -> f.red > resumed.red + 110
                && f.lower > resumed.lower + 90 && f.bands >= 6);
        progress(stage, finalFrame.lower - resumed.lower);
        check(finalFrame.upper < 100);

        // Ask to save the two existing strokes. Start a third at once and
        // switch away while the tip is still down. The previous write can
        // still own a ticket when focus loss commits the last real points.
        stage = "save";
        long keyTime = SystemClock.uptimeMillis();
        for (int action : new int[] { KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP }) {
            sendKeySync(new KeyEvent(keyTime, SystemClock.uptimeMillis(), action, KeyEvent.KEYCODE_S,
                    0, KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON));
        }
        progress(stage, 1);
        SystemClock.sleep(24);
        stage = "suspend";
        int paused = pauses;
        stroke(finalFrame, .38f, false);
        runOnMainSync(() -> activity.moveTaskToBack(true));
        long deadline = SystemClock.uptimeMillis() + 8000;
        while (pauses == paused && SystemClock.uptimeMillis() < deadline) SystemClock.sleep(50);
        check(pauses > paused);
        progress(stage, pauses);
        stage = "checkpoint";
        // The old project, its journal and a newly published snapshot
        // have separate transactions. Size is diagnostic only. Give the
        // non-rendering writer its full grace period in every case.
        SystemClock.sleep(5300);
        long size = project.length();
        progress(stage, size > previous ? 1 : size == previous ? 2 : 3);
    }

    // Hosted disposable emulator only. Exercise Back -> finish -> new
    // Activity, not just moveTaskToBack / resume of an existing renderer.
    private Frame warmStart(Intent launch, Frame gallery) throws Exception {
        stage = "warm";
        if (!gallery.projectCard()) await(true, Frame::projectCard);
        Activity previous = activity;
        int before = instances, pid = Process.myPid();
        sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        long end = SystemClock.uptimeMillis() + 10_000;
        while (destroyed != previous && SystemClock.uptimeMillis() < end) SystemClock.sleep(40);
        check(destroyed == previous);
        // Exceed both the three-reply buffer and the per-frame drain.
        // Create only synthetic, tiny per-file brushes on this fresh AVD.
        Path dir = getTargetContext().getFilesDir().getCanonicalFile().toPath().resolve("brushes");
        if (Files.notExists(dir, LinkOption.NOFOLLOW_LINKS)) Files.createDirectory(dir);
        check(Files.isDirectory(dir, LinkOption.NOFOLLOW_LINKS));
        for (int i = 0; i < 121; i++) {
            String json = "{\"format\":\"MouseDrawBrush/1\",\"brush\":{\"name\":\"Test "
                    + i + "\",\"tip\":\"round\",\"flow\":1}}";
            Files.write(dir.resolve("warm-" + i + ".mdbrush"),
                    json.getBytes(StandardCharsets.UTF_8), StandardOpenOption.CREATE_NEW);
        }
        check(startActivitySync(new Intent(launch)) != null);
        check(instances > before && activity != previous && pid == Process.myPid());
        requestOrientation(true);
        Frame fresh = await(true, Frame::projectCard);
        progress(stage, fresh.levels);
        return fresh;
    }

    // File length is a readiness hint only. The second process must load
    // the actual MDS through the gallery and prove the newest ink visually.
    private long awaitFirstSave() {
        long deadline = SystemClock.uptimeMillis() + 6000;
        long last = 0;
        int stable = 0;
        while (SystemClock.uptimeMillis() < deadline) {
            SystemClock.sleep(100);
            long length = project.length();
            if (length > 0 && length == last) {
                if (++stable >= 4) return length;
            } else {
                stable = 0;
            }
            last = length;
        }
        throw new AssertionError();
    }

    private Frame verifyReopened(Frame gallery) throws Exception {
        // Wait for the real cover and the Open button rather than sending a
        // keyboard event to an asynchronous, possibly still empty gallery.
        stage = "reopen";
        Frame card = gallery.projectCard() ? gallery : await(true, Frame::projectCard);
        // The optional third process uses the gallery's physical keyboard
        // route. Never substitute a tap for a failed keyboard activation.
        boolean keyboard = "verify".equals(phase);
        if (keyboard) sendKeyDownUpSync(KeyEvent.KEYCODE_ENTER);
        else tap(card.openX, card.openY);
        // One action only. A second input can hide a dropped first
        // activation and can hit a newly opened canvas. This color check
        // is specific to the synthetic red-line fixture.
        Frame loaded = await(true, f -> f.differsFrom(card) && !f.projectCard() && f.paper > 75
                && f.middle >= 150 && f.lower >= 150 && f.bands >= 6);
        progress(stage, loaded.middle + loaded.lower);
        stage = "latest";
        check(loaded.upper >= 150 && loaded.upperBands >= 6);
        progress(stage, loaded.upper);
        return loaded;
    }

    private Frame verifyFullscreen(Frame original) throws Exception {
        // The AVD starts with visible bars. Hiding just the app's toolbar
        // does not change SurfaceView bounds and must fail this check.
        stage = "fullscreen";
        sendKeyDownUpSync(KeyEvent.KEYCODE_F11);
        Frame larger = await(true, f -> f.width >= original.width && f.height > original.height
                && f.paper > 75 && f.lines >= 4 && f.bands >= 6);
        progress(stage, larger.height - original.height);
        stage = "windowed";
        sendKeyDownUpSync(KeyEvent.KEYCODE_F11);
        Frame back = await(true, f -> f.width == original.width && f.height == original.height
                && f.fourStrokes());
        progress(stage, back.height);
        return back;
    }

    private void verifySwatch(Frame restored) throws Exception {
        stage = "pick_preview";
        // The clean, density-pinned AVD has the tablet colour disc in the
        // rightmost toolbar cell. Verify the actual surface before pressing.
        check(restored.discRed >= 110 && restored.probePaper >= 100 && restored.ringRed < 10);
        int sx = restored.left + restored.discX();
        int sy = restored.top + restored.discY();
        int px = restored.left + restored.width / 2;
        int py = restored.top + restored.probeY();
        long start = SystemClock.uptimeMillis();
        point(start, MotionEvent.ACTION_DOWN, false, sx, sy, 1);
        try {
            SystemClock.sleep(16);
            point(start, MotionEvent.ACTION_MOVE, false, px, py, 1);
            // A changed toolbar alone could mean the wrong control moved.
            // The previous ink also has to appear in the lower half-ring.
            Frame preview = await(true, f -> f.discPaper >= 110 && f.ringRed >= 40);
            progress(stage, preview.ringRed);
        } finally {
            point(start, MotionEvent.ACTION_UP, false, sx, sy, 0);
        }
        stage = "pick_return";
        Frame returned = await(true, f -> f.discRed >= 110 && f.ringRed < 10 && f.fourStrokes());
        progress(stage, returned.discRed);
        verifyDelayedFingerCancel(returned);

        // No intervening MOVE. The last actual stylus position must supply
        // the colour, independently of the preview frame and pointer kind.
        stage = "pick_paper";
        penPick(sx, sy, px, py);
        Frame blank = await(true, f -> f.discPaper >= 110 && f.ringRed < 10 && f.fourStrokes());
        progress(stage, blank.discPaper);
        stage = "pick_ink";
        check(blank.inkContrast >= 65);
        penPick(sx, sy, blank.left + blank.inkX, blank.top + blank.inkY);
        Frame painted = await(true, f -> f.discRed >= 110 && f.fourStrokes());
        progress(stage, painted.discRed);
        verifyReusedContact(painted);
    }

    private void verifyDelayedFingerCancel(Frame f) throws Exception {
        // Use local coordinates on the isolated test Surface. No stylus
        // events intervene, so this also preserves the normal palm policy.
        stage = "finger_late";
        int sx = f.discX(), sy = f.discY();
        long old = SystemClock.uptimeMillis();
        point(old, MotionEvent.ACTION_DOWN, false, sx, sy, 1, true);
        point(old, MotionEvent.ACTION_CANCEL, false, sx, sy, 0, true);
        SystemClock.sleep(16);
        long now = SystemClock.uptimeMillis();
        check(now > old);
        point(now, MotionEvent.ACTION_DOWN, false, sx, sy, 1, true);
        try {
            // A delayed family cancellation and release have fresh event
            // clocks but still carry the previous gesture's down time.
            point(old, MotionEvent.ACTION_CANCEL, false, sx, sy, 0, true);
            point(old, MotionEvent.ACTION_UP, false, sx, sy, 0, true);
            point(now, MotionEvent.ACTION_MOVE, false, f.width / 2, f.probeY(), 1, true);
            Frame live = await(true, p -> p.discPaper >= 110 && p.ringRed >= 40);
            progress(stage, live.ringRed);
        } finally {
            point(now, MotionEvent.ACTION_UP, false, sx, sy, 0, true);
        }
        stage = "finger_release";
        Frame restored = await(true, p -> p.discRed >= 110 && p.ringRed < 10 && p.fourStrokes());
        progress(stage, restored.discRed);
    }

    private void verifyReusedContact(Frame f) throws Exception {
        // Android's system input dispatcher can repair or reject malformed
        // sequences before a view sees them. Only this extra check feeds
        // MotionEvents directly to our own foreground SurfaceView, in local
        // coordinates. Ordinary stylus, touch and keys still use the system.
        stage = "reuse_preview";
        int x = f.width / 2, y = f.probeY();
        long old = SystemClock.uptimeMillis();
        point(old, MotionEvent.ACTION_DOWN, true, f.discX(), f.discY(), .6f, true);
        SystemClock.sleep(20);
        point(old, MotionEvent.ACTION_MOVE, true, x, y, .7f, true);
        Frame preview = await(true, p -> p.discPaper >= 110 && p.ringRed >= 40);
        progress(stage, preview.ringRed);

        stage = "reuse_cancel";
        point(old, MotionEvent.ACTION_CANCEL, true, x, y, 0, true);
        Frame cancelled = await(true, p -> p.discRed >= 110 && p.ringRed < 10 && p.fourStrokes());
        progress(stage, cancelled.discRed);

        stage = "reuse_late";
        long fresh = SystemClock.uptimeMillis();
        check(fresh > old);
        point(fresh, MotionEvent.ACTION_DOWN, true, f.discX(), f.discY(), .5f, true);
        // Same device, same pointer id, older down time, *later* event time.
        // Either stale terminal would otherwise abandon the new pickup.
        point(old, MotionEvent.ACTION_CANCEL, true, f.discX(), f.discY(), 0, true);
        point(old, MotionEvent.ACTION_UP, true, f.discX(), f.discY(), 0, true);
        SystemClock.sleep(20);
        point(fresh, MotionEvent.ACTION_UP, true, x, y, 0, true);
        Frame white = await(true, p -> p.discPaper >= 110 && p.ringRed < 10 && p.fourStrokes());
        progress(stage, white.discPaper);

        stage = "reuse_ink";
        check(white.inkContrast >= 65);
        penPick(white.left + white.discX(), white.top + white.discY(),
                white.left + white.inkX, white.top + white.inkY);
        Frame restored = await(true, p -> p.discRed >= 110 && p.fourStrokes());
        progress(stage, restored.discRed);
        verifyRepeatedDown(restored);
    }

    private void verifyRepeatedDown(Frame before) throws Exception {
        // Only the final, disposable process uses this direct SurfaceView
        // path. A duplicated DOWN must not commit the live stroke before
        // cancellation. Require a real visible change first, so a swallowed
        // stroke or a cached pre-input frame cannot satisfy both checks.
        stage = "repeat_ink";
        check(before.probePaper >= 100);
        int x = before.width / 2, y = before.probeY();
        long down = SystemClock.uptimeMillis();
        point(down, MotionEvent.ACTION_DOWN, true, x - 72, y, .8f, true);
        for (int dx = -48; dx <= 72; dx += 24) {
            SystemClock.sleep(16);
            point(down, MotionEvent.ACTION_MOVE, true, x + dx, y, .85f, true);
        }
        Frame live = await(true, p -> p.probeInk >= before.probeInk + 24);
        progress(stage, live.probeInk - before.probeInk);

        stage = "repeat_cancel";
        point(down, MotionEvent.ACTION_DOWN, true, x - 72, y, .8f, true);
        point(down, MotionEvent.ACTION_CANCEL, true, x + 72, y, 0, true);
        Frame after = await(true, p -> p.probeInk <= before.probeInk + 2
                && p.probePaper >= before.probePaper - 2 && p.fourStrokes());
        progress(stage, after.probePaper);
    }

    private void penPick(int sx, int sy, int x, int y) {
        long start = SystemClock.uptimeMillis();
        point(start, MotionEvent.ACTION_DOWN, true, sx, sy, .55f);
        SystemClock.sleep(28);
        point(start, MotionEvent.ACTION_UP, true, x, y, 0);
    }

    private void continueDrawing(Frame loaded) throws Exception {
        stage = "fourth";
        check(loaded.added < 100);
        draw(loaded, .525f);
        Frame changed = await(true, f -> f.red > loaded.red + 150 && f.fourStrokes());
        progress(stage, changed.added);

        // Tap the tablet's library mark in the real top toolbar. This path
        // asks the ordinary workspace to flush edits before leaving.
        stage = "library";
        tap(changed.left + 46, changed.top + 27);
        Frame cover = await(true, f -> f.differsFrom(changed)
                && f.projectCard() && f.lines >= 4);
        progress(stage, cover.lines);
        ensureSettled();
    }

    // Inspect only active MDS names in the two known directories in this
    // clean emulator. No traversal, decoded content or file name reporting.
    private boolean singleProject(Path root) throws Exception {
        int count = 0;
        for (String name : new String[] {"Projects", "Recovery"}) {
            Path directory = root.resolve(name);
            if (name.equals("Recovery") && Files.notExists(directory, LinkOption.NOFOLLOW_LINKS)) continue;
            check(Files.isDirectory(directory, LinkOption.NOFOLLOW_LINKS));
            try (var entries = Files.newDirectoryStream(directory, "*.mds")) {
                for (Path path : entries) {
                    if (!path.equals(project.toPath())) return false;
                    check(Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS));
                    count++;
                }
            }
        }
        return count == 1;
    }

    private void ensureSettled() throws Exception {
        stage = "settled";
        Path root = getTargetContext().getFilesDir().getCanonicalFile().toPath();
        long end = SystemClock.uptimeMillis() + 6000;
        int stable = 0;
        do {
            SystemClock.sleep(200);
            stable = singleProject(root) ? stable + 1 : 0;
            if (stable == 3) {
                progress(stage, 1);
                return;
            }
        } while (SystemClock.uptimeMillis() < end);
        throw new AssertionError();
    }

    private void requestOrientation(boolean landscape) {
        // The AOSP launcher can override a frozen rotation until its first
        // transition has finished. Request the test activity orientation too.
        runOnMainSync(() -> activity.setRequestedOrientation(landscape
                ? ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
                : ActivityInfo.SCREEN_ORIENTATION_PORTRAIT));
    }

    // Failure only. Copy one private preview surface or its own focused
    // error dialog. Never capture the display, launcher, IME or system bars.
    private void reportWindow() throws Exception {
        if (activity == null || !previewPackage.equals(activity.getPackageName())) return;
        Bitmap[] image = new Bitmap[1];
        int[] source = new int[1];
        CountDownLatch done = new CountDownLatch(1);
        runOnMainSync(() -> {
            View decor = activity.getWindow().getDecorView();
            for (View root : WindowInspector.getGlobalWindowViews()) {
                if (root == decor || !root.hasWindowFocus() || !root.isShown()
                        || !previewPackage.equals(root.getContext().getPackageName()) || surface(root) != null) continue;
                int w = root.getWidth(), h = root.getHeight();
                if (w <= 0 || h <= 0 || (long) w * h > 4_000_000) continue;
                Bitmap dialog = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
                try {
                    root.draw(new Canvas(dialog));
                    image[0] = dialog;
                    source[0] = 2;
                    done.countDown();
                    return;
                } catch (RuntimeException ignored) { dialog.recycle(); }
            }
            SurfaceView board = surface(decor);
            if (board == null || board.getWidth() <= 0 || board.getHeight() <= 0
                    || !board.getHolder().getSurface().isValid()) {
                done.countDown();
                return;
            }
            int w = board.getWidth(), h = board.getHeight();
            float factor = Math.min(1f, 896f / Math.max(w, h));
            Bitmap copy = Bitmap.createBitmap(Math.max(1, (int) (factor * w)),
                    Math.max(1, (int) (factor * h)), Bitmap.Config.ARGB_8888);
            try {
                PixelCopy.request(board, copy, status -> {
                    if (status == PixelCopy.SUCCESS) {
                        image[0] = copy;
                        source[0] = 1;
                    } else copy.recycle();
                    done.countDown();
                }, new Handler(Looper.getMainLooper()));
            } catch (RuntimeException restarting) {
                copy.recycle();
                done.countDown();
            }
        });
        if (!done.await(4, TimeUnit.SECONDS) || image[0] == null) {
            progress("last_capture", 0);
            return;
        }
        ByteArrayOutputStream png = new ByteArrayOutputStream();
        boolean copied = image[0].compress(Bitmap.CompressFormat.PNG, 100, png);
        image[0].recycle();
        if (!copied || png.size() > 512 * 1024) return;
        progress("last_capture", source[0]);
        String data = Base64.encodeToString(png.toByteArray(), Base64.NO_WRAP);
        for (int i = 0; i < data.length(); i += 16384) {
            Bundle part = new Bundle();
            part.putString("mdSmokeFrame", data.substring(i, Math.min(i + 16384, data.length())));
            sendStatus(1, part);
        }
    }

    private static SurfaceView surface(View view) {
        if (view instanceof SurfaceView board) return board;
        if (view instanceof ViewGroup group) {
            for (int i = 0; i < group.getChildCount(); i++) {
                SurfaceView board = surface(group.getChildAt(i));
                if (board != null) return board;
            }
        }
        return null;
    }

    private Frame await(boolean landscape, Predicate<Frame> ready) throws Exception {
        long until = SystemClock.uptimeMillis() + 25_000;
        Frame last = null;
        do {
            SystemClock.sleep(140);
            Frame frame = read(landscape);
            if (frame != null) {
                last = frame;
                if (frame.levels >= 24 && ready.test(frame)) return frame;
            }
        } while (SystemClock.uptimeMillis() < until);
        if (last != null) {
            progress("last_levels", last.levels);
            progress("last_paper", last.paper);
            progress("last_red", last.red);
            progress("last_bands", last.bands);
            progress("last_upper", last.upper);
            progress("last_middle", last.middle);
            progress("last_lower", last.lower);
            progress("last_added", last.added);
            progress("last_lines", last.lines);
            progress("last_disc_red", last.discRed);
            progress("last_disc_paper", last.discPaper);
            progress("last_ring_red", last.ringRed);
            progress("last_probe_paper", last.probePaper);
            progress("last_probe_ink", last.probeInk);
        }
        throw new AssertionError();
    }

    // PixelCopy reads only the application's native surface. Re-evaluate
    // visibility and geometry on the UI thread on each configuration change.
    private Frame read(boolean landscape) throws Exception {
        CountDownLatch done = new CountDownLatch(1);
        Frame[] answer = new Frame[1];
        runOnMainSync(() -> {
            Activity owner = activity;
            SurfaceView board = surface(owner.getWindow().getDecorView());
            if (board == null) {
                surfaceStatus = 1;
                done.countDown();
                return;
            }
            int w = board.getWidth(), h = board.getHeight();
            width = w;
            height = h;
            if (!owner.hasWindowFocus() || !board.isShown()
                    || !board.getHolder().getSurface().isValid()) {
                surfaceStatus = !owner.hasWindowFocus() ? 2 : !board.isShown() ? 3 : 4;
                done.countDown();
                return;
            }
            if (w < 300 || h < 300 || (w > h) != landscape || (long) w * h > 4_000_000) {
                surfaceStatus = 5;
                done.countDown();
                return;
            }
            int[] xy = new int[2];
            board.getLocationOnScreen(xy);
            Bitmap bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
            try {
                long requested = SystemClock.uptimeMillis();
                PixelCopy.request(board, bitmap, status -> {
                    long available = SystemClock.uptimeMillis();
                    surfaceStatus = 10 + status;
                    if (status == PixelCopy.SUCCESS && owner == activity && owner.hasWindowFocus()
                            && board.isShown() && board.getWidth() == w && board.getHeight() == h) {
                        answer[0] = new Frame(bitmap, xy[0], xy[1]);
                        answer[0].boardFocused = board.isFocused();
                        answer[0].requested = requested;
                        answer[0].available = available;
                    } else {
                        bitmap.recycle();
                    }
                    done.countDown();
                }, new Handler(Looper.getMainLooper()));
            } catch (IllegalArgumentException restarting) {
                surfaceStatus = 20;
                bitmap.recycle();
                done.countDown();
            }
        });
        check(done.await(4, TimeUnit.SECONDS));
        if (answer[0] != null) answer[0].measure();
        return answer[0];
    }

    private static final class Frame {
        long requested, available;
        final Bitmap bitmap;
        final int left, top, width, height;
        final int[] grid = new int[20 * 12];
        int levels, paper, red, lower, middle, upper, bands, upperBands;
        boolean boardFocused;
        int openX, openY;
        int added, addedBands, lines;
        int discRed, discPaper, probePaper, probeInk, ringRed;
        int inkX, inkY, inkContrast;

        int discX() { return width - 35; }
        int discY() { return height <= 680 ? 24 : 28; }
        int probeY() { return Math.round(height * .27f); }

        boolean fourStrokes() {
            return paper > 75 && upper >= 150 && middle - added >= 150 && lower >= 150
                    && added >= 150 && upperBands >= 6 && addedBands >= 6 && lines >= 4;
        }

        boolean projectCard() {
            return openX != 0 && openY != 0 && paper >= 25 && paper < 70
                    && upper >= 30 && middle >= 30 && lower >= 30 && bands >= 3;
        }

        Frame(Bitmap image, int x, int y) {
            bitmap = image;
            left = x;
            top = y;
            width = image.getWidth();
            height = image.getHeight();
        }

        boolean differsFrom(Frame other) {
            int changed = 0;
            for (int i = 0; i < grid.length; i++) {
                if (Math.abs(grid[i] - other.grid[i]) > 32) changed++;
            }
            return changed > 12;
        }

        void measure() {
            // Count luminance levels to reject a clear/splash buffer. Then
            // examine the central paper only, excluding toolbar and swatches.
            boolean[] grey = new boolean[256];
            int[] row = new int[width];
            for (int i = 0; i < grid.length; i++) {
                grid[i] = Color.green(bitmap.getPixel((2 * (i % 20) + 1) * width / 40,
                        (2 * (i / 20) + 1) * height / 24));
            }
            int total = 0, covered = 0, newest = 0;
            int buttonRows = 0, centerX = 0, centerY = 0;
            int extra = 0, previousInk = -100;
            for (int y = 0; y < height; y++) {
                bitmap.getPixels(row, 0, width, 0, y, width, 1);
                if (width >= 1000 && height >= 500) {
                    if (Math.abs(y - discY()) <= 7) {
                        for (int x = discX() - 7; x <= discX() + 7; x++) {
                            int r = Color.red(row[x]), g = Color.green(row[x]), b = Color.blue(row[x]);
                            if (r > g + 32 && r > b + 25) discRed++;
                            if (Math.min(r, Math.min(g, b)) > 215) discPaper++;
                        }
                    }
                    int delta = y - probeY();
                    if (Math.abs(delta) <= 6) {
                        for (int x = width / 2 - 18; x <= width / 2 + 18; x++) {
                            int r = Color.red(row[x]), g = Color.green(row[x]), b = Color.blue(row[x]);
                            if (r > g + 32 && r > b + 25) probeInk++;
                        }
                    }
                    if (Math.abs(delta) <= 6 || Math.abs(delta - 32) <= 4) {
                        for (int x = width / 2 - 6; x <= width / 2 + 6; x++) {
                            int r = Color.red(row[x]), g = Color.green(row[x]), b = Color.blue(row[x]);
                            if (delta < 10 && Math.min(r, Math.min(g, b)) > 215) probePaper++;
                            if (delta > 10 && r > g + 32 && r > b + 25) ringRed++;
                        }
                    }
                }
                // Only the lower center, where the gallery puts Open below
                // the title and project metadata. Exclude the footer.
                boolean seekButton = y > height * .82f && y < height * .93f;
                int first = width, last = -1, solid = 0, line = 0;
                for (int x = 0; x < width; x++) {
                    int r = Color.red(row[x]), g = Color.green(row[x]), b = Color.blue(row[x]);
                    grey[(r + 2 * g + b) / 4] = true;
                    if (seekButton && x > width * .46f && x < width * .70f
                            && r > 85 && r > g + 50 && r > b + 35) {
                        first = Math.min(first, x);
                        last = x;
                        solid++;
                    }
                    if (x < width * .30f || x > width * .70f
                            || y < height * .33f || y > height * .67f) continue;
                    total++;
                    if (Math.min(Math.min(r, b), g) > 175) paper++;
                    if (r > g + 32 && r > b + 25) {
                        int contrast = r - Math.max(g, b);
                        if (contrast > inkContrast && Math.abs(x - width / 2) < width / 20) {
                            inkX = x;
                            inkY = y;
                            inkContrast = contrast;
                        }
                        red++;
                        line++;
                        int stripe = 1 << (x * 25 / width);
                        if (y >= height * .503f && y <= height * .55f) {
                            added++;
                            extra |= stripe;
                        }
                        if (y > height * .55f) lower++;
                        else if (y >= height * .43f) middle++;
                        else {
                            upper++;
                            newest |= stripe;
                        }
                        covered |= stripe;
                    }
                }
                if (line >= width * .04f) {
                    if (y - previousInk > height * .006f) lines++;
                    previousInk = y;
                }
                if (solid > width * .052f && last - first < width * .17f) {
                    centerX += (first + last) / 2;
                    centerY += y;
                    buttonRows++;
                }
            }
            if (buttonRows > height * .02f) {
                openX = left + centerX / buttonRows;
                openY = top + centerY / buttonRows;
            }
            bitmap.recycle();
            for (boolean present : grey) if (present) levels++;
            paper = paper * 100 / Math.max(total, 1);
            bands = Integer.bitCount(covered);
            upperBands = Integer.bitCount(newest);
            addedBands = Integer.bitCount(extra);
        }
    }

    private void tap(float x, float y) {
        long down = SystemClock.uptimeMillis();
        point(down, MotionEvent.ACTION_DOWN, false, x, y, 1);
        SystemClock.sleep(45);
        point(down, MotionEvent.ACTION_UP, false, x, y, 0);
    }

    private void draw(Frame f, float yRatio) {
        stroke(f, yRatio, true);
    }

    private void stroke(Frame f, float yRatio, boolean lift) {
        long down = SystemClock.uptimeMillis();
        float y = f.top + f.height * yRatio;
        float start = f.left + f.width * .34f;
        float step = f.width * .32f / 18;
        point(down, MotionEvent.ACTION_DOWN, true, start, y, .5f);
        for (int i = 1; i <= 18; i++) {
            SystemClock.sleep(10);
            float pressure = .5f + .48f * (1 - Math.abs(i - 9) / 9f);
            point(down, MotionEvent.ACTION_MOVE, true, start + step * i, y, pressure);
        }
        if (lift) {
            SystemClock.sleep(10);
            point(down, MotionEvent.ACTION_UP, true, start + step * 18, y, 0);
            SystemClock.sleep(400);
        }
    }

    private void point(long down, int action, boolean pen, float x, float y, float pressure) {
        point(down, action, pen, x, y, pressure, false);
    }

    private void point(long down, int action, boolean pen, float x, float y, float pressure,
                       boolean local) {
        MotionEvent.PointerProperties props = new MotionEvent.PointerProperties();
        props.id = 0;
        props.toolType = pen ? MotionEvent.TOOL_TYPE_STYLUS : MotionEvent.TOOL_TYPE_FINGER;
        MotionEvent.PointerCoords coords = new MotionEvent.PointerCoords();
        coords.x = x;
        coords.y = y;
        coords.size = .025f;
        coords.pressure = pressure;
        if (pen) coords.setAxisValue(MotionEvent.AXIS_TILT, .29f);
        boolean batch = pen && action == MotionEvent.ACTION_MOVE;
        // A locally repeated DOWN must carry the identical event clock,
        // whereas an old UP/CANCEL keeps its actual, later delivery time.
        long now = local && action == MotionEvent.ACTION_DOWN ? down : SystemClock.uptimeMillis();
        if (batch) {
            // API 34+ can use the optional NDK reader at two historical
            // samples. Android may still choose to split the delivered event.
            coords.x -= 10;
            coords.pressure *= .88f;
        }
        MotionEvent event = MotionEvent.obtain(down, batch ? now - 6 : now, action, 1,
                new MotionEvent.PointerProperties[] { props }, new MotionEvent.PointerCoords[] { coords },
                0, 0, 1, 1, 0, 0, pen ? InputDevice.SOURCE_STYLUS : InputDevice.SOURCE_TOUCHSCREEN, 0);
        try {
            if (batch) {
                coords.x = x - 5;
                coords.pressure = pressure * .94f;
                event.addBatch(now - 3, new MotionEvent.PointerCoords[] { coords }, 0);
                coords.x = x;
                coords.pressure = pressure;
                event.addBatch(now, new MotionEvent.PointerCoords[] { coords }, 0);
                check(event.getHistorySize() == 2);
            }
            if (local) {
                boolean[] accepted = {false};
                runOnMainSync(() -> {
                    Activity owner = activity;
                    if (owner == null || !owner.hasWindowFocus()) return;
                    SurfaceView board = surface(owner.getWindow().getDecorView());
                    accepted[0] = board != null && board.onTouchEvent(event);
                });
                check(accepted[0]);
            } else {
                sendPointerSync(event);
            }
        } finally {
            event.recycle();
        }
    }
}
