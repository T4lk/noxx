package dev.noxx;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

import androidx.core.app.ServiceCompat;

/**
 * The mediaPlayback foreground service: while noxx plays, it keeps the process at foreground
 * priority so audio goes on (and is not muted by Android 16's background audio hardening)
 * when the app is in the background or the phone is locked. It carries
 * {@link NoxxMedia}'s notification and receives the notification's buttons.
 *
 * <p>Started by {@link NoxxMedia} when playback starts; leaves the foreground after ten minutes
 * of pause (the notification stays and can be swiped away) and stops on stop or dismiss.
 */
public final class NoxxPlaybackService extends Service {
    private static final String TAG = "NoxxPlaybackService";

    static final String ACTION_TOGGLE = "dev.noxx.action.TOGGLE";
    static final String ACTION_NEXT = "dev.noxx.action.NEXT";
    static final String ACTION_PREVIOUS = "dev.noxx.action.PREVIOUS";
    static final String ACTION_LIKE = "dev.noxx.action.LIKE";
    static final String ACTION_SHUFFLE = "dev.noxx.action.SHUFFLE";
    static final String ACTION_DISMISS = "dev.noxx.action.DISMISS";

    private boolean mForeground;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent != null ? intent.getAction() : null;
        if (action == null) {
            // startForegroundService: startForeground must follow, whatever the state is by
            // now; serviceStarted then stops again if playback stopped meanwhile.
            NoxxMedia.serviceStarted(this);
        } else {
            // A notification button (the service is already running).
            NoxxMedia.serviceAttached(this);
            switch (action) {
                case ACTION_TOGGLE: NoxxMedia.dispatch(NoxxMedia.ACT_TOGGLE, 0); break;
                case ACTION_NEXT: NoxxMedia.dispatch(NoxxMedia.ACT_NEXT, 0); break;
                case ACTION_PREVIOUS: NoxxMedia.dispatch(NoxxMedia.ACT_PREVIOUS, 0); break;
                case ACTION_LIKE: NoxxMedia.dispatch(NoxxMedia.ACT_LIKE, 0); break;
                case ACTION_SHUFFLE: NoxxMedia.dispatch(NoxxMedia.ACT_SHUFFLE, 0); break;
                case ACTION_DISMISS: if (!NoxxMedia.isPlaying()) finish(); break;
                default: break;
            }
        }
        // Not restarted by the system after a kill: the Rust side is gone with the process.
        return START_NOT_STICKY;
    }

    /** Playing: foreground with the notification. */
    void foreground(Notification n) {
        try {
            int type = Build.VERSION.SDK_INT >= 29 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK : 0;
            ServiceCompat.startForeground(this, NoxxMedia.NOTIFICATION_ID, n, type);
            mForeground = true;
        } catch (Exception e) {
            // Android 12+ refuses a foreground start from the background outside its
            // exemptions (media buttons and notification actions are exempt).
            Log.w(TAG, "startForeground: " + e);
            notify(n);
        }
    }

    /** Paused for a while: out of the foreground, the notification stays. */
    void background(Notification n) {
        if (mForeground) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_DETACH);
            mForeground = false;
        }
        notify(n);
    }

    void finish() {
        if (mForeground) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
            mForeground = false;
        }
        NoxxMedia.releaseLocks();
        NoxxMedia.serviceGone(this);
        stopSelf();
    }

    /** Updates the notification; the service stays as it is. */
    void notify(Notification n) {
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null) nm.notify(NoxxMedia.NOTIFICATION_ID, n);
    }

    @Override
    public void onTaskRemoved(Intent rootIntent) {
        // Swiped away from recents: noxx's process ends with its activity, so take the
        // notification with it instead of leaving a dead player behind.
        finish();
        super.onTaskRemoved(rootIntent);
    }

    @Override
    public void onDestroy() {
        NoxxMedia.serviceGone(this);
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
