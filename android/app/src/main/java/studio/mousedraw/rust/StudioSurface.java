package studio.mousedraw.rust;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.BatteryManager;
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
final class StudioSurface extends SurfaceView implements SurfaceHolder.Callback2,
        DisplayManager.DisplayListener, DevicePolicy.RateTarget {
    private final RenderLoop renderer;
    private final MemoryMonitor memory;
    private final PointerStream input;
    private final DisplayManager displays;
    private final PowerManager power;
    private final DevicePolicy policy = new DevicePolicy();
    private boolean valid, active, watching;
    private int editor, deadAccent;
    private boolean sensitive;
    private Composition connection;
    private final EditorBack editBack = new EditorBack();
    private final ViewportChange viewport = new ViewportChange();
    private final Runnable initialSize = this::adoptInitialSize;
    private final Runnable cool = new Runnable() {
        @Override public void run() {
            long left = policy.cool(StudioSurface.this, SystemClock.uptimeMillis());
            if (left > 0 && !postDelayed(this, left)) policy.release(StudioSurface.this);
        }
    };

    StudioSurface(Context context, RenderLoop render, MemoryMonitor memory) {
        super(context);
        renderer = render;
        this.memory = memory;
        input = new PointerStream(render, this::windowLostFocus);
        displays = context.getSystemService(DisplayManager.class);
        power = context.getSystemService(PowerManager.class);
        getHolder().addCallback(this);
        addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) -> {
            if (viewport.positionChanged(left, top)) endCoordinates();
        });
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
        adoptInitialSize();
        refresh();
        boost(DevicePolicy.Boost.START);
    }

    void pause() {
        if (!active) return;
        active = false;
        removeCallbacks(initialSize);
        if (watching) {
            try { displays.unregisterDisplayListener(this); }
            catch (RuntimeException unavailable) { /* Service may have stopped. */ }
            watching = false;
        }
        resetInput();
        policy.reset();
        renderer.controls(RenderLoop.PAUSE);
    }

    void touchPolicy(int packed) { input.policy(packed); }

    void resetInput() {
        editBack.reset();
        stopBoost();
        input.reset();
        releaseInterception();
    }

    private void releaseInterception() {
        if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(false);
    }

    void stopBoost() {
        removeCallbacks(cool);
        policy.release(this);
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) boost(DevicePolicy.Boost.REFRESH);
        else stopBoost();
    }

    // One sticky snapshot on resume or a power transition, never a timer,
    // per-frame binder call or a stream of percentage-change broadcasts.
    private boolean lowOnBattery() {
        try {
            Intent battery = getContext().registerReceiver(null,
                    new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            if (battery == null) return false;
            boolean low = Build.VERSION.SDK_INT >= 28
                    && battery.getBooleanExtra(BatteryManager.EXTRA_BATTERY_LOW, false);
            return DevicePolicy.lowOnBattery(
                    battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, -1), low,
                    battery.getIntExtra(BatteryManager.EXTRA_LEVEL, -1),
                    battery.getIntExtra(BatteryManager.EXTRA_SCALE, -1));
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    void constraints() {
        if (!active || power == null) return;
        try {
            boolean saving = power.isPowerSaveMode();
            policy.saving(saving);
            renderer.controls(RenderLoop.POWER_SAVER, saving || lowOnBattery() ? 1 : 0);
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
        if (display == null) {
            policy.mode(0, null);
            stopBoost();
            return;
        }
        int id, turns;
        float hz;
        try {
            id = display.getDisplayId();
            turns = display.getRotation();
            hz = active ? display.getRefreshRate() : 0;
        } catch (RuntimeException unavailable) {
            // A display can disappear between notification and lookup.
            // Keep the last valid rate until the next display callback.
            policy.mode(0, null);
            stopBoost();
            return;
        }
        if (viewport.displayChanged(id, turns)) {
            endCoordinates();
            stopBoost();
        }
        if (!active) return;
        if (policy.refresh(hz)) renderer.controls(RenderLoop.RATE, hz);
        // Query the mode when display configuration changes, never from a
        // pointer packet. A rejected request must not replace the real clock.
        if (Build.VERSION.SDK_INT >= 31) {
            try {
                Display.Mode mode = display.getMode();
                if (policy.mode(mode.getRefreshRate(), mode.getAlternativeRefreshRates())) stopBoost();
                else boost(DevicePolicy.Boost.REFRESH);
            } catch (RuntimeException unavailable) {
                if (policy.mode(0, null)) stopBoost();
            }
        }
    }

    private void boost(DevicePolicy.Boost reason) {
        if (!active || !valid || !viewport.drawable() || Build.VERSION.SDK_INT < 31 || policy.constrained()) return;
        long delay = policy.boost(Build.VERSION.SDK_INT, this, SystemClock.uptimeMillis(), reason, hasWindowFocus());
        if (delay > 0 && !postDelayed(cool, delay)) policy.release(this);
    }

    @Override public void viewBoost(boolean enabled) {
        if (Build.VERSION.SDK_INT >= 35) {
            setRequestedFrameRate(enabled ? REQUESTED_FRAME_RATE_CATEGORY_HIGH
                    : REQUESTED_FRAME_RATE_CATEGORY_NO_PREFERENCE);
        }
    }

    @Override public void surfaceRate(float hz) {
        if (Build.VERSION.SDK_INT >= 31) {
            getHolder().getSurface().setFrameRate(hz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT,
                    Surface.CHANGE_FRAME_RATE_ONLY_IF_SEAMLESS);
        }
    }

    @Override public void onDisplayChanged(int displayId) {
        Display display = getDisplay();
        if (display != null && display.getDisplayId() == displayId) refresh();
    }
    @Override public void onDisplayAdded(int id) { refresh(); }
    @Override public void onDisplayRemoved(int id) { refresh(); }
    @Override public void surfaceCreated(SurfaceHolder holder) {
        valid = true;
        // Let the ordinary surfaceChanged callback win. A redraw requested
        // without a size callback can still use this holder's actual extent.
        if (active) post(initialSize);
    }

    private void adoptInitialSize() {
        if (!valid || !active || !viewport.needsInitialSize()) return;
        android.graphics.Rect bounds = getHolder().getSurfaceFrame();
        if (bounds.width() > 0 && bounds.height() > 0) {
            configure(bounds.width(), bounds.height());
        }
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
        removeCallbacks(initialSize);
        boolean first = !viewport.drawable();
        configure(w, h);
        if (first && viewport.drawable()) boost(DevicePolicy.Boost.START);
    }
    @Override public void surfaceRedrawNeededAsync(SurfaceHolder holder, Runnable drawingFinished) {
        adoptInitialSize();
        if (active && valid && viewport.drawable()) renderer.redraw(drawingFinished);
        else drawingFinished.run();
    }
    @Override public void surfaceRedrawNeeded(SurfaceHolder holder) {
        // Android 8+ uses the asynchronous callback above.
        adoptInitialSize();
        if (active && valid && viewport.drawable()) renderer.redraw(() -> { });
    }
    void beforeWindowModeChange() {
        if (input.contact()) endCoordinates();
    }

    private void endCoordinates() {
        // Flush real points first. A separate ordered signal survives even
        // if two rapid resizes later collapse into the original dimensions.
        boolean activeContact = input.endCoordinates();
        releaseInterception();
        if (activeContact) renderer.controls(RenderLoop.INTERRUPTED);
    }
    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        removeCallbacks(initialSize);
        endCoordinates();
        stopBoost();
        valid = false;
        viewport.reset();
        renderer.releaseWindow();
    }

    void configure() {
        if (viewport.needsInitialSize()) adoptInitialSize();
        else configure(viewport.width(), viewport.height());
    }

    private void configure(int width, int height) {
        if (!valid) return;
        if (viewport.update(width, height, getResources().getDisplayMetrics().density)) {
            endCoordinates();
            if (!viewport.drawable()) {
                stopBoost();
                renderer.suspendViewport();
            }
        }
        if (!viewport.drawable()) return;
        refresh();
        input.density(viewport.density());
        renderer.viewport(getHolder().getSurface(), width, height, viewport.density());
    }

    // On a task switch InputDispatcher can cancel a pen before either
    // onPause or the View's window-focus callback. The cached View flag
    // is still true then. Query the window owner only for this rare case.
    @SuppressWarnings("deprecation")
    private boolean windowLostFocus() {
        if (!hasWindowFocus()) return true;
        try {
            android.view.WindowId window = getWindowId();
            return window != null && !window.isFocused();
        } catch (RuntimeException unavailable) {
            // Without evidence of focus loss, keep normal rejection semantics.
            return false;
        }
    }

    @Override public boolean onTouchEvent(MotionEvent e) {
        if (!viewport.acceptsInput(active, valid)) return false;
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
        if ((action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL)
                && !input.contact()) {
            releaseInterception();
            memory.afterContact(e.getEventTime());
        }
        if (handled && input.contact()) boost(DevicePolicy.Boost.INPUT);
        return handled;
    }

    @Override public boolean onHoverEvent(MotionEvent e) {
        if (!viewport.acceptsInput(active, valid)) return false;
        if (e.getActionMasked() != MotionEvent.ACTION_HOVER_EXIT) boost(DevicePolicy.Boost.INPUT);
        return input.accept(e) || super.onHoverEvent(e);
    }

    @Override public boolean onGenericMotionEvent(MotionEvent e) {
        if (!viewport.acceptsInput(active, valid)) return false;
        if (e.getActionMasked() == MotionEvent.ACTION_SCROLL) boost(DevicePolicy.Boost.INPUT);
        return input.accept(e) || super.onGenericMotionEvent(e);
    }

    void keyboard(int next, boolean password) {
        boolean changed = next != editor;
        if (!changed && next == 0) return;
        if (changed) {
            editor = next;
            sensitive = password;
            deadAccent = 0;
            if (connection != null) connection.session.retire();
            connection = null;
        } else if (connection != null) {
            connection.session.cursorMoved();
        }
        InputMethodManager service = getContext().getSystemService(InputMethodManager.class);
        if (service == null) return;
        if (next > 0) {
            requestFocus();
            if (changed) service.restartInput(this);
            service.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT);
        } else {
            service.hideSoftInputFromWindow(getWindowToken(), 0);
            service.restartInput(this);
        }
    }

    @Override public boolean onCheckIsTextEditor() { return editor != 0; }

    @Override public InputConnection onCreateInputConnection(EditorInfo out) {
        if (editor == 0) return null;
        if (connection != null) connection.session.retire();
        out.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | (sensitive ? InputType.TYPE_TEXT_VARIATION_PASSWORD : InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        out.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
        if (sensitive) out.imeOptions |= EditorInfo.IME_ACTION_DONE;
        out.initialSelStart = out.initialSelEnd = 0;
        connection = new Composition(this);
        return connection;
    }

    private static int modifiers(KeyEvent e) {
        return (e.isAltPressed() ? 1 : 0) | (e.isCtrlPressed() ? 2 : 0)
                | (e.isShiftPressed() ? 4 : 0) | (e.isMetaPressed() ? 8 : 0);
    }

    private boolean hardwareKey(int code, KeyEvent e, boolean down, boolean fromIme) {
        if (input.stylusKey(code, e.getDeviceId(), down && !e.isCanceled())) return true;
        if (code == KeyEvent.KEYCODE_STYLUS_BUTTON_TERTIARY || code == KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL) {
            return false;
        }
        if (e.isSystem() || code == KeyEvent.KEYCODE_BACK) return false;
        int mask = modifiers(e);
        if (editor > 0 && down && connection != null) connection.session.cursorMoved();
        int operation = editor > 0 ? KeyboardCommands.clipboard(code, mask) : 0;
        if (operation != 0) {
            if (down && e.getRepeatCount() == 0) {
                if (operation == RenderLoop.EDIT_PASTE) ((StudioActivity) getContext()).paste(editor);
                else renderer.edit(operation, "", editor);
            }
            return true;
        }
        // Physical releases must clear temporary tools and modifiers even
        // if the editor changed between the original press and release.
        renderer.keyboard(code, mask, down ? 1 + e.getRepeatCount() : 0, down || fromIme ? editor : 0);
        if (down && editor > 0 && ((mask & 10) == 0 || (mask & 11) == 3)) {
            int unicode = e.getUnicodeChar();
            if ((unicode & android.view.KeyCharacterMap.COMBINING_ACCENT) != 0) {
                deadAccent = unicode & android.view.KeyCharacterMap.COMBINING_ACCENT_MASK;
                if (!Character.isValidCodePoint(deadAccent)) deadAccent = 0;
            } else if (Character.isValidCodePoint(unicode) && !Character.isISOControl(unicode)) {
                String prefix = "";
                if (deadAccent != 0) {
                    int combined = KeyEvent.getDeadChar(deadAccent, unicode);
                    if (combined != 0) unicode = combined;
                    else prefix = new String(Character.toChars(deadAccent));
                    deadAccent = 0;
                }
                renderer.edit(RenderLoop.TYPE, prefix + new String(Character.toChars(unicode)), editor);
            } else if (!KeyEvent.isModifierKey(code)) {
                deadAccent = 0;
            }
        }
        return true;
    }

    @Override public boolean onKeyPreIme(int code, KeyEvent e) {
        if (Build.VERSION.SDK_INT < 33 && code == KeyEvent.KEYCODE_BACK) {
            if (e.getAction() == KeyEvent.ACTION_DOWN && editBack.down(editor, e.getRepeatCount())) {
                return true;
            }
            if (e.getAction() == KeyEvent.ACTION_UP && editBack.pending()) {
                int target = editBack.up(editor, e.isCanceled());
                if (target != 0) renderer.edit(RenderLoop.EDIT_DONE, "", target);
                return true;
            }
        }
        return super.onKeyPreIme(code, e);
    }

    @Override public boolean onKeyDown(int code, KeyEvent e) {
        return hardwareKey(code, e, true, false) || super.onKeyDown(code, e);
    }

    @Override public boolean onKeyUp(int code, KeyEvent e) {
        return hardwareKey(code, e, false, false) || super.onKeyUp(code, e);
    }

    @Override public boolean onKeyMultiple(int code, int count, KeyEvent e) {
        if (editor > 0 && code == KeyEvent.KEYCODE_UNKNOWN && e.getCharacters() != null) {
            renderer.edit(RenderLoop.IME_COMMIT, e.getCharacters(), editor);
            return true;
        }
        return super.onKeyMultiple(code, count, e);
    }

    private final class Composition extends BaseInputConnection {
        final TextSession session;
        Composition(StudioSurface target) {
            super(target, true);
            session = new TextSession(editor, renderer::edit, sensitive);
        }
        @Override public void closeConnection() {
            // BaseInputConnection may call finishComposingText on close.
            // Invalidate first so a retired connection cannot commit again.
            session.retire();
            if (connection == this) connection = null;
            super.closeConnection();
        }
        @Override public boolean setComposingText(CharSequence text, int cursor) {
            return session.update(editor, text);
        }
        @Override public boolean commitText(CharSequence text, int cursor) {
            if (!session.commit(editor, text)) return false;
            int move = TextSession.moveAfterCommit(text, cursor);
            if (move != 0) {
                session.cursorMoved();
                renderer.stroke(move < 0 ? KeyEvent.KEYCODE_DPAD_LEFT : KeyEvent.KEYCODE_DPAD_RIGHT,
                        0, Math.abs(move), editor);
            }
            return true;
        }
        @Override public boolean finishComposingText() { return session.finish(editor); }

        private boolean erase(int before, int after, boolean codePoints) {
            if (!session.accepts(editor) || after < 0 || after > 256) return false;
            int backwards = session.backspaces(before, codePoints);
            if (backwards < 0) return false;
            renderer.stroke(KeyEvent.KEYCODE_DEL, 0, backwards, editor);
            renderer.stroke(KeyEvent.KEYCODE_FORWARD_DEL, 0, after, editor);
            return true;
        }
        @Override public boolean deleteSurroundingText(int before, int after) {
            return erase(before, after, false);
        }
        @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            return erase(before, after, true);
        }
        @Override public boolean performEditorAction(int code) {
            if (!session.finish(editor)) return false;
            session.cursorMoved();
            switch (code) {
                case EditorInfo.IME_ACTION_DONE -> renderer.edit(RenderLoop.EDIT_DONE, "", editor);
                case EditorInfo.IME_ACTION_NEXT -> renderer.stroke(KeyEvent.KEYCODE_TAB, 0, 1, editor);
                case EditorInfo.IME_ACTION_PREVIOUS -> renderer.stroke(KeyEvent.KEYCODE_TAB, 4, 1, editor);
                default -> renderer.stroke(KeyEvent.KEYCODE_ENTER, 0, 1, editor);
            }
            return true;
        }
        @Override public boolean performContextMenuAction(int code) {
            if (!session.accepts(editor)) return false;
            session.cursorMoved();
            switch (code) {
                case android.R.id.selectAll -> renderer.stroke(KeyEvent.KEYCODE_A, 2, 1, editor);
                case android.R.id.copy -> renderer.edit(RenderLoop.EDIT_COPY, "", editor);
                case android.R.id.cut -> renderer.edit(RenderLoop.EDIT_CUT, "", editor);
                case android.R.id.paste, android.R.id.pasteAsPlainText -> ((StudioActivity) getContext()).paste(editor);
                default -> { return false; }
            }
            return true;
        }
        @Override public boolean sendKeyEvent(KeyEvent event) {
            if (!session.accepts(editor)) return false;
            if (event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
                if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) {
                    renderer.edit(RenderLoop.EDIT_DONE, "", editor);
                }
                return true;
            }
            if (event.getAction() == KeyEvent.ACTION_MULTIPLE) {
                return onKeyMultiple(event.getKeyCode(), event.getRepeatCount(), event);
            }
            return hardwareKey(event.getKeyCode(), event, event.getAction() == KeyEvent.ACTION_DOWN, true);
        }
    }
}
