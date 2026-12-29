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
    private static final class Contact {
        long id;
        int source;
        float x, y, pressure, tiltX, tiltY, azimuth;
    }

    interface Sink { void submit(ByteBuffer buffer, PointerBatch owner); }

    private final ArrayBlockingQueue<ByteBuffer> free = new ArrayBlockingQueue<>(12);
    private final ArrayList<Contact> contacts = new ArrayList<>(4);
    private final Contact hovering = new Contact();
    private final Sink sink;
    private ByteBuffer current;
    private long lastPen = -1_000_000;
    private float lastAzimuth;

    PointerBatch(Sink sink) { this.sink = sink; }

    void recycle(ByteBuffer buffer) {
        buffer.clear();
        free.offer(buffer);
    }

    void reset() {
        // Pause is handled by the desk. A CANCEL here would erase real samples.
        contacts.clear();
        lastPen = -1_000_000;
    }

    void flush() {
        if (current == null) return;
        sink.submit(current, this);
        current = null;
    }

    private void append(Contact p, long time, int phase, int buttons) {
        if (current == null) {
            current = free.poll();
            if (current == null) current = ByteBuffer.allocateDirect(CAPACITY).order(ByteOrder.nativeOrder());
        }
        current.putLong(p.id).putLong(time).putInt(p.source << 8 | phase).putInt(buttons)
                .putFloat(p.x).putFloat(p.y).putFloat(p.pressure)
                .putFloat(p.tiltX).putFloat(p.tiltY).putFloat(p.azimuth);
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
                append(c, time, CANCEL, 0);
                contacts.remove(i);
            }
        }
    }

    void sample(int phase, int source, int buttons, long id, long time,
                float x, float y, float pressure, float tilt, float orientation) {
        Contact p = contact(id);
        if (source <= ERASER) {
            lastPen = time;
            if (phase == DOWN) cancelFingers(time);
        }
        if (phase == DOWN) {
            if (source == FINGER && (hasPen() || time - lastPen < 140_000)) return;
            if (p != null) {
                append(p, time, CANCEL, 0);
                contacts.remove(p);
            }
            p = new Contact();
            contacts.add(p);
        } else if (phase == HOVER || phase == LEAVE) {
            if (p != null) return;
            p = hovering;
        } else if (p == null) {
            // A finger suppressed by palm rejection cannot take over mid-move.
            return;
        } else {
            // Some drivers report the pen end instead of the eraser at lift.
            // Keep the same tool and pointer identity for the entire transaction.
            source = p.source;
        }
        p.id = id;
        p.source = source;
        if (Float.isFinite(x) && Float.isFinite(y)) {
            p.x = x;
            p.y = y;
        } else if (phase == DOWN) {
            contacts.remove(p);
            return;
        } else if (phase != UP && phase != CANCEL && phase != LEAVE) {
            return;
        }
        if (source <= ERASER) {
            if (Float.isFinite(pressure)) p.pressure = Math.min(1, Math.max(0, pressure));
            if (!Float.isFinite(tilt)) tilt = 0;
            if (tilt > 0.035f && Float.isFinite(orientation)) {
                lastAzimuth = (float) Math.IEEEremainder(orientation - HALF_PI, Math.PI * 2);
            }
            p.azimuth = lastAzimuth;
            double radial = Math.tan(Math.min(HALF_PI - 0.0001f, Math.max(0, tilt)));
            p.tiltX = (float) Math.atan(radial * Math.cos(lastAzimuth));
            p.tiltY = (float) Math.atan(radial * Math.sin(lastAzimuth));
        } else {
            p.pressure = 1;
            p.tiltX = p.tiltY = p.azimuth = 0;
        }
        append(p, time, phase, buttons);
        if (phase == UP || phase == CANCEL) contacts.remove(p);
    }
}
