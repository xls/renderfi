// The Android activity of a renderfi app: the NDK's NativeActivity, plus
// what native code cannot do on Android. scripts/build_android.sh compiles
// this file into every APK (javac and d8; no Gradle).
//
// The app's code is native (rf-platform runs its main). Native code calls
// the public methods here through JNI (crates/rf-jni); they post to the
// UI thread where Android needs it. Answers go back through the native
// methods at the end, which rf-platform and rf-jni register at start.
//
// - the window's insets: the system bars, the camera cutout, the keyboard
// - the keyboard on the screen: a hidden text view with an
//   InputConnection, set up from the focused field's hints
// - autofill: the fields of the form the user is in are the virtual
//   children of that view, so the autofill service (Google, a password
//   manager) fills them in and offers to save them
// - immersive mode: the system's bars hidden (Window::set_fullscreen)
// - haptics, the clipboard
// - the services of rf-services (crates/rf-services/src/backend/android.rs):
//   picking files (the system's document picker; the chosen files are
//   copied into the app's cache and their paths are the answer), opening
//   links and files, sharing, notifications. Files leave the app as
//   content:// URLs of the provider in Files.java. The system's password
//   picker is in Passwords.java; the sealing of stored secrets in
//   Secrets.java.
package com.renderfi;

import android.app.NativeActivity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Insets;
import android.graphics.Rect;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.util.SparseArray;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewStructure;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.view.autofill.AutofillManager;
import android.view.autofill.AutofillValue;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.HashMap;

public class RenderfiActivity extends NativeActivity {
    private TextInput input;
    // the focused field's hints (Window::set_text_input)
    private int keyboard, enter, capitalize;
    private boolean autocorrect, secure, multiline;
    // the fields the autofill service may fill in (Window::set_autofill):
    // seven numbers per field (FILL_NUMBERS), its hint and its text
    private int[] fillNumbers = new int[0];
    private String[] fillHints = new String[0];
    private String[] fillTexts = new String[0];
    private static final int FILL_NUMBERS = 7;
    // the requests of the document picker: Android's request code -> ours
    private final HashMap<Integer, Long> picks = new HashMap<>();
    private int nextCode = 1000;
    // the system's bars are hidden (setImmersive)
    private boolean immersive;
    // the timer of the haptics with a delay (haptic): the UI thread's
    // queue, which does not wait for a frame to be drawn
    private final Handler haptics = new Handler(Looper.getMainLooper());
    // this run of the process: a click on a notification of an earlier
    // run (its request numbers are of that run) is not passed on
    private static final long RUN = new java.util.Random().nextLong();
    // the copies of picked files of earlier runs were deleted
    private static boolean cleaned;
    // notifications that wait for the user's permission (Android 13+)
    private final ArrayList<Object[]> waitingNotes = new ArrayList<>();
    private boolean askedNotifications;
    private static final int NOTIFY_PERMISSION = 999;
    private static final String CHANNEL = "renderfi";
    private static final String NOTIFICATION_CLICK = "com.renderfi.NOTIFICATION";

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        input = new TextInput(this);
        ViewGroup root = (ViewGroup) getWindow().getDecorView();
        // as large as the window (it draws nothing, and touches go to
        // native code): the boxes of its virtual children for autofill
        // are places in it
        root.addView(input, new ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        // the bars, the cutout and the keyboard: the safe area and the
        // keyboard's box of the app
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsets.Type.ime());
            nativeInsets(bars.top, bars.right, bars.bottom, bars.left, ime.bottom);
            return v.onApplyWindowInsets(insets);
        });
        // the keyboard's slide: its time, before the insets of its end come
        // (the app scrolls the focused field above it with the same time)
        root.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            @Override
            public void onPrepare(WindowInsetsAnimation animation) {
                if ((animation.getTypeMask() & WindowInsets.Type.ime()) != 0) nativeKeyboardSlide((int) animation.getDurationMillis());
            }

            @Override
            public WindowInsets onProgress(WindowInsets insets, java.util.List<WindowInsetsAnimation> running) {
                return insets;
            }
        });
        // the copies of picked files of earlier runs: request numbers start
        // at 1 again in each run. Once per process (a new activity in the
        // same process keeps its numbers and files).
        if (!cleaned) {
            cleaned = true;
            // moved away at once, deleted on a thread (also what an
            // earlier deletion left)
            File cache = getCacheDir();
            new File(cache, "picked").renameTo(new File(cache, "picked-old-" + System.nanoTime()));
            new Thread(() -> {
                File[] all = cache.listFiles();
                if (all != null) for (File f : all) if (f.getName().startsWith("picked-old-")) deleteAll(f);
            }).start();
        }
    }

    private static void deleteAll(File f) {
        File[] children = f.listFiles();
        if (children != null) for (File c : children) deleteAll(c);
        f.delete();
    }

    // --- the window's size ---

    /** The surface's new size comes here first (a turn of the device),
     *  before NativeActivity tells native code it changed: native code
     *  draws the frame Android waits for at the right size. (The window's
     *  own size query gives the size of the swapchain's buffers.) */
    @Override
    public void surfaceChanged(android.view.SurfaceHolder holder, int format, int width, int height) {
        nativeSurfaceSize(width, height);
        super.surfaceChanged(holder, format, width, height);
    }

    // --- immersive mode ---

    /** Hides the status bar and the navigation bar, or shows them again.
     *  A swipe from the edge shows them for a moment. */
    public void setImmersive(boolean on) {
        runOnUiThread(() -> {
            immersive = on;
            applyImmersiveSoon();
        });
    }

    /** Now and once more a moment later: a request that comes before the
     *  window's first layout (or while focus changes) can be dropped by
     *  the system, and the bars then stay. */
    private void applyImmersiveSoon() {
        applyImmersive();
        getWindow().getDecorView().postDelayed(this::applyImmersive, 300);
    }

    private void applyImmersive() {
        WindowInsetsController c = getWindow().getInsetsController();
        if (c == null) return;
        if (immersive) {
            c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            c.hide(WindowInsets.Type.systemBars());
        } else {
            c.show(WindowInsets.Type.systemBars());
        }
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        // the system can show the bars again (a dialog, the app coming back)
        if (focused && immersive) applyImmersiveSoon();
    }

    // --- the keyboard on the screen ---

    /** Shows or hides the keyboard (a text field got or lost the focus). */
    public void showKeyboard(boolean show) {
        runOnUiThread(() -> {
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (show) {
                input.requestFocus();
                imm.restartInput(input);
                imm.showSoftInput(input, 0);
            } else {
                imm.hideSoftInputFromWindow(input.getWindowToken(), 0);
            }
        });
    }

    /** The focused field's hints: the kind of keyboard, the Enter key,
     *  capitals, corrections, a password, multi-line. The numbers are
     *  rf-util's Keyboard, EnterKey and Capitalize, in their order. */
    public void setHints(int keyboard, int enter, int capitalize, boolean autocorrect, boolean secure, boolean multiline) {
        runOnUiThread(() -> {
            this.keyboard = keyboard;
            this.enter = enter;
            this.capitalize = capitalize;
            this.autocorrect = autocorrect;
            this.secure = secure;
            this.multiline = multiline;
            if (input.hasFocus()) {
                ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE)).restartInput(input);
            }
        });
    }

    /** The input type of a field: the kind of keyboard (rf-util's
     *  Keyboard, in its order), a password, lines, corrections, capitals
     *  (rf-util's Capitalize, in its order). */
    private static int inputType(int keyboard, boolean secure, boolean multiline, boolean autocorrect, int capitalize) {
        int type;
        switch (keyboard) {
            case 2: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; break;
            case 3: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI; break;
            case 4: type = InputType.TYPE_CLASS_PHONE; break;
            case 5: type = InputType.TYPE_CLASS_NUMBER; break;
            case 6: type = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL | InputType.TYPE_NUMBER_FLAG_SIGNED; break;
            default: type = InputType.TYPE_CLASS_TEXT; // text and search
        }
        if ((type & InputType.TYPE_MASK_CLASS) == InputType.TYPE_CLASS_TEXT) {
            if (secure) type |= InputType.TYPE_TEXT_VARIATION_PASSWORD;
            if (multiline) type |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            if (autocorrect) type |= InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
            else type |= InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            switch (capitalize) {
                case 1: type |= InputType.TYPE_TEXT_FLAG_CAP_SENTENCES; break;
                case 2: type |= InputType.TYPE_TEXT_FLAG_CAP_WORDS; break;
                case 3: type |= InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS; break;
                default: break;
            }
        } else if (keyboard == 5 && secure) {
            type |= InputType.TYPE_NUMBER_VARIATION_PASSWORD;
        }
        return type;
    }

    // --- autofill ---

    /** The fields the autofill service may fill in now (none: empty
     *  arrays). numbers has seven per field: the id of the virtual child,
     *  its box in the window in pixels (left, top, right, bottom), the
     *  keyboard (as in setHints), and flags (1: a password, 2: multi-line,
     *  4: it has the focus, 8: read-only, the service reads its value and
     *  does not fill it in). hints and texts have one per field. Android
     *  reads them when it asks for the structure
     *  (TextInput.onProvideAutofillVirtualStructure). */
    public void setAutofillFields(int[] numbers, String[] hints, String[] texts) {
        if (numbers == null || hints == null || texts == null || numbers.length != hints.length * FILL_NUMBERS || texts.length != hints.length) return;
        runOnUiThread(() -> {
            fillNumbers = numbers;
            fillHints = hints;
            fillTexts = texts;
        });
    }

    /** One thing for the AutofillManager (rf-platform's AndroidCall, in
     *  its order): 0 the form was sent (commit: Android may offer to save
     *  the values), 1 the form is over (cancel), 2 the text of field id
     *  changed, 3 field id lost the focus, 4 field id has the focus, with
     *  its box in pixels (Android asks the service for values then). */
    public void autofillNote(int what, int id, String text, int left, int top, int right, int bottom) {
        runOnUiThread(() -> {
            AutofillManager m = getSystemService(AutofillManager.class);
            if (m == null || !m.isEnabled()) return;
            switch (what) {
                case 0: m.commit(); break;
                case 1: m.cancel(); break;
                case 2: m.notifyValueChanged(input, id, AutofillValue.forText(text == null ? "" : text)); break;
                case 3: m.notifyViewExited(input, id); break;
                default: m.notifyViewEntered(input, id, new Rect(left, top, right, bottom)); break;
            }
        });
    }

    /** A view that is never seen: the keyboard types into it, and its
     *  InputConnection hands the text to the app. The fields that autofill
     *  may fill in are its virtual children. */
    private class TextInput extends View {
        TextInput(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
            setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_YES);
        }

        /** The fields of setAutofillFields, for the autofill service. */
        @Override
        public void onProvideAutofillVirtualStructure(ViewStructure structure, int flags) {
            int n = fillHints.length;
            int first = structure.addChildCount(n);
            for (int i = 0; i < n; i++) {
                int o = i * FILL_NUMBERS;
                int left = fillNumbers[o + 1], top = fillNumbers[o + 2], right = fillNumbers[o + 3], bottom = fillNumbers[o + 4];
                int bits = fillNumbers[o + 6];
                boolean password = (bits & 1) != 0;
                boolean readOnly = (bits & 8) != 0;
                ViewStructure child = structure.newChild(first + i);
                child.setAutofillId(structure.getAutofillId(), fillNumbers[o]);
                child.setClassName("android.widget.EditText");
                child.setAutofillType(View.AUTOFILL_TYPE_TEXT);
                child.setAutofillHints(new String[] { fillHints[i] });
                child.setAutofillValue(AutofillValue.forText(fillTexts[i]));
                child.setInputType(inputType(fillNumbers[o + 5], password, (bits & 2) != 0, false, 0));
                child.setDataIsSensitive(password);
                child.setDimens(left, top, 0, 0, Math.max(right - left, 1), Math.max(bottom - top, 1));
                child.setVisibility(View.VISIBLE);
                // a read-only field (the user name next to a password):
                // its value is there to be saved, not to be changed
                child.setEnabled(!readOnly);
                child.setFocusable(!readOnly);
                child.setFocused((bits & 4) != 0);
            }
        }

        /** The service filled fields in: each text goes to the app. */
        @Override
        public void autofill(SparseArray<AutofillValue> values) {
            for (int i = 0; i < values.size(); i++) {
                AutofillValue v = values.valueAt(i);
                if (v != null && v.isText()) nativeAutofill(values.keyAt(i), v.getTextValue().toString());
            }
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo info) {
            if (keyboard == 1) info.imeOptions |= EditorInfo.IME_ACTION_SEARCH; // search
            info.inputType = inputType(keyboard, secure, multiline, autocorrect, capitalize);
            switch (enter) {
                case 2: info.imeOptions |= EditorInfo.IME_ACTION_DONE; break;
                case 3: info.imeOptions |= EditorInfo.IME_ACTION_GO; break;
                case 4: info.imeOptions |= EditorInfo.IME_ACTION_NEXT; break;
                case 5: info.imeOptions |= EditorInfo.IME_ACTION_PREVIOUS; break;
                case 6: info.imeOptions |= EditorInfo.IME_ACTION_SEARCH; break;
                case 7: info.imeOptions |= EditorInfo.IME_ACTION_SEND; break;
                default: if (!multiline && keyboard != 1) info.imeOptions |= EditorInfo.IME_ACTION_DONE; break;
            }
            info.imeOptions |= EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            return new Connection(this);
        }
    }

    /** The app ended the keyboard's composing text itself and kept it (the
     *  field lost the focus, the caret moved, the app set another text):
     *  the keyboard starts again, so it does not commit the word twice. */
    public void resetInput() {
        runOnUiThread(() -> {
            if (input.hasFocus()) {
                ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE)).restartInput(input);
            }
        });
    }

    /** Text from the keyboard: composing text is the pre-edit (renderfi
     *  makes it part of the field's text, as the web does), a commit is
     *  typed text in its place, the end of the composing keeps it, a
     *  delete is Backspace, the action key is Enter. */
    private class Connection extends BaseInputConnection {
        /** The keyboard has composing text. */
        private boolean composing;

        Connection(View v) {
            super(v, false);
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPosition) {
            composing = false;
            nativeText(text.toString());
            return true;
        }

        @Override
        public boolean setComposingText(CharSequence text, int newCursorPosition) {
            composing = text.length() > 0;
            nativePreedit(text.toString());
            return true;
        }

        @Override
        public boolean finishComposingText() {
            if (composing) {
                composing = false;
                nativeFinishComposing();
            }
            return true;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            for (int i = 0; i < before; i++) {
                nativeKey(KeyEvent.KEYCODE_DEL);
            }
            for (int i = 0; i < after; i++) {
                nativeKey(KeyEvent.KEYCODE_FORWARD_DEL);
            }
            return true;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent e) {
            if (e.getAction() == KeyEvent.ACTION_DOWN) {
                nativeKey(e.getKeyCode());
            }
            return true;
        }

        @Override
        public boolean performEditorAction(int action) {
            nativeKey(KeyEvent.KEYCODE_ENTER);
            return true;
        }
    }

    // --- haptics, the clipboard ---

    /** The display's rotation from its natural orientation in quarter
     *  turns (Surface.ROTATION_0 to ROTATION_270), for the device's tilt
     *  (the native side calls it). */
    @SuppressWarnings("deprecation")
    public int displayRotation() {
        return getWindowManager().getDefaultDisplay().getRotation();
    }

    /** A haptic (rf-platform's Haptic, in its order), after delayMs (0: now). */
    public boolean haptic(int kind, long delayMs) {
        final int c;
        switch (kind) {
            case 0: c = HapticFeedbackConstants.CLOCK_TICK; break;      // selection
            case 1: c = HapticFeedbackConstants.KEYBOARD_TAP; break;    // light
            case 2: c = HapticFeedbackConstants.VIRTUAL_KEY; break;     // medium
            case 3: c = HapticFeedbackConstants.LONG_PRESS; break;      // heavy
            case 4: c = HapticFeedbackConstants.KEYBOARD_TAP; break;    // soft
            case 5: c = HapticFeedbackConstants.CONTEXT_CLICK; break;   // rigid
            case 6: c = HapticFeedbackConstants.CONFIRM; break;         // success
            case 7: c = HapticFeedbackConstants.LONG_PRESS; break;      // warning
            default: c = HapticFeedbackConstants.REJECT; break;         // error
        }
        Runnable play = () -> getWindow().getDecorView().performHapticFeedback(c);
        if (delayMs <= 0) runOnUiThread(play);
        else haptics.postDelayed(play, delayMs);
        return true;
    }

    /** Puts text (and its HTML, may be null) on the clipboard. */
    public void setClipboard(String text, String html) {
        runOnUiThread(() -> {
            ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            ClipData clip = html != null ? ClipData.newHtmlText("renderfi", text, html) : ClipData.newPlainText("renderfi", text);
            cm.setPrimaryClip(clip);
        });
    }

    /** The clipboard's text, or null. */
    public String clipboardText() {
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return null;
        CharSequence t = clip.getItemAt(0).coerceToText(this);
        return t == null ? null : t.toString();
    }

    // --- the user's settings ---

    /** The user's languages and regional format: "en-US,de-DE|en-US". */
    public String localeTags() {
        android.os.LocaleList list = android.os.LocaleList.getDefault();
        java.util.Locale format = java.util.Locale.getDefault(java.util.Locale.Category.FORMAT);
        return list.toLanguageTags() + "|" + format.toLanguageTag();
    }

    /** The appearance beyond dark mode: { has an accent, the accent as
     *  0xAARRGGBB, reduced motion (animations off), more contrast }. */
    public int[] appearance() {
        int[] out = new int[4];
        if (android.os.Build.VERSION.SDK_INT >= 31) {
            // the colour the system picked from the wallpaper (Material You)
            out[0] = 1;
            out[1] = getColor(android.R.color.system_accent1_500);
        }
        float animations = android.provider.Settings.Global.getFloat(getContentResolver(), android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f);
        out[2] = animations == 0f ? 1 : 0;
        if (android.os.Build.VERSION.SDK_INT >= 34) {
            android.app.UiModeManager ui = (android.app.UiModeManager) getSystemService(Context.UI_MODE_SERVICE);
            out[3] = ui != null && ui.getContrast() > 0f ? 1 : 0;
        }
        return out;
    }

    // --- links, files, sharing (rf-services) ---

    /** Opens a link in the app the user chose for it. */
    public boolean openUrl(String url) {
        try {
            Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(i);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    /** Opens a file of the app in the app the user chose for its type,
     *  as a content:// URL with a read grant. Null, or why it failed. */
    public String openFile(String path) {
        File f = new File(path);
        if (f.isDirectory()) return "Android cannot open a folder of the app: " + path;
        if (!f.isFile()) return "no file " + path;
        Uri u = Files.uriFor(this, f);
        if (u == null) return "only files in the app's own folders can be opened: " + path;
        String type = Files.mimeType(f.getName());
        try {
            Intent i = new Intent(Intent.ACTION_VIEW);
            i.setDataAndType(u, type);
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(i);
            return null;
        } catch (Exception e) {
            return "no app opens " + path + " (" + type + ")";
        }
    }

    /** The system's password picker (Passwords.java). `request` comes back
     *  through nativeResult: the account and the password, nothing when
     *  the user cancelled, or why it failed. */
    public void pickPassword(final long request) {
        runOnUiThread(() -> Passwords.pick(this, (ok, values) -> nativeResult(request, ok, values)));
    }

    /** True when pickPassword can show a picker. */
    public boolean canPickPassword() {
        return Passwords.available();
    }

    /** The strong biometry of the device (Biometrics.java): 0 none, 4
     *  fingerprint, 5 face, 6 iris, 7 more than one kind. */
    public int biometry() {
        return Biometrics.biometry(this);
    }

    /** Opens a secret behind biometry with BiometricPrompt (Biometrics.java).
     *  `request` comes back through nativeResult: "secret" and the bytes as
     *  hex, "cancelled", "missing", or why it failed. */
    public void biometricOpen(final long request, final String alias, final byte[] sealed, final byte[] aad, final String reason) {
        runOnUiThread(() -> Biometrics.open(this, alias, sealed, aad, reason, (ok, values) -> nativeResult(request, ok, values)));
    }

    /** The system's share sheet (the chooser) with a title, text, a link
     *  and files (paths in the app's own folders); empty ones are left
     *  out. Null, or why it failed. The chooser does not say what the
     *  user did. */
    public String share(String title, String text, String url, String[] paths) {
        ArrayList<Uri> uris = new ArrayList<>();
        String type = null;
        for (String p : paths == null ? new String[0] : paths) {
            File f = new File(p);
            if (!f.isFile()) return "no file " + p;
            Uri u = Files.uriFor(this, f);
            if (u == null) return "only files in the app's own folders can be shared: " + p;
            uris.add(u);
            type = commonType(type, Files.mimeType(f.getName()));
        }
        String body = text == null ? "" : text;
        if (url != null && !url.isEmpty()) body = body.isEmpty() ? url : body + "\n" + url;
        boolean titled = title != null && !title.isEmpty();
        try {
            Intent send = new Intent(uris.size() > 1 ? Intent.ACTION_SEND_MULTIPLE : Intent.ACTION_SEND);
            send.setType(uris.isEmpty() ? "text/plain" : type);
            if (!body.isEmpty()) send.putExtra(Intent.EXTRA_TEXT, body);
            if (titled) send.putExtra(Intent.EXTRA_SUBJECT, title);
            if (uris.size() == 1) send.putExtra(Intent.EXTRA_STREAM, uris.get(0));
            if (uris.size() > 1) send.putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris);
            if (!uris.isEmpty()) {
                // the read grant goes with the ClipData, also through the chooser
                ClipData clip = new ClipData(titled ? title : "files", new String[] { type }, new ClipData.Item(uris.get(0)));
                for (int n = 1; n < uris.size(); n++) clip.addItem(new ClipData.Item(uris.get(n)));
                send.setClipData(clip);
                send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            }
            Intent chooser = Intent.createChooser(send, titled ? title : null);
            chooser.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            if (!uris.isEmpty()) chooser.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            startActivity(chooser);
            return null;
        } catch (Exception e) {
            return "cannot share: " + e;
        }
    }

    /** The MIME type that covers both: the same one, the same kind
     *  ("image/*") or any. */
    private static String commonType(String a, String b) {
        if (a == null || a.equals(b)) return b;
        String ka = a.substring(0, a.indexOf('/')), kb = b.substring(0, b.indexOf('/'));
        return ka.equals(kb) ? ka + "/*" : "*/*";
    }

    // --- notifications (rf-services) ---

    /** Shows a notification. `id` is its number (rf-services' request);
     *  `actions` is button id, label, id, label, ... A click answers
     *  `request` through nativeResult with the action ("default" for the
     *  notification itself); a refused permission answers a failure. */
    public void showNotification(long request, int id, String title, String body, String[] actions) {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
                if (askedNotifications && waitingNotes.isEmpty()) {
                    nativeResult(request, false, new String[] { "notifications are not allowed for this app" });
                    return;
                }
                // asked once per run; Android itself stops asking after
                // the user said no twice
                waitingNotes.add(new Object[] { request, id, title, body, actions });
                if (!askedNotifications) {
                    askedNotifications = true;
                    requestPermissions(new String[] { "android.permission.POST_NOTIFICATIONS" }, NOTIFY_PERMISSION);
                }
                return;
            }
            postNotification(request, id, title, body, actions);
        });
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (code != NOTIFY_PERMISSION) return;
        boolean granted = results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED;
        ArrayList<Object[]> all = new ArrayList<>(waitingNotes);
        waitingNotes.clear();
        for (Object[] n : all) {
            if (granted) {
                postNotification((Long) n[0], (Integer) n[1], (String) n[2], (String) n[3], (String[]) n[4]);
            } else {
                nativeResult((Long) n[0], false, new String[] { "notifications are not allowed for this app" });
            }
        }
    }

    private void postNotification(long request, int id, String title, String body, String[] actions) {
        try {
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (!nm.areNotificationsEnabled()) {
                nativeResult(request, false, new String[] { "notifications are turned off for this app" });
                return;
            }
            // made once; later calls change nothing
            nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Notifications", NotificationManager.IMPORTANCE_DEFAULT));
            int icon = getApplicationInfo().icon != 0 ? getApplicationInfo().icon : android.R.drawable.sym_def_app_icon;
            Notification.Builder b = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(icon)
                .setContentTitle(title)
                .setContentText(body)
                .setAutoCancel(true)
                .setContentIntent(click(request, id, "default"));
            for (int n = 0; actions != null && n + 1 < actions.length; n += 2) {
                b.addAction(new Notification.Action.Builder(Icon.createWithResource(this, icon), actions[n + 1], click(request, id, actions[n])).build());
            }
            nm.notify(id, b.build());
        } catch (Exception e) {
            nativeResult(request, false, new String[] { "cannot show the notification: " + e });
        }
    }

    /** What a click on the notification or a button sends to this
     *  activity (onNewIntent). Each has its own data URI: intents that
     *  differ only in their extras would be the same PendingIntent. */
    private PendingIntent click(long request, int id, String action) {
        Intent i = new Intent(this, RenderfiActivity.class);
        i.setAction(NOTIFICATION_CLICK);
        i.setData(new Uri.Builder().scheme("renderfi-notification").authority(Long.toString(RUN)).appendPath(Long.toString(request)).appendPath(action).build());
        i.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        i.putExtra("rf.run", RUN);
        i.putExtra("rf.request", request);
        i.putExtra("rf.notification", id);
        i.putExtra("rf.action", action);
        return PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    /** Takes a notification away. */
    public void cancelNotification(int id) {
        getSystemService(NotificationManager.class).cancel(id);
    }

    /** A click on a notification of this run (the activity is singleTask:
     *  the click comes here, not to a new activity). */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (!NOTIFICATION_CLICK.equals(intent.getAction()) || intent.getLongExtra("rf.run", 0) != RUN) return;
        // a button does not take its notification away by itself
        cancelNotification(intent.getIntExtra("rf.notification", 0));
        String action = intent.getStringExtra("rf.action");
        try {
            nativeResult(intent.getLongExtra("rf.request", 0), true, new String[] { action == null ? "default" : action });
        } catch (UnsatisfiedLinkError e) {
            // the native code is not there: nobody waits for the click
        }
    }

    // --- picking files ---

    /** The document picker. `types` are extensions ("png") and MIME
     *  types ("image/png"); none, or an extension that Android does not
     *  know, allows every file. `request` comes back with nativeResult:
     *  the paths of copies in the app's cache, or a failure. */
    public void pickFiles(long request, String[] types, boolean multiple) {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            String[] mimeTypes = Files.mimeTypes(types);
            if (mimeTypes != null) i.putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes);
            i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
            int code = nextCode++;
            picks.put(code, request);
            try {
                startActivityForResult(i, code);
            } catch (Exception e) {
                picks.remove(code);
                nativeResult(request, false, new String[] { "no document picker: " + e });
            }
        });
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        Long request = picks.remove(code);
        if (request == null) return;
        ArrayList<Uri> uris = new ArrayList<>();
        if (result == RESULT_OK && data != null) {
            if (data.getClipData() != null) {
                for (int n = 0; n < data.getClipData().getItemCount(); n++) uris.add(data.getClipData().getItemAt(n).getUri());
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
        }
        // copied off the UI thread: files can be large
        new Thread(() -> {
            ArrayList<String> paths = new ArrayList<>();
            File dir = new File(getCacheDir(), "picked/" + request);
            dir.mkdirs();
            for (Uri u : uris) {
                String name = displayName(u);
                File out = new File(dir, name);
                try (InputStream in = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(out)) {
                    byte[] buf = new byte[65536];
                    int n;
                    while ((n = in.read(buf)) > 0) o.write(buf, 0, n);
                    paths.add(out.getAbsolutePath());
                } catch (Exception e) {
                    // the file could not be read: left out
                }
            }
            nativeResult(request, true, paths.toArray(new String[0]));
        }).start();
    }

    private String displayName(Uri u) {
        try (Cursor c = getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                String n = c.getString(0);
                if (n != null && !n.isEmpty()) return n.replace('/', '_');
            }
        } catch (Exception e) {
            // no name: below
        }
        return "file";
    }

    // --- answers to native code (registered by rf-platform and rf-jni) ---

    private static native void nativeInsets(int top, int right, int bottom, int left, int keyboard);
    private static native void nativeKeyboardSlide(int millis);
    private static native void nativeSurfaceSize(int width, int height);
    private static native void nativeText(String text);
    private static native void nativePreedit(String text);
    private static native void nativeFinishComposing();
    private static native void nativeKey(int keyCode);
    private static native void nativeAutofill(int id, String text);
    private static native void nativeResult(long request, boolean ok, String[] values);
}
