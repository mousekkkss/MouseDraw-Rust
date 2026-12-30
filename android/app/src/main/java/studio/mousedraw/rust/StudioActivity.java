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
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;

/** Owns Android lifecycle, display insets and user-mediated system interactions. */
public final class StudioActivity extends Activity implements RenderLoop.Host {
    private static final int CAMERA_REQUEST = 483;
    private StudioSurface surface;
    private RenderLoop render;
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
        render = new RenderLoop(getFilesDir().getAbsolutePath(), getApplicationContext(), this);
        documents = new Documents(this, render, saved);
        surface = new StudioSurface(this, render);
        FrameLayout wrapper = new FrameLayout(this);
        wrapper.addView(surface, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            wrapper.setOnApplyWindowInsetsListener((view, insets) -> {
                Insets padding = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(padding.left, padding.top, padding.right, padding.bottom);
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
        memory(false);
        resumed = true;
        if (resumeScan) {
            resumeScan = false;
            openScanner();
        }
    }

    @Override protected void onPause() {
        resumed = false;
        if (scanner != null) scanner.cancel();
        if (activeEditor != 0) editSession(0, false);
        surface.pause();
        super.onPause();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused && surface != null) surface.resetInput();
        if (render != null) render.controls(RenderLoop.FOCUS, focused ? 1 : 0);
    }

    @Override public void onConfigurationChanged(Configuration next) {
        super.onConfigurationChanged(next);
        surface.configure();
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (DevicePolicy.pressure(level)) memory(true);
    }

    @Override public void onLowMemory() {
        super.onLowMemory();
        memory(true);
    }

    private void memory(boolean pressure) {
        if (render == null) return;
        if (surface != null && surface.active()) {
            try {
                ActivityManager manager = getSystemService(ActivityManager.class);
                if (manager != null) {
                    ActivityManager.MemoryInfo info = new ActivityManager.MemoryInfo();
                    manager.getMemoryInfo(info);
                    int total = DevicePolicy.mib(info.totalMem);
                    int available = Math.min(total, DevicePolicy.mib(info.availMem));
                    if (total > 0) {
                        render.memoryBudget(available, total, info.lowMemory || pressure);
                        return;
                    }
                }
            } catch (RuntimeException unavailable) {
                // The original trim signal remains useful without an estimate.
            }
        }
        if (pressure) render.controls(RenderLoop.MEMORY);
    }

    @Override public void onBackPressed() {
        render.controls(RenderLoop.BACK);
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
        surface.keyboard(editor, sensitive);
    }

    @Override protected void onSaveInstanceState(Bundle out) {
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
        render.close();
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

    private void restoreAndroid() {
        new AlertDialog.Builder(this)
                .setTitle("从旧版导入工程")
                .setMessage("请先在旧版原生画室和完整工作台分别导出需要的 MDS。"
                        + "在系统文件选择器中授权读取一个副本。旧应用的私有数据不会被访问。"
                        + "核对图层和最近笔迹前请保留原应用与备份。")
                .setPositiveButton("选择已导出的 MDS", (dialog, which) -> documents.openLegacy())
                .setNegativeButton("取消", (dialog, which) -> render.message(RenderLoop.STATUS, "已取消导入"))
                .setOnCancelListener(dialog -> render.message(RenderLoop.STATUS, "已取消导入"))
                .show();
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
            case 11 -> restoreAndroid();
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
