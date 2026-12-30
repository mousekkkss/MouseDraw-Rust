package studio.mousedraw.rust;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import javax.crypto.Cipher;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Framing of the platform AES/GCM result. Plaintext never enters Java strings. */
final class VaultPacket {
    private static final int NONCE_BYTES = 12;
    private static final int TAG_BITS = 128;
    private static final int PREFIX = 1 + NONCE_BYTES;
    private static final byte VERSION = 1;
    private static final byte[] PURPOSE =
            "MouseDraw-Rust/credential/novelai/v1".getBytes(StandardCharsets.US_ASCII);

    private VaultPacket() { }

    static byte[] seal(SecretKey key, byte[] value) throws GeneralSecurityException {
        if (value.length == 0 || value.length > 16384) throw new GeneralSecurityException();
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        // The Keystore provider creates a fresh randomized IV at every init.
        cipher.init(Cipher.ENCRYPT_MODE, key);
        byte[] iv = cipher.getIV();
        if (iv == null || iv.length != NONCE_BYTES) throw new GeneralSecurityException();
        cipher.updateAAD(PURPOSE);
        byte[] payload = cipher.doFinal(value);
        byte[] packet = new byte[PREFIX + payload.length];
        packet[0] = VERSION;
        System.arraycopy(iv, 0, packet, 1, iv.length);
        System.arraycopy(payload, 0, packet, PREFIX, payload.length);
        return packet;
    }

    static byte[] unseal(SecretKey key, byte[] packet) throws GeneralSecurityException {
        if (packet.length <= PREFIX + TAG_BITS / 8 || packet.length > PREFIX + 16384 + TAG_BITS / 8
                || packet[0] != VERSION) throw new GeneralSecurityException();
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(TAG_BITS, packet, 1, NONCE_BYTES));
        cipher.updateAAD(PURPOSE);
        return cipher.doFinal(packet, PREFIX, packet.length - PREFIX);
    }
}
