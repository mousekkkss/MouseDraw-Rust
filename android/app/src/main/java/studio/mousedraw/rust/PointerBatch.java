package studio.mousedraw.rust;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.concurrent.ArrayBlockingQueue;

/** The wire layout is also checked independently by crates/android/src/packet.rs. */
final class PointerBatch {
    static final int STRIDE = 48, CAPACITY = STRIDE * 128;
    static final int DOWN = 0, MOVE = 1, UP = 2, CANCEL = 3, HOVER = 4, LEAVE = 5;
    static final int PEN = 0, ERASER = 1, MOUSE = 2, FINGER = 3;
    private static final float HALF_PI = (float) (Math.PI / 2);
    private static final long PALM_GUARD_US = 140_000;
    private static final long BROAD_GUARD_US = 700_000;
    private static final long WORKBENCH_GUARD_US = 360_000;
    private static final int AUTO = 0, WORKBENCH = 1, STUDIO = 2;
    private int profile = AUTO;
    private boolean guard = true;
    private static final long LOST_PEN_US = 2_500_000;
    private static final class Contact {
        long id, time, streamMillis, initialMicros;
        int source, initialButtons;
        boolean coarse;
        float x, y, pressure, tiltX, tiltY, azimuth;
        float initialX, initialY, initialPressure, initialTilt, initialOrientation;
    }

    interface Sink { void submit(ByteBuffer buffer, PointerBatch owner); }

    private final ArrayBlockingQueue<ByteBuffer> free = new ArrayBlockingQueue<>(12);
    private final ArrayList<Contact> contacts = new ArrayList<>(4);
    private final Contact hovering = new Contact();
    private Contact cursor;
    private final Sink sink;
    private ByteBuffer current;
    // Proximity gates broad touches only. A hovering pen must not keep
    // postponing ordinary two-finger navigation after the tip has lifted.
    private long lastPen = -1_000_000;
    private long lastContact = -1_000_000;
    private int lastDevice;
    private float lastAzimuth;
    private int azimuthDevice;

    PointerBatch(Sink sink) { this.sink = sink; }

    void recycle(ByteBuffer buffer) {
        buffer.clear();
        free.offer(buffer);
    }

    void reset() {
        interrupt();
        lastPen = -1_000_000;
        lastContact = -1_000_000;
        lastAzimuth = 0;
        hovering.time = -1;
        hovering.pressure = 0;
    }

    // A half-turn, an inset change or a display transfer can leave the
    // Surface dimensions untouched. The OS need not send HOVER_EXIT first.
    // In that case retire just the visible cursor at its last real position.
    // Contacts take the existing interrupt path after all real points flush.
    boolean endCoordinates() {
        boolean active = contact();
        if (!active && cursor != null) append(cursor, cursor.time, LEAVE, 0, 0);
        reset();
        return active;
    }

    // A rotation retires coordinates, never the user's touch preferences.
    void policy(int packed) {
        if (packed < 0 || packed > 5) return;
        profile = packed >> 1;
        guard = (packed & 1) != 0;
    }

    // The desk ends the stroke at its last actual sample. Keep that
    // sample's clock and azimuth when a missing UP is followed by hover.
    void interrupt() {
        flush();
        contacts.clear();
        cursor = null;
    }

    boolean staleHover(int device, long time) {
        return hasPen() || (device == lastDevice && time < lastPen);
    }

    boolean stalePenMove(long id, long time) {
        // Most moves do not need a second contact lookup. On overlap check
        // the exact contact, since a different digitizer may have moved too.
        if (contacts.isEmpty()) return true;
        if (time >= lastPen) return false;
        Contact p = contact(id);
        return p == null || time < p.time;
    }

    void flush() {
        if (current == null) return;
        sink.submit(current, this);
        current = null;
    }

    private void append(Contact p, long time, int phase, int buttons) {
        append(p, time, phase, buttons, p.pressure);
    }

    private void append(Contact p, long time, int phase, int buttons, float pressure) {
        if (current == null) {
            current = free.poll();
            if (current == null) current = ByteBuffer.allocateDirect(CAPACITY).order(ByteOrder.nativeOrder());
        }
        int flags = p.source << 8 | phase | (p.coarse ? 1 << 16 : 0);
        current.putLong(p.id).putLong(time).putInt(flags).putInt(buttons)
                .putFloat(p.x).putFloat(p.y).putFloat(pressure)
                .putFloat(p.tiltX).putFloat(p.tiltY).putFloat(p.azimuth);
        cursor = p.source != FINGER && (phase == HOVER || phase == UP) ? p : null;
        if (!current.hasRemaining()) flush();
    }

    static long id(int device, int source, int pointer) {
        // Distinct input sources can simultaneously reuse a pointer number.
        int family = source == ERASER ? PEN : source;
        return ((long) device << 32) | ((long) family << 16) | pointer;
    }

    private Contact contact(long id) {
        for (int i = 0; i < contacts.size(); i++) {
            if (contacts.get(i).id == id) return contacts.get(i);
        }
        return null;
    }

    boolean active(long id) { return contact(id) != null; }

    // getDownTime identifies a gesture, not the last point. A second
    // pointer joining an existing stream shares its original down time.
    void markStream(long id, long downMillis) {
        Contact c = contact(id);
        if (c != null && c.source != MOUSE) c.streamMillis = downMillis;
    }

    boolean olderStream(int device, int source, long downMillis) {
        if (source == MOUSE || downMillis <= 0) return false;
        for (int i = 0; i < contacts.size(); i++) {
            Contact c = contacts.get(i);
            if ((c.id >> 32) != device || c.streamMillis <= downMillis) continue;
            if (source == c.source || source <= ERASER && c.source <= ERASER) return true;
        }
        return false;
    }

    // Only called for a second single-pointer ACTION_DOWN while the first
    // is still open. The same millisecond can contain many distinct samples.
    boolean repeatedPenDown(long id, int source, long streamMillis, long time, int buttons,
                            float x, float y, float pressure, float tilt, float orientation) {
        if (streamMillis <= 0 || time <= 0 || source > ERASER) return false;
        Contact c = contact(id);
        return c != null && c.source == source && c.streamMillis == streamMillis
                && c.initialMicros == time && c.initialButtons == buttons
                && c.initialX == x && c.initialY == y && c.initialPressure == pressure
                && c.initialTilt == tilt && c.initialOrientation == orientation;
    }

    boolean contact() { return !contacts.isEmpty(); }

    boolean hasFinger(int device) {
        for (int i = 0; i < contacts.size(); i++) {
            Contact c = contacts.get(i);
            if (c.source == FINGER && c.id >> 32 == device) return true;
        }
        return false;
    }

    boolean recentPen(long time) {
        if (!guard || profile == STUDIO) return false;
        long period = profile == WORKBENCH ? WORKBENCH_GUARD_US : BROAD_GUARD_US;
        return time >= lastPen && time - lastPen < period;
    }

    boolean rejectBroad(int phase, float major, float minor, float density) {
        if (!guard || profile == STUDIO) return false;
        if (profile == AUTO) return broadTouch(major, minor, density);
        // The older full workbench gated new contacts only. Do not cancel
        // a deliberate pinch just because a finger flattens while dragging.
        if (phase != DOWN || !Float.isFinite(major) || !Float.isFinite(minor)
                || !Float.isFinite(density) || density <= 0 || minor <= 0 || major < minor) return false;
        double x = major / (double) density, y = minor / (double) density;
        return y > 34 || x * y > 1450;
    }

    // A Java fallback on API 31–33 can only tell us the millisecond.
    // Never lose a second real sample because its rounded time appears
    // slightly earlier than an NDK sample in that same millisecond.
    long roundedPenTime(int device, long time) {
        if (device == lastDevice && time >= 0 && time < lastPen && time / 1000 == lastPen / 1000) {
            return lastPen;
        }
        return time;
    }

    // Use only an actual two-axis touchscreen contact area. A single
    // oversized major axis, pressure or a vendor's arbitrary SIZE scale
    // cannot identify a palm. Apply only in the wake of a real pen event.
    static boolean broadTouch(float major, float minor, float density) {
        return Float.isFinite(major) && Float.isFinite(minor) && Float.isFinite(density)
                && density > 0 && major >= minor && major >= 144 * density && minor >= 96 * density;
    }

    boolean lostPen(long time) {
        return time - lastPen >= LOST_PEN_US && hasPen();
    }

    void cancelFamily(int device, int source, long time) {
        for (int i = contacts.size() - 1; i >= 0; i--) {
            Contact c = contacts.get(i);
            if (c.id >> 32 != device) continue;
            if (c.source != source && !(c.source <= ERASER && source <= ERASER)) continue;
            append(c, Math.max(time, c.time), CANCEL, 0);
            contacts.remove(i);
        }
    }

    boolean orphan(long id, long time, boolean freshDown) {
        for (int i = 0; i < contacts.size(); i++) {
            Contact p = contacts.get(i);
            if (p.source > ERASER || (p.id >> 32) != (id >> 32)) continue;
            if (freshDown || time > p.time) return true;
        }
        return false;
    }

    private boolean hasPen() {
        for (int i = 0; i < contacts.size(); i++) {
            if (contacts.get(i).source <= ERASER) return true;
        }
        return false;
    }

    private void cancelFingers(long time) {
        for (int i = contacts.size() - 1; i >= 0; i--) {
            Contact c = contacts.get(i);
            if (c.source == FINGER) {
                append(c, Math.max(c.time, time), CANCEL, 0);
                contacts.remove(i);
            }
        }
    }

    void sample(int phase, int source, int buttons, long id, long time,
                float x, float y, float pressure, float tilt, float orientation) {
        sample(phase, source, buttons, id, time, x, y, pressure, tilt, orientation, false);
    }

    void sample(int phase, int source, int buttons, long id, long time,
                float x, float y, float pressure, float tilt, float orientation, boolean coarse) {
        if (time < 0 || phase < DOWN || phase > LEAVE || source < PEN || source > FINGER) return;
        boolean positioned = Float.isFinite(x) && Float.isFinite(y);
        if (!positioned && phase != UP && phase != CANCEL && phase != LEAVE) return;
        Contact p = contact(id);
        int device = (int) (id >> 32);
        if (phase == DOWN) {
            if (source == FINGER && (hasPen()
                    || (guard && profile != WORKBENCH && time - lastContact < PALM_GUARD_US))) return;
            if (source <= ERASER) cancelFingers(time);
            if (p != null) {
                append(p, time, CANCEL, 0);
                contacts.remove(p);
            }
            p = new Contact();
            if (source <= ERASER) {
                p.initialMicros = time;
                p.initialButtons = buttons;
                p.initialX = x;
                p.initialY = y;
                p.initialPressure = pressure;
                p.initialTilt = tilt;
                p.initialOrientation = orientation;
            }
            if (device == azimuthDevice) p.azimuth = lastAzimuth;
            contacts.add(p);
        } else if (phase == HOVER || phase == LEAVE) {
            if (p != null || hasPen()) return;
            if (source <= ERASER && device == lastDevice && time < lastPen) return;
            p = hovering;
            if (p.id == id && time < p.time) return;
            if (p.id != id && !positioned) return;
            p.azimuth = device == azimuthDevice ? lastAzimuth : 0;
        } else if (p == null) {
            // A finger suppressed by palm rejection cannot take over mid-move.
            return;
        } else {
            // Some drivers report the pen end instead of the eraser at lift.
            // Keep the same tool and pointer identity for the entire transaction.
            source = p.source;
            if (time < p.time) {
                if (phase == MOVE) return;
                // A delayed lift must end the transaction without rewinding a stroke.
                time = p.time;
                coarse = p.coarse;
                positioned = false;
            }
        }
        p.id = id;
        p.source = source;
        p.coarse = coarse;
        p.time = time;
        if (positioned) {
            p.x = x;
            p.y = y;
        }
        if (source <= ERASER) {
            if (phase != HOVER && phase != LEAVE) lastContact = Math.max(lastContact, time);
            if (time >= lastPen) {
                lastPen = time;
                lastDevice = device;
            }
            if (!positioned || phase == HOVER || phase == LEAVE || phase == CANCEL) {
                p.pressure = 0;
            } else if (Float.isFinite(pressure)) {
                p.pressure = Math.min(1, Math.max(0, pressure));
            } else if (phase == UP) {
                p.pressure = 0;
            }
            if (!positioned) {
                // Ignore stale or invalid terminal axes as a unit. Keep the
                // last real tilt for the brush tail and the next upright pen.
                buttons = 0;
            } else {
                if (!Float.isFinite(tilt)) tilt = 0;
                if (phase != LEAVE && phase != CANCEL && tilt > 0.035f && Float.isFinite(orientation)) {
                    // Android reports clockwise from display up. Native strokes use
                    // clockwise from +X. Preserve the last reliable upright direction.
                    p.azimuth = (float) Math.IEEEremainder(orientation - HALF_PI, Math.PI * 2);
                    azimuthDevice = device;
                    lastAzimuth = p.azimuth;
                }
                double radial = Math.tan(Math.min(HALF_PI - 0.0001f, Math.max(0, tilt)));
                p.tiltX = (float) Math.atan(radial * Math.cos(p.azimuth));
                p.tiltY = (float) Math.atan(radial * Math.sin(p.azimuth));
            }
        } else {
            p.pressure = 1;
            p.tiltX = p.tiltY = p.azimuth = 0;
        }
        append(p, time, phase, buttons);
        if (phase == UP || phase == CANCEL) contacts.remove(p);
    }
}
