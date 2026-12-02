// The system's password picker for rf-services (Services::pick_password,
// crates/rf-services/src/backend/android.rs): the Credential Manager shows
// the saved passwords of the app's associated websites (Digital Asset
// Links, see docs/guide/credentials.md) and the user picks one.
//
// - With androidx.credentials in the APK (scripts/build_android.sh --jar)
//   it goes through that library, found by reflection, so this file
//   compiles without it. The library also reaches Google Play services'
//   picker on Android 13 and older (that needs its credentials-play-
//   services-auth part and its manifest entries).
// - Else, on Android 14 and later, the platform's own CredentialManager.
// - Else it is not available, and the answer says why.
//
// The answer: ok with the account and the password; ok with nothing when
// the user cancelled or there is no saved password; or not ok with why.
package com.renderfi;

import android.app.Activity;
import android.content.Context;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.OutcomeReceiver;
import java.lang.reflect.Proxy;
import java.util.Collections;
import java.util.concurrent.Executor;

final class Passwords {
    interface Answer {
        void done(boolean ok, String[] values);
    }

    // the type and the data keys of a password credential (the same in the
    // platform and in androidx)
    private static final String TYPE = "android.credentials.TYPE_PASSWORD_CREDENTIAL";
    private static final String ID = "androidx.credentials.BUNDLE_KEY_ID";
    private static final String PASSWORD = "androidx.credentials.BUNDLE_KEY_PASSWORD";

    private Passwords() {}

    /** True when a picker can be shown. */
    static boolean available() {
        return Build.VERSION.SDK_INT >= 34 || androidxClass() != null;
    }

    /** Shows the picker; `answer` runs once, on the main thread. Call it on
     *  the main thread. */
    static void pick(Activity a, Answer answer) {
        Executor main = a.getMainExecutor();
        try {
            if (androidxClass() != null) {
                withAndroidx(a, main, answer);
            } else if (Build.VERSION.SDK_INT >= 34) {
                withPlatform(a, main, answer);
            } else {
                answer.done(false, new String[] { "the password picker needs Android 14, or androidx.credentials in the app (docs/guide/credentials.md)" });
            }
        } catch (Throwable t) {
            answer.done(false, new String[] { "the password picker failed: " + t });
        }
    }

    private static Class<?> androidxClass() {
        try {
            return Class.forName("androidx.credentials.CredentialManager");
        } catch (Throwable t) {
            return null;
        }
    }

    private static void withPlatform(Activity a, Executor main, final Answer answer) {
        android.credentials.CredentialManager cm = a.getSystemService(android.credentials.CredentialManager.class);
        if (cm == null) {
            answer.done(false, new String[] { "this phone has no Credential Manager" });
            return;
        }
        Bundle data = new Bundle();
        android.credentials.CredentialOption option = new android.credentials.CredentialOption.Builder(TYPE, data, data).build();
        android.credentials.GetCredentialRequest request = new android.credentials.GetCredentialRequest.Builder(new Bundle()).addCredentialOption(option).build();
        cm.getCredential(a, request, new CancellationSignal(), main,
            new OutcomeReceiver<android.credentials.GetCredentialResponse, android.credentials.GetCredentialException>() {
                @Override
                public void onResult(android.credentials.GetCredentialResponse r) {
                    android.credentials.Credential c = r.getCredential();
                    if (c == null || !TYPE.equals(c.getType())) {
                        answer.done(false, new String[] { "the system gave no password" });
                        return;
                    }
                    Bundle b = c.getData();
                    answer.done(true, new String[] { b.getString(ID, ""), b.getString(PASSWORD, "") });
                }

                @Override
                public void onError(android.credentials.GetCredentialException e) {
                    String t = e.getType();
                    if (android.credentials.GetCredentialException.TYPE_USER_CANCELED.equals(t) || android.credentials.GetCredentialException.TYPE_NO_CREDENTIAL.equals(t)) {
                        answer.done(true, new String[0]);
                    } else {
                        answer.done(false, new String[] { "the password picker failed: " + t + ": " + e.getMessage() });
                    }
                }
            });
    }

    /** androidx.credentials by reflection: CredentialManager.create(context)
     *  .getCredentialAsync(context, new GetCredentialRequest(List.of(new
     *  GetPasswordOption())), signal, executor, callback). */
    private static void withAndroidx(Activity a, Executor main, final Answer answer) throws Exception {
        Class<?> cmClass = Class.forName("androidx.credentials.CredentialManager");
        Object cm = cmClass.getMethod("create", Context.class).invoke(null, a);
        Object option = Class.forName("androidx.credentials.GetPasswordOption").getConstructor().newInstance();
        Class<?> requestClass = Class.forName("androidx.credentials.GetCredentialRequest");
        Object request = requestClass.getConstructor(java.util.List.class).newInstance(Collections.singletonList(option));
        final Class<?> passwordClass = Class.forName("androidx.credentials.PasswordCredential");
        Class<?> callbackClass = Class.forName("androidx.credentials.CredentialManagerCallback");
        Object callback = Proxy.newProxyInstance(callbackClass.getClassLoader(), new Class<?>[] { callbackClass }, (proxy, m, args) -> {
            switch (m.getName()) {
                case "onResult": {
                    Object c = args[0].getClass().getMethod("getCredential").invoke(args[0]);
                    if (!passwordClass.isInstance(c)) {
                        answer.done(false, new String[] { "the system gave no password" });
                    } else {
                        String id = (String) passwordClass.getMethod("getId").invoke(c);
                        String password = (String) passwordClass.getMethod("getPassword").invoke(c);
                        answer.done(true, new String[] { id, password });
                    }
                    return null;
                }
                case "onError": {
                    String name = args[0].getClass().getSimpleName();
                    if (name.equals("GetCredentialCancellationException") || name.equals("NoCredentialException")) {
                        answer.done(true, new String[0]);
                    } else {
                        answer.done(false, new String[] { "the password picker failed: " + args[0] });
                    }
                    return null;
                }
                case "hashCode":
                    return System.identityHashCode(proxy);
                case "equals":
                    return proxy == args[0];
                case "toString":
                    return "renderfi password callback";
                default:
                    return null;
            }
        });
        cmClass.getMethod("getCredentialAsync", Context.class, requestClass, CancellationSignal.class, Executor.class, callbackClass)
            .invoke(cm, a, request, new CancellationSignal(), main, callback);
    }
}
