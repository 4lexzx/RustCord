package app.rustcord.android;

import android.graphics.Color;
import android.view.Window;
import android.view.WindowInsetsController;
import android.view.WindowManager;

/**
 * Edge-to-edge on Android 11+ (API 30+): the app owns the whole window and
 * paints the strips behind the status and navigation bars with its own theme.
 * Kept in its own class so older Android versions never load API 30 classes.
 */
final class Edge30 {

    private Edge30() {
    }

    static void setup(Window w) {
        w.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        w.setDecorFitsSystemWindows(false);
        w.setStatusBarColor(Color.TRANSPARENT);
        w.setNavigationBarColor(Color.TRANSPARENT);
        w.setStatusBarContrastEnforced(false);
        w.setNavigationBarContrastEnforced(false);
        WindowInsetsController c = w.getInsetsController();
        if (c != null) {
            // RustCord is dark: light (white) icons on the transparent bars.
            c.setSystemBarsAppearance(0,
                    WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        }
    }
}
