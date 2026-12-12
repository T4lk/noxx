package dev.noxx;

import android.app.Activity;
import android.app.Dialog;
import android.os.Handler;
import android.os.Looper;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.ValueCallback;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

/**
 * noxx's in-app sign-in page: a full-screen WebView over the app (SoundCloud, Spotify).
 *
 * <p>The WebView's cookie jar belongs to noxx, so once the site sets its session cookie noxx
 * can read it (HttpOnly ones too) and close the page. Called from Rust over JNI
 * (crates/noxx-android, module {@code weblogin}): {@link #start}, then poll {@link #result}
 * and {@link #isOpen}; {@link #cancel} on timeout. One sign-in at a time.</p>
 */
public final class NoxxWebLogin {
    private static final long POLL_MS = 500;

    /** Bumped per sign-in, so a late callback of an older one does nothing. */
    private static volatile int session;
    /** The cookie header once the wanted cookie is set; null before. */
    private static volatile String result;
    private static volatile boolean open;
    /** UI thread only. */
    private static Dialog dialog;

    /** The user agent the WebView sends (sites may tie their cookies to it). */
    public static String userAgent(Activity activity) {
        return WebSettings.getDefaultUserAgent(activity);
    }

    /**
     * Shows {@code url} and returns at once. Done once {@code cookieName} is set for
     * {@code cookieUrl}. Starts from an empty cookie jar, so every sign-in is a fresh one.
     */
    public static void start(final Activity activity, final String url, final String cookieUrl, final String cookieName) {
        final int id = ++session;
        result = null;
        open = true;
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                dismiss();
                final CookieManager cookies = CookieManager.getInstance();
                cookies.setAcceptCookie(true);
                cookies.removeAllCookies(new ValueCallback<Boolean>() {
                    @Override public void onReceiveValue(Boolean removed) {
                        if (id == session && open) {
                            show(activity, id, url, cookieUrl, cookieName);
                        }
                    }
                });
            }
        });
    }

    /** The cookie header once signed in, else null. */
    public static String result() {
        return result;
    }

    /** False once the page is closed (signed in, or the user went back). */
    public static boolean isOpen() {
        return open;
    }

    /** Closes the page (timeout). */
    public static void cancel(Activity activity) {
        session++;
        open = false;
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                dismiss();
            }
        });
    }

    private static void show(Activity activity, final int id, String url, final String cookieUrl, final String cookieName) {
        final WebView web = new WebView(activity);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        final CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptThirdPartyCookies(web, true);
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                // Stay on the web: no intent:// or app links (Spotify's "open in app" and the like).
                String scheme = request.getUrl().getScheme();
                return !("https".equals(scheme) || "http".equals(scheme));
            }
        });

        // Keep clear of the status and navigation bars (the app draws edge to edge).
        FrameLayout root = new FrameLayout(activity);
        root.setFitsSystemWindows(true);
        root.setBackgroundColor(0xFF070707);
        root.addView(web, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        final Dialog d = new Dialog(activity, android.R.style.Theme_DeviceDefault_NoActionBar);
        d.setContentView(root);
        d.setCancelable(true);
        d.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
            @Override public void onDismiss(android.content.DialogInterface di) {
                if (id == session) {
                    open = false;
                }
                web.stopLoading();
                web.destroy();
            }
        });
        // Back goes back in the page first; on its first page it closes the sign-in.
        d.setOnKeyListener(new android.content.DialogInterface.OnKeyListener() {
            @Override public boolean onKey(android.content.DialogInterface di, int code, android.view.KeyEvent e) {
                if (code == android.view.KeyEvent.KEYCODE_BACK && e.getAction() == android.view.KeyEvent.ACTION_UP && web.canGoBack()) {
                    web.goBack();
                    return true;
                }
                return code == android.view.KeyEvent.KEYCODE_BACK && e.getAction() == android.view.KeyEvent.ACTION_DOWN && web.canGoBack();
            }
        });
        dialog = d;
        d.show();
        web.loadUrl(url);

        final Handler handler = new Handler(Looper.getMainLooper());
        handler.postDelayed(new Runnable() {
            @Override public void run() {
                if (id != session || !open) {
                    return;
                }
                String header = cookies.getCookie(cookieUrl);
                if (has(header, cookieName)) {
                    cookies.flush();
                    // The result before `open` goes false: the poller reads them in that order.
                    result = header;
                    dismiss();
                    return;
                }
                handler.postDelayed(this, POLL_MS);
            }
        }, POLL_MS);
    }

    private static void dismiss() {
        Dialog d = dialog;
        dialog = null;
        if (d != null && d.isShowing()) {
            d.dismiss();
        }
    }

    private static boolean has(String header, String name) {
        if (header == null) {
            return false;
        }
        for (String part : header.split(";")) {
            String kv = part.trim();
            if (kv.startsWith(name + "=") && kv.length() > name.length() + 1) {
                return true;
            }
        }
        return false;
    }

    private NoxxWebLogin() {}
}
