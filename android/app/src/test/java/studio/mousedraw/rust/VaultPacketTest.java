package studio.mousedraw.rust;

import org.junit.Test;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.Arrays;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import static org.junit.Assert.*;

/** Pure JVM verification of the same packet codec. No Android alias or live service. */
public final class VaultPacketTest {
    private static SecretKey synthetic() throws GeneralSecurityException {
        KeyGenerator provider = KeyGenerator.getInstance("AES");
        provider.init(256);
        return provider.generateKey();
    }

    @Test public void roundTripUsesNewProviderIvForEveryExplicitSave() throws Exception {
        SecretKey key = synthetic();
        byte[] data = "synthetic-input".getBytes(StandardCharsets.US_ASCII);
        byte[] a = VaultPacket.seal(key, data);
        byte[] b = VaultPacket.seal(key, data);
        assertFalse(Arrays.equals(a, b));
        assertArrayEquals(data, VaultPacket.unseal(key, a));
        assertArrayEquals(data, VaultPacket.unseal(key, b));
    }

    @Test public void invalidRecordsNeverBecomeUsableCredentials() throws Exception {
        SecretKey key = synthetic();
        byte[] packet = VaultPacket.seal(key, new byte[81]);
        SecretKey other = synthetic();
        assertThrows(GeneralSecurityException.class, () -> VaultPacket.unseal(other, packet));
        for (int index : new int[] {0, 1, 14, packet.length - 1}) {
            byte[] damaged = packet.clone();
            damaged[index] ^= 1;
            assertThrows(GeneralSecurityException.class, () -> VaultPacket.unseal(key, damaged));
        }
        assertThrows(GeneralSecurityException.class, () -> VaultPacket.unseal(key, new byte[0]));
        assertThrows(GeneralSecurityException.class, () -> VaultPacket.unseal(key, new byte[65536]));
        assertThrows(GeneralSecurityException.class, () -> VaultPacket.seal(key, new byte[16385]));
    }
}
