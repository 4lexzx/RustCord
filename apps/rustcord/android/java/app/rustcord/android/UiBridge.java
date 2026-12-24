package app.rustcord.android;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.view.View;
import android.view.WindowInsets;

/**
 * Android services the Rust code calls through JNI: window insets, opening a
 * link in the browser, the system clipboard, the file picker (phase 3) and
 * whether the activity was launched with the demo extra.
 */
public final class UiBridge {

    private static volatile Activity activity;
    private static volatile boolean startDemo;

    private UiBridge() {
    }

    /** Called from the insets listener; Rust re-reads insets() and repaints. */
    public static native void nativeInsetsChanged();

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

    /**
     * System file / folder picker / save dialog (rfd's Android backend).
     * Returns the chosen paths; a placeholder until phase 3 connects the
     * real Android document picker.
     */
    public static String[] pick(int mode, boolean multiple, String title, String suggestedName, String[] extensions) {
        return new String[0];
    }
}
