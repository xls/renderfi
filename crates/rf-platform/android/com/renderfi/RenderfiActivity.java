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
// - immersive mode: the system's bars hidden (Window::set_fullscreen)
// - haptics, the clipboard, opening links, sharing text
// - picking files: the system's document picker; the chosen files are
//   copied into the app's cache and their paths are the answer
package com.renderfi;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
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
    private String autofill = "";
    // the requests of the document picker: Android's request code -> ours
    private final HashMap<Integer, Long> picks = new HashMap<>();
    private int nextCode = 1000;
    // the system's bars are hidden (setImmersive)
    private boolean immersive;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        input = new TextInput(this);
        ViewGroup root = (ViewGroup) getWindow().getDecorView();
        root.addView(input, new ViewGroup.LayoutParams(1, 1));
        // the bars, the cutout and the keyboard: the safe area and the
        // keyboard's box of the app
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsets.Type.ime());
            nativeInsets(bars.top, bars.right, bars.bottom, bars.left, ime.bottom);
            return v.onApplyWindowInsets(insets);
        });
    }

    // --- immersive mode ---

    /** Hides the status bar and the navigation bar, or shows them again.
     *  A swipe from the edge shows them for a moment. */
    public void setImmersive(boolean on) {
        runOnUiThread(() -> {
            immersive = on;
            applyImmersive();
        });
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
        if (focused && immersive) applyImmersive();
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
     *  capitals, corrections, a password, multi-line, autofill. The numbers
     *  are rf-util's Keyboard, EnterKey and Capitalize, in their order. */
    public void setHints(int keyboard, int enter, int capitalize, boolean autocorrect, boolean secure, boolean multiline, String autofill) {
        runOnUiThread(() -> {
            this.keyboard = keyboard;
            this.enter = enter;
            this.capitalize = capitalize;
            this.autocorrect = autocorrect;
            this.secure = secure;
            this.multiline = multiline;
            this.autofill = autofill == null ? "" : autofill;
            if (input.hasFocus()) {
                ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE)).restartInput(input);
            }
        });
    }

    /** A view that is never seen: the keyboard types into it, and its
     *  InputConnection hands the text to the app. */
    private class TextInput extends View {
        TextInput(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo info) {
            int type;
            switch (keyboard) {
                case 1: type = InputType.TYPE_CLASS_TEXT; info.imeOptions |= EditorInfo.IME_ACTION_SEARCH; break; // search
                case 2: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; break;
                case 3: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI; break;
                case 4: type = InputType.TYPE_CLASS_PHONE; break;
                case 5: type = InputType.TYPE_CLASS_NUMBER; break;
                case 6: type = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL | InputType.TYPE_NUMBER_FLAG_SIGNED; break;
                default: type = InputType.TYPE_CLASS_TEXT;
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
            info.inputType = type;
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
            if (!autofill.isEmpty()) {
                setAutofillHints(autofill);
                setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_YES);
            }
            return new Connection(this);
        }
    }

    /** Text from the keyboard: composing text is the pre-edit, a commit
     *  is typed text, a delete is Backspace, the action key is Enter. */
    private class Connection extends BaseInputConnection {
        Connection(View v) {
            super(v, false);
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPosition) {
            nativePreedit("");
            nativeText(text.toString());
            return true;
        }

        @Override
        public boolean setComposingText(CharSequence text, int newCursorPosition) {
            nativePreedit(text.toString());
            return true;
        }

        @Override
        public boolean finishComposingText() {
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

    // --- haptics, the clipboard, links, sharing ---

    /** A haptic (rf-platform's Haptic, in its order). */
    public boolean haptic(int kind) {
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
        runOnUiThread(() -> getWindow().getDecorView().performHapticFeedback(c));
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

    /** The system's share sheet for text (a link is text too). */
    public boolean share(String text, String title) {
        try {
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType("text/plain");
            send.putExtra(Intent.EXTRA_TEXT, text);
            if (title != null && !title.isEmpty()) send.putExtra(Intent.EXTRA_SUBJECT, title);
            Intent chooser = Intent.createChooser(send, title);
            chooser.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(chooser);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    // --- picking files ---

    /** The document picker. `request` comes back with nativeResult: the
     *  paths of copies in the app's cache, or a failure. */
    public void pickFiles(long request, String[] mimeTypes, boolean multiple) {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            if (mimeTypes != null && mimeTypes.length > 0) i.putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes);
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
    private static native void nativeText(String text);
    private static native void nativePreedit(String text);
    private static native void nativeKey(int keyCode);
    private static native void nativeResult(long request, boolean ok, String[] values);
}
