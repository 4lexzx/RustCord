package app.rustcord.android;

import android.app.Activity;
import android.util.Log;
import android.window.OnBackInvokedDispatcher;

/**
 * Predictive back on Android 13+ (API 33+): with targetSdk 35 the system no
 * longer calls onBackPressed(), so the same handler is registered here.
 * Kept in its own class so older Android versions never load API 33 classes.
 */
final class Back33 {

    private Back33() {
    }

    static void register(Activity a) {
        a.getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                () -> {
                    boolean used = MainActivity.nativeHandleBack();
                    Log.i("RustCord", "predictive BACK -> nativeHandleBack=" + used);
                    if (!used) {
                        a.finish();
                    }
                });
    }
}
