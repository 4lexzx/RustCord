package app.rustcord.android;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.view.View;
import android.view.WindowInsets;

import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Android services the Rust code calls through JNI: window insets, opening a
 * link in the browser, the system clipboard, the file picker (phase 3) and
 * whether the activity was launched with the demo extra.
 */
public final class UiBridge {

    private static volatile Activity activity;
    private static volatile Context appContext;
    private static volatile boolean startDemo;

    static void setAppContext(Context c) {
        appContext = c;
    }

    private UiBridge() {
    }

    /** Called from the insets listener; Rust re-reads insets() and repaints. */
    public static native void nativeInsetsChanged();

    /** Called by LoginActivity when Discord's page hands over the session token. */
    public static native void nativeTokenReady();

    static void attach(Activity a) {
        activity = a;
    }

    static void setStartDemo(boolean v) {
        startDemo = v;
    }

    /** Was it launched with `adb shell am start ... --ez demo true`? */
    public static boolean demoRequested() {
        return startDemo;
    }

    /** Listens to system bar / cutout / keyboard changes on the window. */
    static void installInsetsListener(Activity a) {
        if (Build.VERSION.SDK_INT < 30) {
            return;
        }
        View decor = a.getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, insets) -> {
            try {
                nativeInsetsChanged();
            } catch (Throwable ignored) {
            }
            return v.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
    }

    /**
     * Current window insets in physical pixels: [left, top, right, bottom].
     * Includes the system bars, the camera cutout and the soft keyboard (IME);
     * when the keyboard is open its height is the bottom inset. Zeros below
     * Android 11 (there the system keeps the content below the bars).
     */
    public static int[] insets() {
        int[] r = new int[4];
        Activity a = activity;
        if (Build.VERSION.SDK_INT < 30 || a == null) {
            return r;
        }
        try {
            WindowInsets wi = a.getWindow().getDecorView().getRootWindowInsets();
            if (wi == null) {
                return r;
            }
            int types = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout();
            Insets i = wi.getInsets(types);
            Insets ime = wi.getInsets(WindowInsets.Type.ime());
            r[0] = Math.max(i.left, ime.left);
            r[1] = Math.max(i.top, ime.top);
            r[2] = Math.max(i.right, ime.right);
            r[3] = Math.max(i.bottom, ime.bottom);
        } catch (Throwable ignored) {
        }
        return r;
    }

    /** Opens an http(s) link in the phone's browser. */
    public static void openUrl(final String url) {
        final Activity a = activity;
        if (a == null || url == null) {
            return;
        }
        a.runOnUiThread(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                a.startActivity(i);
            } catch (ActivityNotFoundException | IllegalArgumentException ignored) {
            }
        });
    }

    /** The clipboard's text, or null when it has none. */
    public static String clipGet() {
        Activity a = activity;
        if (a == null) {
            return null;
        }
        try {
            ClipboardManager cm = (ClipboardManager) a.getApplicationContext().getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm == null || !cm.hasPrimaryClip()) {
                return null;
            }
            ClipData clip = cm.getPrimaryClip();
            if (clip == null || clip.getItemCount() == 0) {
                return null;
            }
            CharSequence text = clip.getItemAt(0).coerceToText(a.getApplicationContext());
            return text == null ? null : text.toString();
        } catch (Throwable t) {
            return null;
        }
    }

    /** Puts text on the system clipboard. */
    public static void clipSet(final String text) {
        final Activity a = activity;
        if (a == null || text == null) {
            return;
        }
        a.runOnUiThread(() -> {
            try {
                ClipboardManager cm = (ClipboardManager) a.getApplicationContext().getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("RustCord", text));
                }
            } catch (Throwable ignored) {
            }
        });
    }

    // ---- login (native WebView) and the saved session --------------------

    private static volatile String loginState = "pending";
    private static final String KEY_ALIAS = "rustcord_token_v1";

    public static void setLoginState(String s) {
        loginState = s;
    }

    /** "pending", "done" (a token was saved) or "cancelled" (user backed out). */
    public static String loginState() {
        return loginState;
    }

    /** Opens the Discord login WebView (LoginActivity) over the main activity. */
    public static void startLogin() {
        final Activity a = activity;
        final Context ctx = a != null ? a : appContext;
        android.util.Log.i("RustCord", "startLogin: activity=" + a + " ctx=" + ctx);
        if (ctx == null) {
            return;
        }
        Runnable launch = () -> {
            try {
                Intent i = new Intent(ctx, LoginActivity.class);
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                ctx.startActivity(i);
                android.util.Log.i("RustCord", "startLogin: LoginActivity started");
            } catch (Throwable t) {
                android.util.Log.e("RustCord", "startLogin failed", t);
            }
        };
        if (a != null) {
            a.runOnUiThread(launch);
        } else {
            new android.os.Handler(android.os.Looper.getMainLooper()).post(launch);
        }
    }

    /** Asks for the microphone permission (voice channels). */
    public static void requestMic() {
        final Activity a = activity;
        if (a == null) {
            return;
        }
        a.runOnUiThread(() -> {
            try {
                a.startActivity(new Intent(a, PermActivity.class));
            } catch (Throwable ignored) {
            }
        });
    }

    /** Closes the main activity (used when the login is cancelled). */
    public static void finishMain() {
        final Activity a = activity;
        if (a != null) {
            a.runOnUiThread(a::finish);
        }
    }

    private static SecretKey tokenKey() throws Exception {
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        KeyStore.Entry e = ks.getEntry(KEY_ALIAS, null);
        if (e instanceof KeyStore.SecretKeyEntry) {
            return ((KeyStore.SecretKeyEntry) e).getSecretKey();
        }
        KeyGenerator kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        kg.init(new KeyGenParameterSpec.Builder(KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return kg.generateKey();
    }

    private static SharedPreferences securePrefs() {
        Activity a = activity;
        Context c = a != null ? a.getApplicationContext() : appContext;
        return c == null ? null : c.getSharedPreferences("rustcord_secure", Context.MODE_PRIVATE);
    }

    /** Encrypts the session token with Android Keystore (AES-GCM) and stores it. */
    public static synchronized void secureSave(String token) {
        SharedPreferences p = securePrefs();
        if (p == null || token == null) {
            return;
        }
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, tokenKey());
            byte[] iv = cipher.getIV();
            byte[] ct = cipher.doFinal(token.getBytes(StandardCharsets.UTF_8));
            byte[] blob = new byte[iv.length + ct.length];
            System.arraycopy(iv, 0, blob, 0, iv.length);
            System.arraycopy(ct, 0, blob, iv.length, ct.length);
            p.edit().putString("token", Base64.encodeToString(blob, Base64.NO_WRAP)).apply();
        } catch (Throwable ignored) {
        }
    }

    /** The saved session token, or "" when there is none. */
    public static synchronized String secureLoad() {
        SharedPreferences p = securePrefs();
        if (p == null) {
            return "";
        }
        String stored = p.getString("token", "");
        if (stored == null || stored.isEmpty()) {
            return "";
        }
        try {
            byte[] blob = Base64.decode(stored, Base64.NO_WRAP);
            if (blob.length <= 12) {
                return "";
            }
            byte[] iv = Arrays.copyOfRange(blob, 0, 12);
            byte[] ct = Arrays.copyOfRange(blob, 12, blob.length);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, tokenKey(), new GCMParameterSpec(128, iv));
            return new String(cipher.doFinal(ct), StandardCharsets.UTF_8);
        } catch (Throwable ignored) {
            return "";
        }
    }

    /** Deletes the saved session token (logout). */
    public static synchronized void secureClear() {
        SharedPreferences p = securePrefs();
        if (p != null) {
            p.edit().remove("token").apply();
        }
    }

    /**
     * System file / folder picker / save dialog (rfd's Android backend).
     * Returns the chosen paths; a placeholder until phase 3 connects the
     * real Android document picker.
     */
    public static String[] pick(int mode, boolean multiple, String title, String suggestedName, String[] extensions) {
        return new String[0];
    }
}
