// Seals and opens the secrets of rf-services' credentials
// (crates/rf-services/src/backend/android_secrets.rs) with one AES-256 key
// of the Android Keystore. The key is made at the first use and never
// leaves the keystore; native code keeps the sealed bytes in files of the
// app's private folder. A sealed secret is the IV (12 bytes) and then the
// AES-GCM output (the text and a 16 byte tag). The additional data (the
// service and the account) must match when it is opened.
//
// Native code calls the static methods from any thread (rf-jni); an error
// is a Java exception, whose text native code reports.
package com.renderfi;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import java.security.Key;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

public final class Secrets {
    private static final String STORE = "AndroidKeyStore";
    private static final String ALIAS = "renderfi.secrets";
    private static final int IV = 12;

    private Secrets() {}

    private static synchronized SecretKey key() throws Exception {
        KeyStore ks = KeyStore.getInstance(STORE);
        ks.load(null);
        Key k = ks.getKey(ALIAS, null);
        if (k instanceof SecretKey) return (SecretKey) k;
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE);
        g.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build());
        return g.generateKey();
    }

    /** The IV and the sealed `data`. The keystore picks the IV. */
    public static byte[] seal(byte[] data, byte[] aad) throws Exception {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, key());
        c.updateAAD(aad);
        byte[] sealed = c.doFinal(data);
        byte[] iv = c.getIV();
        if (iv.length != IV) throw new IllegalStateException("the keystore gave an IV of " + iv.length + " bytes");
        byte[] out = new byte[IV + sealed.length];
        System.arraycopy(iv, 0, out, 0, IV);
        System.arraycopy(sealed, 0, out, IV, sealed.length);
        return out;
    }

    /** The data of a sealed secret. An exception when it was changed, has
     *  other additional data, or was sealed with another key (a backup
     *  from another phone). */
    public static byte[] open(byte[] sealed, byte[] aad) throws Exception {
        if (sealed.length < IV + 16) throw new IllegalArgumentException("the sealed secret is too short");
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, sealed, 0, IV));
        c.updateAAD(aad);
        return c.doFinal(sealed, IV, sealed.length - IV);
    }
}
