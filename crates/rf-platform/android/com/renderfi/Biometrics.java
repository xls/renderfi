// Secrets behind biometry for rf-services (Services::biometric,
// crates/rf-services/src/backend/android_secrets.rs). Android 11 (API 30)
// or later.
//
// Each secret has a key pair of its own in the Android Keystore (RSA 2048,
// OAEP). Only BiometricPrompt with strong biometry unlocks the private key,
// once per use, and the keystore makes it invalid when the user enrolls
// another face or finger. The public key needs no prompt, so sealing shows
// none: a new AES-256 key seals the secret (AES-GCM, with the service and
// the account as additional data), and the public key seals the AES key.
// A sealed secret: the length of the sealed AES key (2 bytes, big end
// first), the sealed AES key, the IV (12 bytes), the AES-GCM output.
//
// Native code calls the static methods from any thread (rf-jni); an error
// is a Java exception, whose text native code reports. open runs on the
// main thread (the activity's biometricOpen).
package com.renderfi;

import android.app.Activity;
import android.content.Context;
import android.content.pm.PackageManager;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.CancellationSignal;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyPermanentlyInvalidatedException;
import android.security.keystore.KeyProperties;
import java.security.Key;
import java.security.KeyFactory;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.PublicKey;
import java.security.cert.Certificate;
import java.security.spec.MGF1ParameterSpec;
import java.security.spec.X509EncodedKeySpec;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.OAEPParameterSpec;
import javax.crypto.spec.PSource;
import javax.crypto.spec.SecretKeySpec;

public final class Biometrics {
    interface Answer {
        void done(boolean ok, String[] values);
    }

    private static final String STORE = "AndroidKeyStore";
    private static final String RSA = "RSA/ECB/OAEPWithSHA-256AndMGF1Padding";
    // the keystore does MGF1 with SHA-1 only (before Android 14)
    private static final OAEPParameterSpec OAEP = new OAEPParameterSpec("SHA-256", "MGF1", MGF1ParameterSpec.SHA1, PSource.PSpecified.DEFAULT);
    private static final int IV = 12;

    private Biometrics() {}

    /** The strong biometry of the device, in the numbers of rf-services'
     *  Biometry: 0 none (or none enrolled, or before Android 11), 4
     *  fingerprint, 5 face, 6 iris, 7 more than one kind. Never prompts. */
    static int biometry(Context c) {
        if (Build.VERSION.SDK_INT < 30) return 0;
        BiometricManager m = c.getSystemService(BiometricManager.class);
        if (m == null || m.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) != BiometricManager.BIOMETRIC_SUCCESS) return 0;
        PackageManager pm = c.getPackageManager();
        boolean finger = pm.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT);
        boolean face = pm.hasSystemFeature(PackageManager.FEATURE_FACE);
        boolean iris = pm.hasSystemFeature(PackageManager.FEATURE_IRIS);
        int kinds = (finger ? 1 : 0) + (face ? 1 : 0) + (iris ? 1 : 0);
        if (kinds != 1) return 7;
        return finger ? 4 : face ? 5 : 6;
    }

    private static KeyStore keyStore() throws Exception {
        KeyStore ks = KeyStore.getInstance(STORE);
        ks.load(null);
        return ks;
    }

    /** A cipher that opens with the private key of `alias`; the prompt
     *  unlocks it. A KeyPermanentlyInvalidatedException when the user
     *  enrolled another face or finger; null when there is no key. */
    private static Cipher opener(KeyStore ks, String alias) throws Exception {
        Key k = ks.getKey(alias, null);
        if (!(k instanceof PrivateKey)) return null;
        Cipher c = Cipher.getInstance(RSA);
        c.init(Cipher.DECRYPT_MODE, k, OAEP);
        return c;
    }

    /** True when the key of `alias` is there and still valid. Never
     *  prompts. */
    public static boolean usable(String alias) {
        try {
            return opener(keyStore(), alias) != null;
        } catch (Exception e) {
            return false;
        }
    }

    /** Removes the key of `alias`. */
    public static void forget(String alias) throws Exception {
        KeyStore ks = keyStore();
        if (ks.containsAlias(alias)) ks.deleteEntry(alias);
    }

    /** The public key of `alias`, made when it is missing or invalid. */
    private static PublicKey publicKey(String alias) throws Exception {
        if (Build.VERSION.SDK_INT < 30) throw new IllegalStateException("secrets behind biometry need Android 11");
        KeyStore ks = keyStore();
        if (!usable(alias)) {
            if (ks.containsAlias(alias)) ks.deleteEntry(alias);
            KeyPairGenerator g = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_RSA, STORE);
            g.initialize(new KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(2048)
                .setDigests(KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA1)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_RSA_OAEP)
                .setUserAuthenticationRequired(true)
                .setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
                .setInvalidatedByBiometricEnrollment(true)
                .build());
            g.generateKeyPair();
        }
        Certificate cert = ks.getCertificate(alias);
        // a copy outside the keystore: encrypting with the public key then
        // needs no prompt
        return KeyFactory.getInstance("RSA").generatePublic(new X509EncodedKeySpec(cert.getPublicKey().getEncoded()));
    }

    /** Seals `data` for `alias` (see the top). No prompt. */
    public static byte[] seal(String alias, byte[] data, byte[] aad) throws Exception {
        PublicKey pub = publicKey(alias);
        KeyGenerator kg = KeyGenerator.getInstance("AES");
        kg.init(256);
        SecretKey aes = kg.generateKey();
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, aes);
        c.updateAAD(aad);
        byte[] body = c.doFinal(data);
        byte[] iv = c.getIV();
        if (iv.length != IV) throw new IllegalStateException("the cipher gave an IV of " + iv.length + " bytes");
        Cipher r = Cipher.getInstance(RSA);
        r.init(Cipher.ENCRYPT_MODE, pub, OAEP);
        byte[] key = aes.getEncoded();
        byte[] wrapped = r.doFinal(key);
        Arrays.fill(key, (byte) 0);
        byte[] out = new byte[2 + wrapped.length + IV + body.length];
        out[0] = (byte) (wrapped.length >> 8);
        out[1] = (byte) wrapped.length;
        System.arraycopy(wrapped, 0, out, 2, wrapped.length);
        System.arraycopy(iv, 0, out, 2 + wrapped.length, IV);
        System.arraycopy(body, 0, out, 2 + wrapped.length + IV, body.length);
        return out;
    }

    /** Shows BiometricPrompt with `reason`, then opens `sealed`. `answer`
     *  runs once, on the main thread: ok with "secret" and the bytes as hex,
     *  ok with "cancelled", ok with "missing" (no key, or the key was made
     *  invalid: it is removed), or not ok with why. Call it on the main
     *  thread. */
    static void open(Activity a, String alias, byte[] sealed, byte[] aad, String reason, Answer answer) {
        final boolean[] done = { false };
        final Answer once = (ok, values) -> {
            if (!done[0]) {
                done[0] = true;
                answer.done(ok, values);
            }
        };
        if (Build.VERSION.SDK_INT < 30) {
            once.done(false, new String[] { "secrets behind biometry need Android 11" });
            return;
        }
        final Cipher rsa;
        final int n = sealed.length >= 2 ? ((sealed[0] & 0xff) << 8) | (sealed[1] & 0xff) : -1;
        if (n < 0 || sealed.length < 2 + n + IV + 16) {
            once.done(false, new String[] { "the sealed secret is too short" });
            return;
        }
        try {
            rsa = opener(keyStore(), alias);
        } catch (KeyPermanentlyInvalidatedException e) {
            try {
                forget(alias);
            } catch (Exception ignored) {
            }
            once.done(true, new String[] { "missing" });
            return;
        } catch (Exception e) {
            once.done(false, new String[] { "cannot use the biometric key: " + e });
            return;
        }
        if (rsa == null) {
            once.done(true, new String[] { "missing" });
            return;
        }
        CharSequence title = a.getApplicationInfo().loadLabel(a.getPackageManager());
        BiometricPrompt prompt = new BiometricPrompt.Builder(a)
            .setTitle(title)
            .setSubtitle(reason)
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            .setNegativeButton(a.getString(android.R.string.cancel), a.getMainExecutor(), (dialog, which) -> once.done(true, new String[] { "cancelled" }))
            .build();
        prompt.authenticate(new BiometricPrompt.CryptoObject(rsa), new CancellationSignal(), a.getMainExecutor(), new BiometricPrompt.AuthenticationCallback() {
            @Override
            public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult r) {
                byte[] key = null;
                byte[] data = null;
                try {
                    key = r.getCryptoObject().getCipher().doFinal(sealed, 2, n);
                    Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
                    c.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"), new GCMParameterSpec(128, sealed, 2 + n, IV));
                    c.updateAAD(aad);
                    data = c.doFinal(sealed, 2 + n + IV, sealed.length - 2 - n - IV);
                    once.done(true, new String[] { "secret", hex(data) });
                } catch (Exception e) {
                    once.done(false, new String[] { "cannot open the secret: " + e });
                } finally {
                    if (key != null) Arrays.fill(key, (byte) 0);
                    if (data != null) Arrays.fill(data, (byte) 0);
                }
            }

            @Override
            public void onAuthenticationError(int code, CharSequence text) {
                if (code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                        || code == 13 /* BIOMETRIC_ERROR_NEGATIVE_BUTTON */) {
                    once.done(true, new String[] { "cancelled" });
                } else {
                    once.done(false, new String[] { "the biometric check failed: " + text + " (" + code + ")" });
                }
            }

            // one try did not match: the prompt stays and says so
            @Override
            public void onAuthenticationFailed() {}
        });
    }

    private static String hex(byte[] b) {
        char[] digits = "0123456789abcdef".toCharArray();
        char[] out = new char[b.length * 2];
        for (int i = 0; i < b.length; i++) {
            out[2 * i] = digits[(b[i] >> 4) & 15];
            out[2 * i + 1] = digits[b[i] & 15];
        }
        return new String(out);
    }
}
