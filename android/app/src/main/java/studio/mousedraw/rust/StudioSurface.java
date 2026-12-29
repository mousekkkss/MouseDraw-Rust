package studio.mousedraw.rust;

import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.os.PowerManager;
import android.os.SystemClock;
import android.text.InputType;
import android.view.Display;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/** Native screen, including the display clock and the system IME endpoint. */
final class StudioSurface extends SurfaceView implements SurfaceHolder.Callback2, DisplayManager.DisplayListener {
    private final RenderLoop renderer;
    private final PointerStream input;
    private final DisplayManager displays;
    private final PowerManager power;
    private final DevicePolicy policy = new DevicePolicy();
    private boolean valid, editing, active, elevated, watching;
    private long activeUntil, boostRetryAt;
    private final ViewportChange viewport = new ViewportChange();
    private final Runnable cool = new Runnable() {
        @Override public void run() {
            long left = activeUntil - SystemClock.uptimeMillis();
            if (left > 0) postDelayed(this, left);
            else setFast(false);
        }
    };

    StudioSurface(Context context, RenderLoop render) {
        super(context);
        renderer = render;
        input = new PointerStream(render);
        displays = context.getSystemService(DisplayManager.class);
        power = context.getSystemService(PowerManager.class);
        getHolder().addCallback(this);
        setFocusable(true);
        setFocusableInTouchMode(true);
        if (Build.VERSION.SDK_INT >= 33) setAutoHandwritingEnabled(false);
    }

    void resume() {
        if (active) return;
        active = true;
        if (displays != null) {
            try {
                if (Build.VERSION.SDK_INT >= 36) {
                    long events = DisplayManager.EVENT_TYPE_DISPLAY_ADDED
                            | DisplayManager.EVENT_TYPE_DISPLAY_CHANGED
                            | DisplayManager.EVENT_TYPE_DISPLAY_REMOVED
                            | DisplayManager.EVENT_TYPE_DISPLAY_REFRESH_RATE;
                    displays.registerDisplayListener(getContext().getMainExecutor(), events, this);
                } else {
                    displays.registerDisplayListener(this, null);
                }
                watching = true;
            } catch (RuntimeException unavailable) {
                watching = false; // configure() still refreshes the current display.
            }
        }
        constraints();
        renderer.controls(RenderLoop.RESUME);
        refresh();
        boost(900);
    }

    void pause() {
        if (!active) return;
        active = false;
        if (watching) {
            try { displays.unregisterDisplayListener(this); }
            catch (RuntimeException unavailable) { /* Service may have stopped. */ }
            watching = false;
        }
        resetInput();
        policy.reset();
        renderer.controls(RenderLoop.PAUSE);
    }

    boolean active() { return active; }

    void resetInput() {
        stopBoost();
        input.reset();
    }

    private void stopBoost() {
        removeCallbacks(cool);
        activeUntil = 0;
        boostRetryAt = 0;
        setFast(false);
    }

    void constraints() {
        if (!active || power == null) return;
        try {
            policy.saving(power.isPowerSaveMode());
            if (policy.constrained()) stopBoost();
            if (Build.VERSION.SDK_INT >= 29) thermal(power.getCurrentThermalStatus());
        } catch (RuntimeException unavailable) {
            // Keep the most recent valid thermal or power-save report.
        }
    }

    void thermal(int status) {
        if (active && policy.thermal(status)) {
            if (policy.constrained()) stopBoost();
            renderer.controls(RenderLoop.THERMAL, status);
        }
    }

    private void refresh() {
        Display display = getDisplay();
        if (active && display != null) {
            float hz = display.getRefreshRate();
            if (policy.refresh(hz)) renderer.controls(RenderLoop.RATE, hz);
        }
    }

    private void boost(int duration) {
        if (!active || !valid || Build.VERSION.SDK_INT < 31 || policy.constrained()) return;
        long now = SystemClock.uptimeMillis();
        if (!elevated && now < boostRetryAt) return;
        activeUntil = Math.max(activeUntil, now + duration);
        if (elevated) return;
        setFast(true);
        if (elevated) postDelayed(cool, duration);
        else boostRetryAt = now + 1000;
    }

    private void setFast(boolean fast) {
        if (fast == elevated || !valid) return;
        try {
            if (Build.VERSION.SDK_INT >= 35) {
                setRequestedFrameRate(fast ? REQUESTED_FRAME_RATE_CATEGORY_HIGH
                        : REQUESTED_FRAME_RATE_CATEGORY_NO_PREFERENCE);
            } else if (Build.VERSION.SDK_INT >= 31) {
                float hz = 0;
                if (fast) {
                    Display display = getDisplay();
                    if (display == null) return;
                    Display.Mode mode = display.getMode();
                    hz = DevicePolicy.seamless(mode.getRefreshRate(), mode.getAlternativeRefreshRates());
                    if (hz == 0) return;
                }
                getHolder().getSurface().setFrameRate(hz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT,
                        Surface.CHANGE_FRAME_RATE_ONLY_IF_SEAMLESS);
            } else return;
            elevated = fast;
        } catch (RuntimeException unsupported) {
            elevated = false;
        }
    }

    @Override public void onDisplayChanged(int displayId) {
        Display display = getDisplay();
        if (display != null && display.getDisplayId() == displayId) refresh();
    }
    @Override public void onDisplayAdded(int id) { refresh(); }
    @Override public void onDisplayRemoved(int id) { refresh(); }
    @Override public void surfaceCreated(SurfaceHolder holder) { valid = true; }
    @Override public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
        boolean first = !viewport.drawable();
        configure(w, h);
        if (first && viewport.drawable()) boost(900);
    }
    @Override public void surfaceRedrawNeededAsync(SurfaceHolder holder, Runnable drawingFinished) {
        if (active && valid && viewport.drawable()) renderer.redraw(drawingFinished);
        else drawingFinished.run();
    }
    @Override public void surfaceRedrawNeeded(SurfaceHolder holder) {
        // Android 8+ uses the asynchronous callback above.
        if (active && valid && viewport.drawable()) renderer.redraw(() -> { });
    }
    private void endCoordinates() {
        boolean activeContact = input.contact();
        // Flush real points first. A separate ordered signal survives even
        // if two rapid resizes later collapse into the original dimensions.
        input.reset();
        if (activeContact) renderer.controls(RenderLoop.INTERRUPTED);
    }
    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        endCoordinates();
        stopBoost();
        valid = false;
        viewport.reset();
        renderer.releaseWindow();
    }

    void configure() {
        configure(viewport.width(), viewport.height());
    }

    private void configure(int width, int height) {
        if (!valid) return;
        if (viewport.update(width, height, getResources().getDisplayMetrics().density)) {
            endCoordinates();
        }
        if (!viewport.drawable()) return;
        refresh();
        input.density(viewport.density());
        renderer.viewport(getHolder().getSurface(), width, height, viewport.density());
    }

    @Override public boolean onTouchEvent(MotionEvent e) {
        int action = e.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            requestFocus();
            if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
        }
        // Frame-aligned resampling is useful for finger scrolling. Give the
        // pen immediate delivery even if a palm had started this stream.
        if ((action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN)
                && PointerStream.immediate(e)) {
            requestUnbufferedDispatch(e);
        }
        boolean handled = input.accept(e);
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
            if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(false);
        }
        if (handled && input.contact()) boost(350);
        return handled;
    }

    @Override public boolean onHoverEvent(MotionEvent e) {
        if (e.getActionMasked() != MotionEvent.ACTION_HOVER_EXIT) boost(350);
        return input.accept(e) || super.onHoverEvent(e);
    }

    @Override public boolean onGenericMotionEvent(MotionEvent e) {
        if (e.getActionMasked() == MotionEvent.ACTION_SCROLL) boost(350);
        return input.accept(e) || super.onGenericMotionEvent(e);
    }

    void keyboard(boolean show) {
        if (editing == show) return;
        editing = show;
        InputMethodManager service = getContext().getSystemService(InputMethodManager.class);
        if (service == null) return;
        if (show) {
            requestFocus();
            service.restartInput(this);
            service.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT);
        } else {
            service.hideSoftInputFromWindow(getWindowToken(), 0);
            service.restartInput(this);
        }
    }

    @Override public boolean onCheckIsTextEditor() { return editing; }

    @Override public InputConnection onCreateInputConnection(EditorInfo out) {
        if (!editing) return null;
        out.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | InputType.TYPE_TEXT_FLAG_MULTI_LINE;
        out.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
        out.initialSelStart = out.initialSelEnd = 0;
        return new Composition(this);
    }

    private static int modifiers(KeyEvent e) {
        return (e.isAltPressed() ? 1 : 0) | (e.isCtrlPressed() ? 2 : 0)
                | (e.isShiftPressed() ? 4 : 0) | (e.isMetaPressed() ? 8 : 0);
    }

    private boolean hardwareKey(int code, KeyEvent e, boolean down) {
        if (input.stylusKey(code, e.getDeviceId(), down && !e.isCanceled())) return true;
        if (code == KeyEvent.KEYCODE_STYLUS_BUTTON_TERTIARY || code == KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL) {
            return false;
        }
        if (e.isSystem() || code == KeyEvent.KEYCODE_BACK) return false;
        int mask = modifiers(e);
        if (editing && ((mask & 10) != 0 || code == KeyEvent.KEYCODE_PASTE ||
                code == KeyEvent.KEYCODE_COPY || code == KeyEvent.KEYCODE_CUT)) {
            if (code == KeyEvent.KEYCODE_V || code == KeyEvent.KEYCODE_PASTE) {
                if (down && e.getRepeatCount() == 0) ((StudioActivity) getContext()).paste();
                return true;
            }
            if (code == KeyEvent.KEYCODE_C || code == KeyEvent.KEYCODE_COPY ||
                    code == KeyEvent.KEYCODE_X || code == KeyEvent.KEYCODE_CUT) {
                if (down && e.getRepeatCount() == 0) {
                    renderer.controls(code == KeyEvent.KEYCODE_C || code == KeyEvent.KEYCODE_COPY
                            ? RenderLoop.COPY : RenderLoop.CUT);
                }
                return true;
            }
        }
        renderer.keyboard(code, mask, down ? 1 + e.getRepeatCount() : 0);
        if (down && editing && (mask & 10) == 0) {
            int unicode = e.getUnicodeChar();
            if (Character.isValidCodePoint(unicode) && !Character.isISOControl(unicode)) {
                renderer.message(RenderLoop.TYPE, new String(Character.toChars(unicode)));
            }
        }
        return true;
    }

    @Override public boolean onKeyDown(int code, KeyEvent e) {
        return hardwareKey(code, e, true) || super.onKeyDown(code, e);
    }

    @Override public boolean onKeyUp(int code, KeyEvent e) {
        return hardwareKey(code, e, false) || super.onKeyUp(code, e);
    }

    private void stroke(int key) {
        renderer.keyboard(key, 0, 1);
        renderer.keyboard(key, 0, 0);
    }

    private final class Composition extends BaseInputConnection {
        private String composing;
        Composition(StudioSurface target) { super(target, true); }
        @Override public boolean setComposingText(CharSequence text, int cursor) {
            if (!editing) return false;
            if (composing == null) renderer.message(RenderLoop.IME_BEGIN, "");
            composing = text.toString();
            renderer.message(RenderLoop.IME_UPDATE, composing);
            return true;
        }
        @Override public boolean commitText(CharSequence text, int cursor) {
            if (!editing) return false;
            if (composing == null) renderer.message(RenderLoop.TYPE, text.toString());
            else {
                renderer.message(RenderLoop.IME_COMMIT, text.toString());
                composing = null;
                renderer.message(RenderLoop.IME_END, "");
            }
            return true;
        }
        @Override public boolean finishComposingText() {
            if (composing != null) {
                if (editing && !composing.isEmpty()) renderer.message(RenderLoop.IME_COMMIT, composing);
                renderer.message(RenderLoop.IME_END, "");
                composing = null;
            }
            return true;
        }
        @Override public boolean deleteSurroundingText(int before, int after) {
            if (!editing || before < 0 || after < 0 || before > 256 || after > 256) return false;
            for (int i = 0; i < before; i++) stroke(KeyEvent.KEYCODE_DEL);
            for (int i = 0; i < after; i++) stroke(KeyEvent.KEYCODE_FORWARD_DEL);
            return true;
        }
        @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            return deleteSurroundingText(before, after);
        }
        @Override public boolean performEditorAction(int code) {
            if (!editing) return false;
            stroke(KeyEvent.KEYCODE_ENTER);
            return true;
        }
    }
}
