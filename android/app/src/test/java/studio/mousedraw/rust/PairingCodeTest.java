package studio.mousedraw.rust;

import static org.junit.Assert.*;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.WriterException;
import com.google.zxing.common.BitMatrix;
import com.google.zxing.qrcode.QRCodeWriter;
import java.nio.ByteBuffer;
import org.junit.Test;

/** Entirely synthetic frames. No Android camera, network, clipboard or real invitations. */
public final class PairingCodeTest {
    private static final int SIZE = 384;
    private static final String KEY = "A".repeat(43);

    private static String invitation(String endpoint) {
        return "mdraw-lan-v1|" + endpoint + "|" + KEY;
    }

    private static byte[] frame(String contents, boolean reverse, boolean rotate) throws WriterException {
        BitMatrix qr = new QRCodeWriter().encode(contents, BarcodeFormat.QR_CODE, SIZE, SIZE);
        byte[] y = new byte[SIZE * SIZE];
        for (int row = 0; row < SIZE; row++) {
            for (int col = 0; col < SIZE; col++) {
                boolean dark = qr.get(col, row) != reverse;
                int pos = rotate ? col * SIZE + (SIZE - row - 1) : row * SIZE + col;
                y[pos] = (byte) (dark ? 16 : 235);
            }
        }
        return y;
    }

    @Test public void readsDesktopInvitationInDifferentOrientationsAndContrast() throws WriterException {
        PairingCode decoder = new PairingCode();
        String a = invitation("192.168.4.1:4785");
        String b = invitation("[fd12::9]:10000");
        assertEquals(a, decoder.read(frame(a, false, false), SIZE, false));
        assertEquals(b, decoder.read(frame(b, false, true), SIZE, false));
        assertEquals(a, decoder.read(frame(a, true, true), SIZE, true));
    }

    @Test public void ignoresUnrelatedOrUnusableQrAndKeepsScanning() throws WriterException {
        PairingCode decoder = new PairingCode();
        assertNull(decoder.read(frame("https://example.org/", false, false), SIZE, false));
        assertNull(decoder.read(new byte[SIZE * SIZE], SIZE, false));
        assertNull(decoder.read(frame(invitation("192.0.2.1:1234"), false, false), SIZE, false));
        assertNull(decoder.read(new byte[2], SIZE, true));
        String valid = invitation("10.0.0.1:1234");
        assertEquals(valid, decoder.read(frame(valid, false, false), SIZE, false));
    }

    @Test public void restrictsEndpointsToLocalNumericAddresses() {
        for (String target : new String[]{"10.1.2.3:1", "127.0.0.1:50", "172.16.1.2:55",
                "172.31.255.1:65535", "169.254.10.20:88", "[fe80::a]:10", "[::1]:50",
                "[fc00:1:2:3:4:5:6:7]:80", "[febf::]:70"}) {
            assertTrue(target, PairingCode.accepts(invitation(target)));
        }
        for (String target : new String[]{"host.local:2", "10.01.1.1:22", "10.0.300.2:80",
                "127.0.0.1:0", "172.15.1.2:70", "172.32.1.2:54", "10.0.0.2:65536",
                "[::]:5", "[2001:db8::1]:50", "[fe80::1%9]:10", "[fc00:::1]:70",
                "[fc00:1:2:3:4:5:6]:80", "[fc00:1::2::3]:80", "[fd12::10000]:80",
                "[fc00:1:2:3:4:5:6:7::]:80", "[::ffff:10.0.0.1]:50"}) {
            assertFalse(target, PairingCode.accepts(invitation(target)));
        }
    }

    @Test public void refusesExtraFieldsAndInvalidBase64LengthOrPadding() {
        String valid = invitation("[::1]:1234");
        String shortKey = valid.substring(0, valid.length() - 1);
        assertFalse(PairingCode.accepts(null));
        assertFalse(PairingCode.accepts(shortKey));
        assertFalse(PairingCode.accepts(shortKey + "B"));
        assertFalse(PairingCode.accepts(shortKey + "="));
        assertFalse(PairingCode.accepts(valid + "|file"));
        assertFalse(PairingCode.accepts(valid + "\n"));
        assertFalse(PairingCode.accepts(" ".repeat(200) + valid));
        assertTrue(PairingCode.accepts(shortKey + "8"));
    }

    @Test public void copiesCenterSquareWithoutMutatingSourceOrReadingPadding() {
        ByteBuffer plane = ByteBuffer.wrap(new byte[]{99, 1, 2, 3, 4, 99, 99, 5, 6, 7, 8});
        plane.position(1);
        byte[] out = new byte[4];
        assertTrue(PairingCode.copyY(plane.asReadOnlyBuffer(), 4, 2, 6, 1, out));
        assertArrayEquals(new byte[]{2, 3, 6, 7}, out);
        assertEquals(1, plane.position());
        ByteBuffer padded = ByteBuffer.wrap(new byte[]{
                1, 0, 2, 0, 0, 3, 0, 4, 0, 0, 5, 0, 6, 0, 0, 7, 0, 8
        });
        assertTrue(PairingCode.copyY(padded, 2, 4, 5, 2, out));
        assertArrayEquals(new byte[]{3, 4, 5, 6}, out);
        assertEquals(0, padded.position());
    }

    @Test public void rejectsIncompleteFramesAndStrideOverflow() {
        ByteBuffer shortRow = ByteBuffer.allocate(3);
        byte[] out = new byte[4];
        assertFalse(PairingCode.copyY(shortRow, 2, 2, 2, 1, out));
        assertFalse(PairingCode.copyY(shortRow, 2, 2, Integer.MAX_VALUE, 1, out));
        assertFalse(PairingCode.copyY(shortRow, 2, 2, 1, Integer.MAX_VALUE, out));
        assertFalse(PairingCode.copyY(shortRow, 2, 2, 0, 1, out));
        assertFalse(PairingCode.copyY(shortRow, Integer.MAX_VALUE, 2, 2, 1, out));
        assertFalse(PairingCode.copyY(shortRow, 2, 2, 2, 1, new byte[3]));
    }

    @Test public void rendersGrayOnlyWithCorrectSensorRotation() {
        int[] pixels = new int[4];
        PairingCode.preview(new byte[]{0, 64, -128, -1}, 2, pixels, 2);
        assertArrayEquals(new int[]{0xff000000, 0xff404040, 0xff808080, 0xffffffff}, pixels);
        assertEquals(90, PairingCode.rotation(90, 0, false));
        assertEquals(0, PairingCode.rotation(90, 3, false));
        assertEquals(-270, PairingCode.rotation(270, 0, true));
        assertEquals(-180, PairingCode.rotation(270, 1, true));
    }
}
