package app.rustcord.android;

import android.app.NativeActivity;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.view.KeyEvent;
import android.view.Window;

/**
 * Main activity: a NativeActivity (winit/egui in Rust) with the two things a
 * bare NativeActivity does not give us:
 *  - edge-to-edge from Android 11 (required from Android 15): the app draws
 *    over the whole screen and keeps its content inside the system insets
 *    (status bar, cutout, navigation bar and the soft keyboard), see
 *    UiBridge.insets().
 *  - the Back button / back gesture: handed to Rust so it closes the chat or
 *    the member list before leaving the app.
 *
 * The native library is loaded by NativeActivity from the
 * android.app.lib_name meta-data of this activity ("rustcord").
 */
public class MainActivity extends NativeActivity {

    /** Did Rust use the Back press (closing a screen)? */
    public static native boolean nativeHandleBack();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Before super.onCreate: the native thread starts inside it and may
        // call UiBridge (token store, login launch) before attach() below.
        UiBridge.setAppContext(getApplicationContext());
        UiBridge.setStartDemo(getIntent() != null && getIntent().getBooleanExtra("demo", false));
        super.onCreate(savedInstanceState);
        Window w = getWindow();
        if (Build.VERSION.SDK_INT >= 30) {
            Edge30.setup(w);
        }
        UiBridge.attach(this);
        UiBridge.installInsetsListener(this);
        if (Build.VERSION.SDK_INT >= 33) {
            Back33.register(this);
        }
    }

    /**
     * KEYCODE_BACK as a key event (button / adb): winit's NativeActivity
     * would otherwise swallow it as an egui Escape key and the mobile UI
     * would never see it. The gesture path goes through Back33 instead.
     */
    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK && event.getAction() == KeyEvent.ACTION_DOWN) {
            boolean used = nativeHandleBack();
            Log.i("RustCord", "dispatchKeyEvent BACK -> nativeHandleBack=" + used);
            if (used) {
                return true;
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onBackPressed() {
        boolean used = nativeHandleBack();
        Log.i("RustCord", "onBackPressed -> nativeHandleBack=" + used);
        if (used) {
            return;
        }
        super.onBackPressed();
    }

    @Override
    protected void onDestroy() {
        UiBridge.attach(null);
        super.onDestroy();
    }
}
