package studio.mousedraw.rust;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.LuminanceSource;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.ReaderException;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import java.nio.ByteBuffer;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Pure luminance pipeline. No image files, intents, content providers or DNS. */
final class PairingCode {
    private static final Pattern INVITE = Pattern.compile(
            "mdraw-lan-v1\\|((?:[0-9]{1,3}\\.){3}[0-9]{1,3}"
            + "|\\[(?:::1|(?:f[cd][0-9a-f]{2}|fe[89ab][0-9a-f]):[0-9a-f:]{1,34})\\])"
            + ":([1-9][0-9]{0,4})\\|[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]");

    private final QRCodeReader reader = new QRCodeReader();

    // Only accept the format emitted by the desktop. The transport layer
    // must still parse the actual address, scope and key before connecting.
    static boolean accepts(String text) {
        if (text == null || text.length() > 192) return false;
        Matcher m = INVITE.matcher(text);
        if (!m.matches() || Integer.parseInt(m.group(2)) > 65535) return false;
        String host = m.group(1);
        if (host.startsWith("[")) {
            String ip = host.substring(1, host.length() - 1);
            int gap = ip.indexOf("::");
            if (gap != ip.lastIndexOf("::") || ip.endsWith(":") && !ip.endsWith("::")) return false;
            int words = 0;
            for (String part : ip.split(":", -1)) {
                if (part.length() > 4) return false;
                if (!part.isEmpty()) words++;
            }
            return gap == -1 ? words == 8 : words < 8;
        }
        String[] octets = host.split("\\.");
        int a = Integer.parseInt(octets[0]);
        int b = Integer.parseInt(octets[1]);
        for (String part : octets) {
            if (Integer.parseInt(part) > 255 || part.length() > 1 && part.startsWith("0")) return false;
        }
        return a == 10 || a == 127 || a == 192 && b == 168 || a == 169 && b == 254
                || a == 172 && b >= 16 && b <= 31;
    }

    String read(byte[] luma, int side, boolean inverted) {
        if (side < 32 || side > 960 || side * side != luma.length) return null;
        LuminanceSource source = new PlanarYUVLuminanceSource(
                luma, side, side, 0, 0, side, side, false);
        try {
            BinaryBitmap image = new BinaryBitmap(new HybridBinarizer(inverted ? source.invert() : source));
            String text = reader.decode(image).getText();
            return accepts(text) ? text : null;
        } catch (ReaderException | RuntimeException unreadable) {
            return null;
        } finally {
            reader.reset();
        }
    }

    /** Crop the central square, never reading row padding or mutating the image's buffer. */
    static boolean copyY(ByteBuffer plane, int width, int height, int row, int step, byte[] dst) {
        int side = Math.min(width, height);
        if (side <= 0 || side > 960 || Math.max(width, height) > 1280 || step < 1
                || row <= (long) (width - 1) * step || dst.length != side * side) return false;
        ByteBuffer in = plane.duplicate();
        long start = in.position() + (long) ((height - side) / 2) * row
                + (long) ((width - side) / 2) * step;
        if (start + (side - 1L) * ((long) row + step) >= in.limit()) return false;
        for (int y = 0; y < side; y++) {
            int offset = (int) start + y * row;
            if (step == 1) {
                in.position(offset);
                in.get(dst, y * side, side);
            } else {
                for (int x = 0; x < side; x++) dst[y * side + x] = in.get(offset + x * step);
            }
        }
        return true;
    }

    static void preview(byte[] y, int side, int[] pixels, int size) {
        for (int row = 0; row < size; row++) {
            int from = row * side / size * side;
            for (int x = 0; x < size; x++) {
                int brightness = y[from + x * side / size] & 255;
                pixels[row * size + x] = 0xff000000 | brightness * 0x010101;
            }
        }
    }

    static int rotation(int sensor, int displayQuarter, boolean front) {
        int sign = front ? 1 : -1;
        int degrees = (sensor - displayQuarter * 90 * sign + 360) % 360;
        return front ? -degrees : degrees;
    }
}
