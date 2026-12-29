package studio.mousedraw.rust;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.Dialog;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.util.Size;
import android.view.Display;
import android.view.Gravity;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.Arrays;
import java.util.Collections;

/** Short-lived, foreground-only QR reader. Camera work runs outside the UI and rendering threads. */
final class PairingScanner {
    interface Result { void complete(String code, String status); }

    private static final int PREVIEW = 256;
    private static final String UNAVAILABLE = "无法使用相机，可手动粘贴连接信息";
    private final Activity owner;
    private final Result result;
    private final Dialog dialog;
    private final ImageView image;
    private final Bitmap bitmap = Bitmap.createBitmap(PREVIEW, PREVIEW, Bitmap.Config.ARGB_8888);
    private final Handler ui = new Handler(Looper.getMainLooper());
    private final Runnable timeout = () -> finish("", "扫码已超时，可重新扫描或手动输入");
    private final HandlerThread thread = new HandlerThread("MouseDraw QR", Process.THREAD_PRIORITY_BACKGROUND);
    private Handler worker;
    private volatile boolean closed;
    private volatile boolean previewPending;
    private final int[] pixels = new int[PREVIEW * PREVIEW];

    // Owned by the camera worker below.
    private CameraDevice camera;
    private CameraCaptureSession session;
    private ImageReader frames;
    private PairingCode decoder;
    private byte[] luma;
    private int side;
    private int sensor;
    private boolean front;
    private boolean autofocus;
    private long nextFrame;
    private int attempts;

    PairingScanner(Activity owner, Result result) {
        this.owner = owner;
        this.result = result;
        dialog = new Dialog(owner, android.R.style.Theme_Material_NoActionBar);
        Window window = dialog.getWindow();
        if (window != null) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        LinearLayout layout = new LinearLayout(owner);
        int pad = Math.round(16 * owner.getResources().getDisplayMetrics().density);
        layout.setPadding(pad, pad, pad, pad);
        layout.setFitsSystemWindows(true);
        layout.setGravity(Gravity.CENTER_HORIZONTAL);
        layout.setBackgroundColor(Color.rgb(21, 24, 29));
        layout.setOrientation(LinearLayout.VERTICAL);
        TextView instructions = new TextView(owner);
        instructions.setGravity(Gravity.CENTER);
        instructions.setTextSize(17);
        instructions.setTextColor(Color.WHITE);
        instructions.setText("扫描电脑上的配对二维码\n请让完整二维码出现在框内，图像只在本机处理");
        layout.addView(instructions);
        image = new ImageView(owner);
        image.setScaleType(ImageView.ScaleType.FIT_CENTER);
        image.setImageBitmap(bitmap);
        image.setSaveEnabled(false);
        image.setContentDescription("配对二维码取景框");
        layout.addView(image, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        Button manual = new Button(owner);
        manual.setText("返回手动输入");
        manual.setOnClickListener(view -> cancel());
        layout.addView(manual);
        dialog.setContentView(layout);
        dialog.setOnDismissListener(ignored -> cancel());
    }

    void start() {
        try {
            dialog.show();
            thread.start();
            worker = new Handler(thread.getLooper());
            ui.postDelayed(timeout, 60_000);
            worker.post(this::open);
        } catch (RuntimeException unavailable) {
            finish("", UNAVAILABLE);
        }
    }

    void cancel() { finish("", ""); }

    // All exits converge on the main thread. Explicitly discard stale
    // results if the Activity was paused while decoding.
    private void finish(String code, String status) {
        if (closed) return;
        closed = true;
        ui.removeCallbacks(timeout);
        image.setImageDrawable(null);
        dialog.dismiss();
        if (worker != null) worker.post(this::release);
        else if (thread.isAlive()) thread.quitSafely();
        result.complete(code, status);
    }

    private void fail() {
        if (!closed) ui.post(() -> finish("", UNAVAILABLE));
    }

    @SuppressLint("MissingPermission") // StudioActivity checks the runtime grant for every scan.
    private void open() {
        if (closed) return;
        try {
            CameraManager manager = owner.getSystemService(CameraManager.class);
            if (manager == null) { fail(); return; }
            Size selected = null;
            CameraCharacteristics selectedInfo = null;
            String id = null;
            int best = Integer.MAX_VALUE;
            for (String candidate : manager.getCameraIdList()) {
                if (closed) return;
                CameraCharacteristics info = manager.getCameraCharacteristics(candidate);
                StreamConfigurationMap map = info.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
                if (map == null) continue;
                Size[] sizes = map.getOutputSizes(ImageFormat.YUV_420_888);
                if (sizes == null) continue;
                Integer facing = info.get(CameraCharacteristics.LENS_FACING);
                boolean back = facing != null && facing == CameraCharacteristics.LENS_FACING_BACK;
                for (Size size : sizes) {
                    int shorter = Math.min(size.getWidth(), size.getHeight());
                    int longer = Math.max(size.getWidth(), size.getHeight());
                    if (shorter < 240 || shorter > 960 || longer > 1280) continue;
                    int score = (back ? 0 : 10_000) + Math.abs(shorter - 720) * 4 + longer - shorter;
                    if (score < best) {
                        id = candidate;
                        selected = size;
                        selectedInfo = info;
                        best = score;
                    }
                }
            }
            if (selected == null || selectedInfo == null) { fail(); return; }
            if (closed) return;
            Integer orientation = selectedInfo.get(CameraCharacteristics.SENSOR_ORIENTATION);
            sensor = orientation == null ? 0 : orientation;
            Integer facing = selectedInfo.get(CameraCharacteristics.LENS_FACING);
            front = facing != null && facing == CameraCharacteristics.LENS_FACING_FRONT;
            int[] modes = selectedInfo.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES);
            if (modes != null) {
                for (int mode : modes) {
                    if (mode == CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE) autofocus = true;
                }
            }
            side = Math.min(selected.getWidth(), selected.getHeight());
            decoder = new PairingCode();
            luma = new byte[side * side];
            frames = ImageReader.newInstance(selected.getWidth(), selected.getHeight(), ImageFormat.YUV_420_888, 2);
            frames.setOnImageAvailableListener(this::frame, worker);
            // A late open must still reach a live handler after cancellation.
            if (!closed) manager.openCamera(id, callbacks, ui);
        } catch (CameraAccessException | RuntimeException unavailable) {
            fail();
        }
    }

    private final CameraDevice.StateCallback callbacks = new CameraDevice.StateCallback() {
        @Override public void onOpened(CameraDevice device) {
            if (closed || !worker.post(() -> configure(device))) device.close();
        }

        @Override public void onDisconnected(CameraDevice device) {
            device.close();
            finish("", UNAVAILABLE);
        }

        @Override public void onError(CameraDevice device, int error) {
            device.close();
            finish("", UNAVAILABLE);
        }
    };

    private void configure(CameraDevice device) {
        if (closed) { device.close(); return; }
        camera = device;
        try {
            CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            request.addTarget(frames.getSurface());
            if (autofocus) {
                request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            }
            device.createCaptureSession(Collections.singletonList(frames.getSurface()),
                    new CameraCaptureSession.StateCallback() {
                        @Override public void onConfigured(CameraCaptureSession active) {
                            if (closed) { active.close(); return; }
                            session = active;
                            try {
                                active.setRepeatingRequest(request.build(), null, worker);
                            } catch (CameraAccessException | RuntimeException unavailable) {
                                fail();
                            }
                        }

                        @Override public void onConfigureFailed(CameraCaptureSession active) {
                            active.close();
                            fail();
                        }
                    }, worker);
        } catch (CameraAccessException | RuntimeException unavailable) {
            fail();
        }
    }

    private void frame(ImageReader source) {
        if (closed) return;
        try (Image current = source.acquireLatestImage()) {
            long now = SystemClock.elapsedRealtime();
            if (current == null || now < nextFrame) return;
            nextFrame = now + 125;
            Image.Plane y = current.getPlanes()[0];
            if (!PairingCode.copyY(y.getBuffer(), current.getWidth(), current.getHeight(),
                    y.getRowStride(), y.getPixelStride(), luma)) { fail(); return; }
        } catch (RuntimeException unavailable) {
            fail();
            return;
        }
        if (closed) return;
        if (!previewPending) {
            PairingCode.preview(luma, side, pixels, PREVIEW);
            previewPending = true;
            ui.post(this::preview);
        }
        // Check reversed contrast occasionally without decoding every frame twice.
        String code = decoder.read(luma, side, ++attempts % 4 == 0);
        if (code != null && !closed) {
            ui.post(() -> {
                if (dialog.isShowing()) finish(code, "");
                else cancel();
            });
        }
    }

    private void preview() {
        if (closed) return;
        bitmap.setPixels(pixels, 0, PREVIEW, 0, 0, PREVIEW, PREVIEW);
        Display display = image.getDisplay();
        if (display != null) image.setRotation(PairingCode.rotation(sensor, display.getRotation(), front));
        image.invalidate();
        previewPending = false;
    }

    private static void close(AutoCloseable resource) {
        if (resource == null) return;
        try { resource.close(); }
        catch (Exception ignored) { /* Camera service may already have disconnected. */ }
    }

    private void release() {
        close(session);
        close(camera);
        close(frames);
        if (luma != null) Arrays.fill(luma, (byte) 0);
        Arrays.fill(pixels, 0);
        thread.quitSafely();
    }
}
