package dev.noxx;

import android.app.Activity;
import android.content.Intent;
import android.util.Log;

/** Android's share sheet for a piece of text ("Share log"). Called from Rust over JNI. */
public final class NoxxShare {
    private NoxxShare() {}

    public static void text(Activity activity, String text) {
        activity.runOnUiThread(() -> {
            try {
                Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text);
                activity.startActivity(Intent.createChooser(send, null));
            } catch (RuntimeException e) {
                Log.w("noxx", "share: " + e.getClass().getSimpleName());
            }
        });
    }
}
