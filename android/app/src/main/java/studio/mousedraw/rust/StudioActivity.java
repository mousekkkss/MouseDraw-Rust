package studio.mousedraw.rust;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.AlertDialog;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.os.PowerManager;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;

/** Owns Android lifecycle, display insets and user-mediated system interactions. */
public final class StudioActivity extends Activity implements RenderLoop.Host {
    private StudioSurface surface;
    private RenderLoop render;
    private Documents documents;
    private Runnable stopThermal;
    private AlertDialog warning;
    private final BroadcastReceiver powerChanged = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            surface.constraints();
        }
    };

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        render = new RenderLoop(getFilesDir().getAbsolutePath(), this);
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
    }

    @Override protected void onPause() {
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

    @Override protected void onSaveInstanceState(Bundle out) {
        documents.saveState(out);
        super.onSaveInstanceState(out);
    }

    @Override protected void onDestroy() {
        if (warning != null) warning.dismiss();
        documents.close();
        render.close();
        super.onDestroy();
    }

    @Override protected void onActivityResult(int code, int status, Intent data) {
        if (!documents.result(code, status, data)) super.onActivityResult(code, status, data);
    }

    void paste() {
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        try {
            ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
            CharSequence selected = clip != null && clip.getItemCount() > 0 ? clip.getItemAt(0).getText() : null;
            if (selected != null) render.message(RenderLoop.PASTE, selected.toString());
        } catch (RuntimeException unavailable) {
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
                    if (clipboard != null) clipboard.setPrimaryClip(ClipData.newPlainText("MouseDraw", argument));
                } catch (RuntimeException unavailable) {
                    render.message(RenderLoop.STATUS, "当前无法复制到剪贴板");
                }
            }
            case 4 -> paste();
            case 5 -> finish();
            case 6, 7 -> surface.keyboard(kind == 6);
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
