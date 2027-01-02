package studio.mousedraw.rust;

import android.Manifest;
import android.app.Activity;
import android.app.ActivityManager;
import android.app.AlertDialog;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.os.PersistableBundle;
import android.os.PowerManager;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;
import java.util.concurrent.ForkJoinPool;

/** Owns Android lifecycle, display insets and user-mediated system interactions. */
public final class StudioActivity extends Activity implements RenderLoop.Host {
    private static final int CAMERA_REQUEST = 483;
    private static final String FULLSCREEN = "studio.window.fullscreen";
    private final WindowMode mode = new WindowMode();
    private final EditorViewport editorViewport = new EditorViewport();
    private Integer originalBarBehavior;
    private StudioSurface surface;
    private RenderLoop render;
    private final MemoryMonitor memory = new MemoryMonitor(SystemClock::uptimeMillis,
            task -> ForkJoinPool.commonPool().execute(task), this::runOnUiThread,
            this::readMemory, this::sendMemory);
    private Documents documents;
    private Runnable stopThermal;
    private Runnable releaseEditorBack;
    private int activeEditor;
    private AlertDialog warning;
    private PairingScanner scanner;
    private boolean resumed, askingCamera, resumeScan;
    private final BroadcastReceiver powerChanged = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            surface.constraints();
        }
    };

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (getResources().getBoolean(R.bool.offline_trial)) {
            getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE
                    | android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        }
        mode.restore(saved != null && saved.getBoolean(FULLSCREEN, false));
        render = new RenderLoop(getFilesDir().getAbsolutePath(), getApplicationContext(), this);
        documents = new Documents(this, render, saved);
        surface = new StudioSurface(this, render, memory);
        FrameLayout wrapper = new FrameLayout(this);
        wrapper.addView(surface, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        if (Build.VERSION.SDK_INT >= 30) {
            // Keep the renderer and its hit targets at their pre-IME size.
            // A short viewport can otherwise clip the focused widget out of
            // a ScrollArea and trigger a hide/resize/show feedback loop.
            surface.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> positionEditor());
            getWindow().setDecorFitsSystemWindows(false);
            wrapper.setOnApplyWindowInsetsListener((view, insets) -> {
                // In immersive mode a transient bar overlays the canvas.
                // A window caption or cutout always takes space.
                int chrome = mode.active() ? WindowInsets.Type.captionBar() : WindowInsets.Type.systemBars();
                Insets padding = insets.getInsets(chrome | WindowInsets.Type.displayCutout());
                Insets bars = insets.getInsetsIgnoringVisibility(WindowInsets.Type.systemBars());
                Insets gestures = insets.getInsetsIgnoringVisibility(WindowInsets.Type.systemGestures());
                int home = insets.getInsetsIgnoringVisibility(WindowInsets.Type.mandatorySystemGestures()).bottom;
                int buttons = insets.getInsetsIgnoringVisibility(WindowInsets.Type.tappableElement()).bottom;
                int bottom = WindowMode.bottom(padding.bottom, buttons, home);
                view.setPadding(WindowMode.side(padding.left, bars.left, gestures.left), padding.top,
                        WindowMode.side(padding.right, bars.right, gestures.right),
                        bottom);
                editorViewport.insets(insets.getInsets(WindowInsets.Type.ime()).bottom, bottom);
                positionEditor();
                return WindowInsets.CONSUMED;
            });
        }
        setContentView(wrapper);
        surface.requestFocus();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, () -> render.controls(RenderLoop.BACK));
        }
    }

    @Override protected void onStart() {
        super.onStart();
        IntentFilter power = new IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED);
        power.addAction(Intent.ACTION_BATTERY_LOW);
        power.addAction(Intent.ACTION_BATTERY_OKAY);
        power.addAction(Intent.ACTION_POWER_CONNECTED);
        power.addAction(Intent.ACTION_POWER_DISCONNECTED);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(powerChanged, power, Context.RECEIVER_NOT_EXPORTED);
        else registerReceiver(powerChanged, power);
        if (Build.VERSION.SDK_INT >= 29) {
            PowerManager manager = getSystemService(PowerManager.class);
            if (manager != null) stopThermal = Thermal.observe(manager, surface);
        }
    }

    private static final class Thermal {
        static Runnable observe(PowerManager manager, StudioSurface surface) {
            PowerManager.OnThermalStatusChangedListener listener = surface::thermal;
            try {
                manager.addThermalStatusListener(listener);
                return () -> {
                    try { manager.removeThermalStatusListener(listener); }
                    catch (RuntimeException unavailable) { /* Service may have stopped. */ }
                };
            } catch (RuntimeException unavailable) {
                return null;
            }
        }
    }

    @Override protected void onStop() {
        unregisterReceiver(powerChanged);
        if (stopThermal != null) {
            stopThermal.run();
            stopThermal = null;
        }
        super.onStop();
    }

    @Override protected void onResume() {
        super.onResume();
        surface.resume();
        memory.resume();
        resumed = true;
        applyWindowMode(isInMultiWindowMode(), false);
        if (resumeScan) {
            resumeScan = false;
            openScanner();
        }
    }

    @Override protected void onPause() {
        resumed = false;
        memory.pause();
        if (scanner != null) scanner.cancel();
        if (activeEditor != 0) editSession(0, false);
        surface.pause();
        super.onPause();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused && surface != null) surface.resetInput();
        if (render != null) render.controls(RenderLoop.FOCUS, focused ? 1 : 0);
        if (focused) applyWindowMode(isInMultiWindowMode(), true);
    }

    @Override public void onConfigurationChanged(Configuration next) {
        super.onConfigurationChanged(next);
        applyWindowMode(isInMultiWindowMode(), false);
        surface.requestApplyInsets();
        surface.configure();
    }

    @Override public void onMultiWindowModeChanged(boolean multiWindow, Configuration next) {
        super.onMultiWindowModeChanged(multiWindow, next);
        applyWindowMode(multiWindow, false);
        if (surface != null) {
            surface.stopBoost();
            surface.requestApplyInsets();
            surface.configure();
        }
    }

    @SuppressWarnings("deprecation")
    private void applyWindowMode(boolean multiWindow, boolean refocused) {
        if (!resumed || surface == null || isFinishing() || isDestroyed()) return;
        boolean full = mode.target(multiWindow);
        boolean changed = mode.active() != full;
        if (!changed && !(refocused && full && activeEditor == 0)) return;
        try {
            if (Build.VERSION.SDK_INT >= 30) {
                WindowInsetsController controller = getWindow().getInsetsController();
                if (controller == null) return; // Window not attached yet. Retry on focus.
                if (changed) surface.beforeWindowModeChange();
                int bars = WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars();
                if (full) {
                    if (originalBarBehavior == null) originalBarBehavior = controller.getSystemBarsBehavior();
                    controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    controller.hide(bars);
                } else {
                    controller.show(bars);
                    if (originalBarBehavior != null) controller.setSystemBarsBehavior(originalBarBehavior);
                    originalBarBehavior = null;
                }
            } else {
                View decor = getWindow().getDecorView();
                int flags = View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
                if (changed) surface.beforeWindowModeChange();
                int prior = decor.getSystemUiVisibility();
                decor.setSystemUiVisibility(full ? prior | flags : prior & ~flags);
            }
            if (mode.applied(full)) {
                render.controls(RenderLoop.FULLSCREEN, full ? 1 : 0);
                surface.requestApplyInsets();
            }
        } catch (RuntimeException unavailable) {
            mode.restore(mode.active());
            render.message(RenderLoop.STATUS, "当前窗口暂时无法切换全屏");
        }
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (DevicePolicy.pressure(level)) memory.pressure();
    }

    @Override public void onLowMemory() {
        super.onLowMemory();
        memory.lowMemory();
    }

    private MemoryMonitor.Reading readMemory() {
        ActivityManager manager = getApplicationContext().getSystemService(ActivityManager.class);
        if (manager == null) return null;
        ActivityManager.MemoryInfo info = new ActivityManager.MemoryInfo();
        manager.getMemoryInfo(info);
        return MemoryMonitor.Reading.system(info.availMem, info.totalMem, info.threshold, info.lowMemory);
    }

    private void sendMemory(MemoryMonitor.Reading sample, boolean pressure) {
        if (render == null) return;
        if (sample != null) {
            render.memoryBudget(sample.available, sample.total, sample.low);
        } else if (pressure) {
            render.controls(RenderLoop.MEMORY);
        }
    }

    @Override public void onBackPressed() {
        render.controls(RenderLoop.BACK);
    }

    private void positionEditor() {
        // Translate the View, not just its pixels. Android maps touch and
        // stylus samples into the matching local coordinates automatically.
        int up = editorViewport.offset(surface.getHeight());
        if (surface.getTranslationY() != -up) surface.setTranslationY(-up);
    }

    private void editSession(int editor, boolean sensitive) {
        if (Build.VERSION.SDK_INT >= 33 && activeEditor != editor) {
            if (releaseEditorBack != null) {
                releaseEditorBack.run();
                releaseEditorBack = null;
            }
            if (editor > 0) {
                // onKeyPreIme is unreliable on Android 13/14. Only the
                // active editing overlay can precede the normal IME Back
                // callback. The UI never infers Back from a resize.
                OnBackInvokedDispatcher dispatcher = getOnBackInvokedDispatcher();
                android.window.OnBackInvokedCallback back =
                        () -> render.edit(RenderLoop.EDIT_DONE, "", editor);
                dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_OVERLAY, back);
                releaseEditorBack = () -> dispatcher.unregisterOnBackInvokedCallback(back);
            }
        }
        activeEditor = editor;
        editorViewport.focus(editor);
        positionEditor();
        surface.keyboard(editor, sensitive);
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        out.putBoolean(FULLSCREEN, mode.requested());
        documents.saveState(out);
        super.onSaveInstanceState(out);
    }

    @Override protected void onDestroy() {
        if (releaseEditorBack != null) {
            releaseEditorBack.run();
            releaseEditorBack = null;
        }
        if (scanner != null) scanner.cancel();
        if (warning != null) warning.dismiss();
        documents.close();
        render.close(documents::rendererRetired);
        super.onDestroy();
    }

    @Override protected void onActivityResult(int code, int status, Intent data) {
        if (!documents.result(code, status, data)) super.onActivityResult(code, status, data);
    }

    private void scanPairing() {
        if (scanner != null || askingCamera || resumeScan) return;
        try {
            if (!resumed || !getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
                pairingResult("", "当前无法使用相机，可手动粘贴连接信息");
            } else if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                openScanner();
            } else {
                askingCamera = true;
                requestPermissions(new String[]{Manifest.permission.CAMERA}, CAMERA_REQUEST);
            }
        } catch (RuntimeException unavailable) {
            askingCamera = false;
            pairingResult("", "无法请求相机权限，可手动粘贴连接信息");
        }
    }

    @Override public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grants) {
        super.onRequestPermissionsResult(requestCode, permissions, grants);
        if (requestCode != CAMERA_REQUEST || !askingCamera) return;
        askingCamera = false;
        if (permissions.length != 1 || !Manifest.permission.CAMERA.equals(permissions[0])
                || grants.length != 1 || grants[0] != PackageManager.PERMISSION_GRANTED) {
            pairingResult("", "未获相机权限，可手动粘贴连接信息");
        } else if (resumed) {
            openScanner();
        } else {
            resumeScan = true;
        }
    }

    private void openScanner() {
        if (isFinishing() || isDestroyed()) return;
        try {
            if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                pairingResult("", "未获相机权限，可手动粘贴连接信息");
                return;
            }
            scanner = new PairingScanner(this, this::pairingResult);
            scanner.start();
        } catch (RuntimeException unavailable) {
            pairingResult("", "相机不可用，可手动粘贴连接信息");
        }
    }

    private void pairingResult(String code, String status) {
        scanner = null;
        if (isDestroyed()) return;
        render.message(RenderLoop.PAIRING, code);
        if (!status.isEmpty()) render.message(RenderLoop.STATUS, status);
    }

    void paste(int editor) {
        try {
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
            CharSequence selected = clip != null && clip.getItemCount() > 0 ? clip.getItemAt(0).getText() : null;
            if (selected != null && selected.length() > 0 && selected.length() <= 1_048_576) {
                if (editor > 0) render.edit(RenderLoop.EDIT_PASTE, selected.toString(), editor);
                else render.message(RenderLoop.PASTE, selected.toString());
            } else {
                if (editor == 0) render.message(RenderLoop.PASTE, "");
                render.message(RenderLoop.STATUS, "剪贴板中没有可粘贴的文本");
            }
        } catch (RuntimeException unavailable) {
            if (editor == 0) render.message(RenderLoop.PASTE, "");
            render.message(RenderLoop.STATUS, "当前无法读取剪贴板");
        }
    }

    @Override public void request(int kind, String argument) {
        if (isFinishing() || isDestroyed()) return;
        switch (kind) {
            case 0 -> documents.open();
            case 1 -> documents.saveAs(argument);
            case 2 -> documents.export(argument);
            case 3 -> {
                try {
                    ClipboardManager clipboard = getSystemService(ClipboardManager.class);
                    if (clipboard == null) throw new IllegalStateException();
                    ClipData clip = ClipData.newPlainText("MouseDraw", argument);
                    if (argument.contains("mdraw-lan-v1|")) {
                        PersistableBundle extras = new PersistableBundle();
                        // ClipDescription.EXTRA_IS_SENSITIVE, also set on pre-33 devices.
                        extras.putBoolean("android.content.extra.IS_SENSITIVE", true);
                        clip.getDescription().setExtras(extras);
                    }
                    clipboard.setPrimaryClip(clip);
                } catch (RuntimeException unavailable) {
                    render.message(RenderLoop.STATUS, "当前无法复制到剪贴板");
                }
            }
            case 4 -> paste(0);
            case 5 -> finish();
            case 6, 10 -> {
                if (resumed) editSession(Integer.parseInt(argument), kind == 10);
            }
            case 7 -> editSession(0, false);
            case 8 -> scanPairing();
            case 9 -> documents.openBatch();
            case 11 -> documents.restoreAndroid();
            case 12 -> documents.releaseCopy(argument);
            case 13 -> surface.touchPolicy(Integer.parseInt(argument));
            case 14 -> android.widget.Toast.makeText(this,
                    "窗口超过图形设备上限，请缩小窗口至宽高均不超过 " + argument + " 像素。画纸尺寸不变。",
                    android.widget.Toast.LENGTH_LONG).show();
            case 15 -> {
                boolean multiWindow = isInMultiWindowMode();
                if (mode.toggle(multiWindow)) applyWindowMode(false, false);
                else render.message(RenderLoop.STATUS, "退出多窗口模式后可以切换全屏");
            }
            case 16 -> {
                // Geometry is separate from editSession: selection and
                // scrolling must never restart or reopen the input method.
                String[] line = argument.split(":", 3);
                if (resumed && editorViewport.line(Integer.parseInt(line[0]),
                        Integer.parseInt(line[1]), Integer.parseInt(line[2]))) positionEditor();
            }
            default -> render.message(RenderLoop.STATUS, "系统请求未识别");
        }
    }

    @Override public void displayError(String message, boolean canRetry) {
        if (isFinishing() || isDestroyed() || (warning != null && warning.isShowing())) return;
        AlertDialog.Builder dialog = new AlertDialog.Builder(this)
                .setTitle("MouseDraw")
                .setMessage(message == null ? "无法打开绘画窗口" : message)
                .setCancelable(false);
        if (canRetry) {
            dialog.setPositiveButton("重试显示", (d, which) -> render.retryDisplay());
            dialog.setNegativeButton("返回", (d, which) -> render.controls(RenderLoop.BACK));
        } else {
            dialog.setPositiveButton("关闭", (d, which) -> finish());
        }
        warning = dialog.show();
    }
}
