package studio.mousedraw.rust;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.io.File;
import java.io.IOException;
import java.security.GeneralSecurityException;
import java.security.Key;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** JNI calls from a serialized worker. No reference to the Activity or its data. */
final class DeviceVault {
    private static final String PROVIDER = "AndroidKeyStore";
    private static final String ALIAS = "studio.mousedraw.rust.novelai.v1";
    private static final int NOVEL_AI = 1;

    static String directory(Context application) {
        try {
            File root = application.getNoBackupFilesDir();
            return root == null ? "" : new File(root, "credential-v1").getAbsolutePath();
        } catch (RuntimeException unavailable) {
            return "";
        }
    }

    private static KeyStore store() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance(PROVIDER);
        store.load(null);
        return store;
    }

    private static SecretKey key(boolean create) throws GeneralSecurityException, IOException {
        KeyStore store = store();
        if (store.containsAlias(ALIAS)) {
            Key current = store.getKey(ALIAS, null);
            if (current instanceof SecretKey key) return key;
            throw new GeneralSecurityException();
        }
        if (!create) throw new GeneralSecurityException();
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER);
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(256)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setRandomizedEncryptionRequired(true)
                .build());
        return generator.generateKey();
    }

    byte[] seal(int slot, byte[] value) {
        try {
            return slot == NOVEL_AI ? VaultPacket.seal(key(true), value) : null;
        } catch (GeneralSecurityException | IOException | RuntimeException unavailable) {
            return null;
        } finally {
            Arrays.fill(value, (byte) 0);
        }
    }

    byte[] unseal(int slot, byte[] packet) {
        try {
            return slot == NOVEL_AI ? VaultPacket.unseal(key(false), packet) : null;
        } catch (GeneralSecurityException | IOException | RuntimeException unavailable) {
            return null;
        } finally {
            Arrays.fill(packet, (byte) 0);
        }
    }

    boolean forget(int slot) {
        if (slot != NOVEL_AI) return false;
        try {
            KeyStore store = store();
            if (store.containsAlias(ALIAS)) store.deleteEntry(ALIAS);
            return !store.containsAlias(ALIAS);
        } catch (GeneralSecurityException | IOException | RuntimeException unavailable) {
            return false;
        }
    }
}
