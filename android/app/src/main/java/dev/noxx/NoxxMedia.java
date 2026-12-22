package dev.noxx;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.support.v4.media.MediaMetadataCompat;
import android.support.v4.media.session.MediaSessionCompat;
import android.support.v4.media.session.PlaybackStateCompat;
import android.util.Log;

import androidx.core.app.NotificationCompat;

import dev.noxx.player.R;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * noxx's system media player: a MediaSession (lock screen, quick settings player, headset and
 * Bluetooth buttons, Android Auto / Wear controllers), its MediaStyle notification, audio focus
 * and {@link NoxxPlaybackService}, the mediaPlayback foreground service that keeps the process
 * alive and audible while the app is in the background or the phone is locked.
 *
 * <p>Called from Rust (noxx-android, the "noxx-media" thread) through static methods; all
 * work is posted to the main thread. Buttons go back to Rust through {@link #nativeAction}.
 */
public final class NoxxMedia {
    private static final String TAG = "NoxxMedia";
    static final String CHANNEL_ID = "noxx_playback";
    static final int NOTIFICATION_ID = 0x6e6f78;

    // nativeAction codes (crates/noxx-android/src/lib.rs, mod media).
    static final int ACT_PLAY = 0;
    static final int ACT_PAUSE = 1;
    static final int ACT_TOGGLE = 2;
    static final int ACT_NEXT = 3;
    static final int ACT_PREVIOUS = 4;
    static final int ACT_STOP = 5;
    static final int ACT_SEEK_TO = 6;
    static final int ACT_FORWARD = 7;
    static final int ACT_REWIND = 8;
    static final int ACT_SHOW_NOW_PLAYING = 9;
    static final int ACT_LIKE = 10;
    static final int ACT_SHUFFLE = 11;

    // Custom actions (Android 13+ shows them in the player's two extra slots).
    private static final String CUSTOM_LIKE = "dev.noxx.LIKE";
    private static final String CUSTOM_SHUFFLE = "dev.noxx.SHUFFLE";

    // setPlayback states.
    private static final int STOPPED = 0;
    private static final int PAUSED = 1;
    private static final int PLAYING = 2;

    /** Paused this long, the service leaves the foreground: a call or a short break must not
     *  end with noxx killed, but Android may have it back after that. */
    private static final long IDLE_MS = 10 * 60_000;
    /** The locks end by themselves after this; noxx renews them every few seconds. */
    private static final long WAKE_MS = 5 * 60_000;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final ExecutorService ART = Executors.newSingleThreadExecutor();

    private static Context sApp;
    private static Activity sActivity;
    private static MediaSessionCompat sSession;
    private static boolean sEnabled = true;
    private static boolean sAskedNotifications;

    private static String sTitle = "";
    private static String sArtist = "";
    private static String sAlbum = "";
    private static String sCover;
    private static long sDurationMs = -1;
    private static Bitmap sArt;

    private static int sState = STOPPED;
    private static long sPositionMs = PlaybackStateCompat.PLAYBACK_POSITION_UNKNOWN;
    private static boolean sLiked;
    private static boolean sShuffle;

    private static AudioManager sAudio;
    private static AudioFocusRequest sFocus;
    private static boolean sHasFocus;
    /** Another app took the sound for a moment (a call): play on when it is done. */
    private static boolean sResumeOnGain;
    private static boolean sNoisyRegistered;

    private static PowerManager.WakeLock sWake;
    private static WifiManager.WifiLock sWifi;
    /** Nothing plays, but noxx is fetching the next songs to play on. */
    private static boolean sLoading;

    private static NoxxPlaybackService sService;
    /** The pause is over {@link #IDLE_MS}: the service left the foreground. */
    private static final Runnable IDLE = () -> {
        if (sState != PLAYING && sService != null) sService.background(buildNotification(sService));
    };

    private NoxxMedia() {}

    // ---- called from Rust

    public static void init(Activity activity) {
        final Activity act = activity;
        MAIN.post(() -> {
            sActivity = act;
            if (sApp == null) sApp = act.getApplicationContext();
            if (sEnabled) ensureSession();
        });
    }

    public static void setMetadata(String title, String artist, String album, String cover, long durationMs) {
        MAIN.post(() -> {
            sTitle = title != null ? title : "";
            sArtist = artist != null ? artist : "";
            sAlbum = album != null ? album : "";
            sDurationMs = durationMs;
            String c = cover != null && !cover.isEmpty() ? cover : null;
            boolean newArt = c == null ? sCover != null : !c.equals(sCover);
            sCover = c;
            if (newArt) {
                sArt = null;
                if (c != null) loadArt(c);
            }
            pushMetadata();
            refresh();
        });
    }

    /** state: 0 stopped, 1 paused, 2 playing; positionMs &lt; 0 = unknown. */
    public static void setPlayback(int state, long positionMs) {
        MAIN.post(() -> {
            int was = sState;
            sState = state;
            sPositionMs = positionMs >= 0 ? positionMs : PlaybackStateCompat.PLAYBACK_POSITION_UNKNOWN;
            if (state == PLAYING && was != PLAYING) {
                sResumeOnGain = false;
                if (!requestFocus()) {
                    // A call is on (or another app keeps the sound to itself): not now.
                    Log.i(TAG, "audio focus refused, staying paused");
                    sState = PAUSED;
                    dispatch(ACT_PAUSE, 0);
                }
            }
            if (sState == PLAYING) {
                registerNoisy(true);
                if (was != PLAYING) askNotifications();
            } else {
                registerNoisy(false);
                // A pause we caused (call, other app) keeps the focus so the resume can come.
                if (sState == STOPPED || !sResumeOnGain) abandonFocus();
            }
            if (sState != was) {
                MAIN.removeCallbacks(IDLE);
                if (sState == PAUSED) MAIN.postDelayed(IDLE, IDLE_MS);
            }
            updateLocks();
            pushPlayback();
            refresh();
        });
    }

    /** The current track is liked / shuffle is on: the heart and shuffle buttons. */
    public static void setFlags(boolean liked, boolean shuffle) {
        MAIN.post(() -> {
            if (liked == sLiked && shuffle == sShuffle) return;
            sLiked = liked;
            sShuffle = shuffle;
            pushPlayback();
            refresh();
        });
    }

    /** The queue ran out and more songs are on their way: stay awake until they are here. */
    public static void setLoading(boolean on) {
        MAIN.post(() -> {
            sLoading = on;
            updateLocks();
        });
    }

    public static void setEnabled(boolean on) {
        MAIN.post(() -> {
            sEnabled = on;
            if (on) {
                ensureSession();
                pushMetadata();
                pushPlayback();
                refresh();
            } else {
                teardown();
            }
        });
    }

    public static void release() {
        MAIN.post(NoxxMedia::teardown);
    }

    // ---- Java -> Rust

    private static native void nativeAction(int code, long arg);

    static void dispatch(int code, long arg) {
        try {
            nativeAction(code, arg);
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "native side not loaded: " + e);
        }
    }

    // ---- session

    private static void ensureSession() {
        if (sSession != null || sApp == null) return;
        MediaSessionCompat s = new MediaSessionCompat(sApp, "noxx");
        s.setCallback(new MediaSessionCompat.Callback() {
            @Override public void onPlay() { dispatch(ACT_PLAY, 0); }
            @Override public void onPause() { userPaused(); dispatch(ACT_PAUSE, 0); }
            @Override public void onStop() { userPaused(); dispatch(ACT_PAUSE, 0); }
            @Override public void onSkipToNext() { dispatch(ACT_NEXT, 0); }
            @Override public void onSkipToPrevious() { dispatch(ACT_PREVIOUS, 0); }
            @Override public void onSeekTo(long pos) { dispatch(ACT_SEEK_TO, Math.max(0, pos)); }
            @Override public void onFastForward() { dispatch(ACT_FORWARD, 0); }
            @Override public void onRewind() { dispatch(ACT_REWIND, 0); }
            @Override public void onCustomAction(String action, android.os.Bundle extras) {
                if (CUSTOM_LIKE.equals(action)) dispatch(ACT_LIKE, 0);
                else if (CUSTOM_SHUFFLE.equals(action)) dispatch(ACT_SHUFFLE, 0);
            }
        });
        PendingIntent open = openAppIntent(sApp);
        if (open != null) s.setSessionActivity(open);
        s.setActive(true);
        sSession = s;
        pushMetadata();
        pushPlayback();
        Log.i(TAG, "media session up");
    }

    private static void teardown() {
        registerNoisy(false);
        abandonFocus();
        MAIN.removeCallbacks(IDLE);
        sLoading = false;
        releaseLocks();
        stopService();
        if (sSession != null) {
            sSession.setActive(false);
            sSession.release();
            sSession = null;
        }
        if (sApp != null) {
            NotificationManager nm = (NotificationManager) sApp.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) nm.cancel(NOTIFICATION_ID);
        }
    }

    private static void pushMetadata() {
        if (sSession == null) return;
        MediaMetadataCompat.Builder b = new MediaMetadataCompat.Builder()
                .putString(MediaMetadataCompat.METADATA_KEY_TITLE, sTitle)
                .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, sArtist)
                .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, sAlbum)
                .putString(MediaMetadataCompat.METADATA_KEY_DISPLAY_TITLE, sTitle)
                .putString(MediaMetadataCompat.METADATA_KEY_DISPLAY_SUBTITLE, sArtist);
        if (sDurationMs > 0) b.putLong(MediaMetadataCompat.METADATA_KEY_DURATION, sDurationMs);
        if (sArt != null) b.putBitmap(MediaMetadataCompat.METADATA_KEY_ALBUM_ART, sArt);
        sSession.setMetadata(b.build());
    }

    private static void pushPlayback() {
        if (sSession == null) return;
        long actions = PlaybackStateCompat.ACTION_PLAY
                | PlaybackStateCompat.ACTION_PAUSE
                | PlaybackStateCompat.ACTION_PLAY_PAUSE
                | PlaybackStateCompat.ACTION_STOP
                | PlaybackStateCompat.ACTION_SKIP_TO_NEXT
                | PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS
                | PlaybackStateCompat.ACTION_FAST_FORWARD
                | PlaybackStateCompat.ACTION_REWIND;
        if (sDurationMs > 0) actions |= PlaybackStateCompat.ACTION_SEEK_TO;
        int st = sState == PLAYING ? PlaybackStateCompat.STATE_PLAYING
                : sState == PAUSED ? PlaybackStateCompat.STATE_PAUSED
                : PlaybackStateCompat.STATE_STOPPED;
        // The position is "as of now" (setState stamps the update time); the system advances
        // it at `speed` while playing, so the seek bar runs without a push every second.
        sSession.setPlaybackState(new PlaybackStateCompat.Builder()
                .setActions(actions)
                .setState(st, sPositionMs, sState == PLAYING ? 1f : 0f)
                .addCustomAction(new PlaybackStateCompat.CustomAction.Builder(CUSTOM_LIKE,
                        sLiked ? "Unlike" : "Like",
                        sLiked ? R.drawable.ic_noxx_heart_filled : R.drawable.ic_noxx_heart).build())
                .addCustomAction(new PlaybackStateCompat.CustomAction.Builder(CUSTOM_SHUFFLE,
                        sShuffle ? "Shuffle off" : "Shuffle on",
                        sShuffle ? R.drawable.ic_noxx_shuffle_on : R.drawable.ic_noxx_shuffle).build())
                .build());
    }

    // ---- notification + foreground service

    /** Shows / updates the notification and starts or demotes the service. */
    private static void refresh() {
        if (sSession == null || sApp == null) return;
        if (sState == STOPPED) {
            stopService();
            NotificationManager nm = (NotificationManager) sApp.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) nm.cancel(NOTIFICATION_ID);
            return;
        }
        if (sState == PLAYING) {
            if (sService == null) {
                startService();
            } else {
                sService.foreground(buildNotification(sService));
            }
            return;
        }
        // Paused: the service stays in the foreground for a while (IDLE takes it out).
        if (sService != null) {
            sService.notify(buildNotification(sService));
        } else {
            NotificationManager nm = (NotificationManager) sApp.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) nm.notify(NOTIFICATION_ID, buildNotification(sApp));
        }
    }

    private static void startService() {
        try {
            Intent i = new Intent(sApp, NoxxPlaybackService.class);
            if (Build.VERSION.SDK_INT >= 26) sApp.startForegroundService(i);
            else sApp.startService(i);
        } catch (Exception e) {
            // Background start not allowed (e.g. a resume from a stale state): show the
            // notification anyway; the session still works while the process lives.
            Log.w(TAG, "can't start the playback service: " + e);
            NotificationManager nm = (NotificationManager) sApp.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) nm.notify(NOTIFICATION_ID, buildNotification(sApp));
        }
    }

    private static void stopService() {
        if (sService != null) {
            sService.finish();
            sService = null;
        }
    }

    /** From {@link NoxxPlaybackService#onStartCommand} after startForegroundService: it
     *  must go foreground right away, even if playback paused in the meantime. */
    static void serviceStarted(NoxxPlaybackService s) {
        sService = s;
        Notification n = buildNotification(s);
        s.foreground(n);
        if (sState == STOPPED || sSession == null) stopService();
    }

    /** A notification button reached the running service. */
    static void serviceAttached(NoxxPlaybackService s) {
        if (sService == null) sService = s;
    }

    static void serviceGone(NoxxPlaybackService s) {
        if (sService != s) return;
        sService = null;
        MAIN.removeCallbacks(IDLE);
    }

    static boolean isPlaying() {
        return sState == PLAYING;
    }

    // ---- locks

    /** Awake, with Wi-Fi at full power, only while music plays or the next songs load: with the
     *  screen off Android would stop the network and the timers. */
    private static void updateLocks() {
        if (sApp == null || !(sState == PLAYING || sLoading)) {
            releaseLocks();
            return;
        }
        try {
            if (sWake == null) {
                PowerManager pm = (PowerManager) sApp.getSystemService(Context.POWER_SERVICE);
                sWake = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "noxx:playback");
                sWake.setReferenceCounted(false);
            }
            sWake.acquire(WAKE_MS);
            if (sWifi == null) sWifi = wifiLock();
            if (sWifi != null && !sWifi.isHeld()) sWifi.acquire();
        } catch (RuntimeException e) {
            Log.w(TAG, "staying awake: " + e);
        }
    }

    static void releaseLocks() {
        try {
            if (sWake != null && sWake.isHeld()) sWake.release();
        } catch (RuntimeException e) {
            // Its time ran out in between.
            Log.w(TAG, "wake lock: " + e);
        }
        if (sWifi != null && sWifi.isHeld()) sWifi.release();
    }

    @SuppressWarnings("deprecation") // its replacement, LOW_LATENCY, only works with the screen on
    private static WifiManager.WifiLock wifiLock() {
        WifiManager w = (WifiManager) sApp.getSystemService(Context.WIFI_SERVICE);
        if (w == null) return null;
        WifiManager.WifiLock lock = w.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "noxx:playback");
        lock.setReferenceCounted(false);
        return lock;
    }

    static Notification buildNotification(Context ctx) {
        ensureChannel(ctx);
        boolean playing = sState == PLAYING;
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_noxx)
                .setContentTitle(sTitle)
                .setContentText(sArtist)
                .setSubText(sAlbum.isEmpty() ? null : sAlbum)
                .setLargeIcon(sArt)
                .setContentIntent(openAppIntent(ctx))
                .setDeleteIntent(serviceIntent(ctx, NoxxPlaybackService.ACTION_DISMISS, 9))
                .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                .setCategory(NotificationCompat.CATEGORY_TRANSPORT)
                .setShowWhen(false)
                .setOnlyAlertOnce(true)
                .setOngoing(playing)
                .addAction(R.drawable.ic_noxx_prev, "Previous",
                        serviceIntent(ctx, NoxxPlaybackService.ACTION_PREVIOUS, 1))
                .addAction(playing ? R.drawable.ic_noxx_pause : R.drawable.ic_noxx_play,
                        playing ? "Pause" : "Play",
                        serviceIntent(ctx, NoxxPlaybackService.ACTION_TOGGLE, 2))
                .addAction(R.drawable.ic_noxx_next, "Next",
                        serviceIntent(ctx, NoxxPlaybackService.ACTION_NEXT, 3))
                .addAction(sLiked ? R.drawable.ic_noxx_heart_filled : R.drawable.ic_noxx_heart,
                        sLiked ? "Unlike" : "Like",
                        serviceIntent(ctx, NoxxPlaybackService.ACTION_LIKE, 4))
                .addAction(sShuffle ? R.drawable.ic_noxx_shuffle_on : R.drawable.ic_noxx_shuffle,
                        sShuffle ? "Shuffle off" : "Shuffle on",
                        serviceIntent(ctx, NoxxPlaybackService.ACTION_SHUFFLE, 5));
        androidx.media.app.NotificationCompat.MediaStyle style =
                new androidx.media.app.NotificationCompat.MediaStyle().setShowActionsInCompactView(0, 1, 2);
        if (sSession != null) style.setMediaSession(sSession.getSessionToken());
        b.setStyle(style);
        if (Build.VERSION.SDK_INT >= 31) {
            b.setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE);
        }
        return b.build();
    }

    private static void ensureChannel(Context ctx) {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null || nm.getNotificationChannel(CHANNEL_ID) != null) return;
        NotificationChannel ch = new NotificationChannel(CHANNEL_ID, "Playback", NotificationManager.IMPORTANCE_LOW);
        ch.setDescription("The current track and its controls");
        ch.setShowBadge(false);
        ch.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
        nm.createNotificationChannel(ch);
    }

    /** Tapping the player card / notification: noxx on Now Playing. */
    private static PendingIntent openAppIntent(Context ctx) {
        Intent i = new Intent(ctx, NoxxOpenNowPlaying.class)
                .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_ANIMATION);
        return PendingIntent.getActivity(ctx, 0, i, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    private static PendingIntent serviceIntent(Context ctx, String action, int code) {
        Intent i = new Intent(ctx, NoxxPlaybackService.class).setAction(action);
        return PendingIntent.getService(ctx, code, i, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    /** Android 13+: notifications need the runtime permission (media sessions are exempt on
     *  the lock screen, but the shade entry is not on every build). Asked once per run. */
    private static void askNotifications() {
        if (sAskedNotifications || Build.VERSION.SDK_INT < 33 || sActivity == null) return;
        sAskedNotifications = true;
        if (sActivity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return;
        try {
            sActivity.requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0x6e6f);
        } catch (Exception e) {
            Log.w(TAG, "notification permission request failed: " + e);
        }
    }

    // ---- audio focus

    private static final AudioManager.OnAudioFocusChangeListener FOCUS = change -> {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                sHasFocus = true;
                if (sResumeOnGain) {
                    sResumeOnGain = false;
                    dispatch(ACT_PLAY, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                // A call, a voice assistant, navigation that asked for exclusive focus.
                sHasFocus = false;
                if (sState == PLAYING) {
                    sResumeOnGain = true;
                    dispatch(ACT_PAUSE, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                // Another player took over for good.
                sHasFocus = false;
                sResumeOnGain = false;
                if (sState == PLAYING) dispatch(ACT_PAUSE, 0);
                break;
            default:
                // LOSS_TRANSIENT_CAN_DUCK: the system ducks us itself (API 26+).
                break;
        }
    };

    /** False when Android refuses, which it does during a call. */
    private static boolean requestFocus() {
        if (sHasFocus || sApp == null || Build.VERSION.SDK_INT < 26) return true;
        if (sAudio == null) sAudio = (AudioManager) sApp.getSystemService(Context.AUDIO_SERVICE);
        if (sAudio == null) return true;
        if (sFocus == null) {
            sFocus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(new AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build())
                    .setWillPauseWhenDucked(false)
                    .setOnAudioFocusChangeListener(FOCUS, MAIN)
                    .build();
        }
        sHasFocus = sAudio.requestAudioFocus(sFocus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        return sHasFocus;
    }

    /** Pause pressed (also during a call): the music stays paused afterwards. */
    static void userPaused() {
        if (sState == PLAYING) sResumeOnGain = false;
        else abandonFocus();
    }

    private static void abandonFocus() {
        if (sAudio != null && sFocus != null && Build.VERSION.SDK_INT >= 26) {
            sAudio.abandonAudioFocusRequest(sFocus);
        }
        sHasFocus = false;
        sResumeOnGain = false;
    }

    // Headphones unplugged / Bluetooth gone: pause instead of blasting the speaker.
    private static final BroadcastReceiver NOISY = new BroadcastReceiver() {
        @Override public void onReceive(Context c, Intent i) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(i.getAction()) && sState == PLAYING) {
                userPaused();
                dispatch(ACT_PAUSE, 0);
            }
        }
    };

    private static void registerNoisy(boolean on) {
        if (sApp == null || on == sNoisyRegistered) return;
        try {
            if (on) {
                IntentFilter f = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
                if (Build.VERSION.SDK_INT >= 33) sApp.registerReceiver(NOISY, f, Context.RECEIVER_NOT_EXPORTED);
                else sApp.registerReceiver(NOISY, f);
            } else {
                sApp.unregisterReceiver(NOISY);
            }
            sNoisyRegistered = on;
        } catch (Exception e) {
            Log.w(TAG, "becoming-noisy receiver: " + e);
        }
    }

    // ---- cover art

    private static void loadArt(String url) {
        final String want = url;
        ART.execute(() -> {
            Bitmap bmp = null;
            try {
                byte[] data = read(want);
                if (data != null) bmp = decode(data, 768);
            } catch (Throwable e) {
                Log.w(TAG, "cover " + want + ": " + e);
            }
            final Bitmap got = bmp;
            MAIN.post(() -> {
                if (!want.equals(sCover) || got == null) return;
                sArt = got;
                pushMetadata();
                refresh();
            });
        });
    }

    private static byte[] read(String url) throws Exception {
        InputStream in;
        HttpURLConnection conn = null;
        if (url.startsWith("file://")) {
            in = new java.io.FileInputStream(Uri.parse(url).getPath());
        } else if (url.startsWith("http://") || url.startsWith("https://")) {
            conn = (HttpURLConnection) new URL(url).openConnection();
            conn.setConnectTimeout(10000);
            conn.setReadTimeout(15000);
            conn.setInstanceFollowRedirects(true);
            if (conn.getResponseCode() / 100 != 2) {
                conn.disconnect();
                return null;
            }
            in = conn.getInputStream();
        } else {
            return null;
        }
        try {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
                if (out.size() > 16 * 1024 * 1024) return null;
            }
            return out.toByteArray();
        } finally {
            in.close();
            if (conn != null) conn.disconnect();
        }
    }

    private static Bitmap decode(byte[] data, int max) {
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(data, 0, data.length, o);
        if (o.outWidth <= 0 || o.outHeight <= 0) return null;
        int sample = 1;
        while (o.outWidth / (sample * 2) >= max && o.outHeight / (sample * 2) >= max) sample *= 2;
        BitmapFactory.Options d = new BitmapFactory.Options();
        d.inSampleSize = sample;
        Bitmap b = BitmapFactory.decodeByteArray(data, 0, data.length, d);
        if (b == null) return null;
        int big = Math.max(b.getWidth(), b.getHeight());
        if (big > max) {
            float k = (float) max / big;
            Bitmap s = Bitmap.createScaledBitmap(b, Math.round(b.getWidth() * k), Math.round(b.getHeight() * k), true);
            if (s != b) b.recycle();
            b = s;
        }
        return b;
    }
}
