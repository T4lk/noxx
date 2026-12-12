package dev.noxx;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * The media player card's tap target: tells noxx to show Now Playing, brings the app's
 * activity to the front and goes away. (A notification may not start a service or receiver
 * that then opens an activity on Android 12+; an activity may.)
 */
public final class NoxxOpenNowPlaying extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        NoxxMedia.dispatch(NoxxMedia.ACT_SHOW_NOW_PLAYING, 0);
        Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (open != null) {
            open.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            startActivity(open);
        }
        finish();
        overridePendingTransition(0, 0);
    }
}
