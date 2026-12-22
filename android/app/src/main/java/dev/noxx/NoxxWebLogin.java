package dev.noxx;

import android.app.Activity;
import android.app.Dialog;
import android.content.DialogInterface;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.graphics.Bitmap;
import android.util.Log;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceResponse;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * noxx's in-app sign-in page: a full-screen WebView over the app (SoundCloud, Spotify).
 *
 * <p>The WebView's cookie jar belongs to noxx, so once the site sets its session cookie noxx
 * can read it (HttpOnly ones too) and close the page. Called from Rust over JNI
 * (crates/noxx-android, module {@code weblogin}): {@link #start}, then poll {@link #result},
 * {@link #handedOff} and {@link #isOpen}; {@link #cancel} on timeout. One sign-in at a time.</p>
 *
 * <p>Nothing of the site stays behind: its cookies and storage are cleared when the page closes,
 * however that happens. noxx keeps the login it took over in its own data folder.</p>
 *
 * <p>Logs (tag {@code noxx-weblogin}) name pages and cookies, never their values or queries.</p>
 */
public final class NoxxWebLogin {
    private static final String TAG = "noxx-weblogin";
    private static final long POLL_MS = 500;

    /** Bumped per sign-in, so a late callback of an older one does nothing. */
    private static volatile int session;
    /** The cookie headers once the wanted cookie is set; null before. */
    private static volatile String result;
    /** The host the page tried to open that must continue in the browser; null before. */
    private static volatile String handedOff;
    private static volatile boolean open;
    /** UI thread only. */
    private static Dialog dialog;
    /** The current sign-in's hand-off hosts. UI thread only. */
    private static List<String> handOffHosts = new ArrayList<>();

    /**
     * The user agent the page uses: the WebView's own without the {@code ; wv} marker and
     * {@code Version/4.0} (so sites treat it as Chrome), or a desktop Chrome one for the
     * desktop site.
     */
    public static String userAgent(Activity activity, boolean desktop) {
        String ua = WebSettings.getDefaultUserAgent(activity);
        if (desktop) {
            Matcher m = Pattern.compile("Chrome/([0-9.]+)").matcher(ua);
            String chrome = m.find() ? m.group(1).replaceAll("^(\\d+)\\..*$", "$1") + ".0.0.0" : "131.0.0.0";
            return "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/" + chrome + " Safari/537.36";
        }
        return ua.replace("; wv)", ")").replace(" Version/4.0", "");
    }

    /**
     * Shows {@code url} and returns at once. Done once {@code cookieName} is set for one of
     * {@code cookieUrls} (comma-separated). A main-frame navigation to one of
     * {@code handOffHosts} (comma-separated, may be empty) closes the page instead and is
     * reported by {@link #handedOff}. Starts from an empty cookie jar, so every sign-in is a
     * fresh one.
     */
    public static void start(final Activity activity, final String url, final String cookieUrls, final String cookieName,
                             final String userAgent, final String handOffHosts) {
        final int id = ++session;
        result = null;
        handedOff = null;
        open = true;
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                dismiss();
                final CookieManager cookies = CookieManager.getInstance();
                cookies.setAcceptCookie(true);
                cookies.removeAllCookies(new ValueCallback<Boolean>() {
                    @Override public void onReceiveValue(Boolean removed) {
                        if (id == session && open) {
                            show(activity, id, url, split(cookieUrls), cookieName, userAgent, split(handOffHosts));
                        }
                    }
                });
            }
        });
    }

    /** The cookie headers once signed in, else null. */
    public static String result() {
        return result;
    }

    /** The hand-off host once the page went to one, else null. */
    public static String handedOff() {
        return handedOff;
    }

    /** False once the page is closed (signed in, handed off, or the user went back). */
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

    private static void show(Activity activity, final int id, String url, final List<String> cookieUrls, final String cookieName,
                             String userAgent, final List<String> handOff) {
        handOffHosts = handOff;
        final WebView web = new WebView(activity);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        // A desktop site lays out for a wide window: let it zoom out to the screen.
        s.setUseWideViewPort(true);
        s.setLoadWithOverviewMode(true);
        s.setBuiltInZoomControls(true);
        s.setDisplayZoomControls(false);
        if (userAgent != null && !userAgent.isEmpty()) {
            s.setUserAgentString(userAgent);
        }
        // "Continue with Google" and the like open a popup (window.open): let the page ask for
        // one, then see where it goes (onCreateWindow below).
        s.setSupportMultipleWindows(true);
        s.setJavaScriptCanOpenWindowsAutomatically(true);
        final CookieManager cookies = CookieManager.getInstance();
        cookies.setAcceptThirdPartyCookies(web, true);
        web.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onCreateWindow(final WebView view, boolean dialog, boolean user, Message resultMsg) {
                Log.i(TAG, "popup requested (user gesture " + user + ")");
                // A throwaway WebView that only learns the popup's first real URL: a hand-off
                // host closes the sign-in for the browser; anything else opens in the page.
                final WebView popup = new WebView(view.getContext());
                popup.getSettings().setJavaScriptEnabled(true);
                popup.setWebViewClient(new WebViewClient() {
                    private boolean decided;

                    private boolean decide(Uri u) {
                        String scheme = u.getScheme();
                        if (decided || !("https".equals(scheme) || "http".equals(scheme))) {
                            return !decided && !"about".equals(scheme);
                        }
                        decided = true;
                        Log.i(TAG, "popup goes to " + u.getHost() + u.getPath());
                        if (!handOffTo(id, u.getHost())) {
                            view.loadUrl(u.toString());
                        }
                        popup.stopLoading();
                        popup.post(new Runnable() {
                            @Override public void run() {
                                popup.destroy();
                            }
                        });
                        return true;
                    }

                    @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest request) {
                        return decide(request.getUrl());
                    }

                    @Override public void onPageStarted(WebView v, String url, Bitmap favicon) {
                        decide(Uri.parse(url));
                    }
                });
                WebView.WebViewTransport transport = (WebView.WebViewTransport) resultMsg.obj;
                transport.setWebView(popup);
                resultMsg.sendToTarget();
                return true;
            }
        });
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri u = request.getUrl();
                String scheme = u.getScheme();
                if (request.isForMainFrame() && handOffTo(id, u.getHost())) {
                    return true;
                }
                // Stay on the web: no intent:// or app links (Spotify's "open in app" and the like).
                return !("https".equals(scheme) || "http".equals(scheme));
            }

            @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                // Diagnostics: which identity-provider frames and requests a page makes (host and
                // path only). Doesn't change the request.
                Uri u = request.getUrl();
                String host = u.getHost();
                if (host != null && (host.endsWith("google.com") || host.endsWith("apple.com") || host.endsWith("facebook.com"))) {
                    Log.i(TAG, (request.isForMainFrame() ? "main " : "sub ") + host + u.getPath());
                }
                return null;
            }

            @Override public void onPageFinished(WebView view, String page) {
                if (id != session) {
                    return;
                }
                Uri u = Uri.parse(page);
                StringBuilder names = new StringBuilder();
                for (String cu : cookieUrls) {
                    names.append(' ').append(Uri.parse(cu).getHost()).append('=').append(cookieNames(cookies.getCookie(cu)));
                }
                Log.i(TAG, "page " + u.getHost() + u.getPath() + "; cookies" + names);
                // Storage key names only, to see where a site keeps its login.
                view.evaluateJavascript(
                    "(function(){try{return 'localStorage '+Object.keys(localStorage).join(',')+'; document.cookie '+document.cookie.split(';').map(function(c){return c.split('=')[0].trim()}).join(',')}catch(e){return 'storage n/a'}})()",
                    new ValueCallback<String>() {
                        @Override public void onReceiveValue(String v) {
                            Log.i(TAG, "storage on " + Uri.parse(page).getHost() + ": " + v);
                        }
                    });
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
        d.setOnDismissListener(new DialogInterface.OnDismissListener() {
            @Override public void onDismiss(DialogInterface di) {
                if (id == session) {
                    open = false;
                }
                web.stopLoading();
                web.destroy();
                forget();
            }
        });
        // Back goes back in the page first; on its first page it closes the sign-in.
        d.setOnKeyListener(new DialogInterface.OnKeyListener() {
            @Override public boolean onKey(DialogInterface di, int code, KeyEvent e) {
                if (code != KeyEvent.KEYCODE_BACK || !web.canGoBack()) {
                    return false;
                }
                if (e.getAction() == KeyEvent.ACTION_UP) {
                    web.goBack();
                }
                return true;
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
                StringBuilder all = new StringBuilder();
                for (String cu : cookieUrls) {
                    String h = cookies.getCookie(cu);
                    if (h != null && !h.isEmpty()) {
                        if (all.length() > 0) {
                            all.append("; ");
                        }
                        all.append(h);
                    }
                }
                if (has(all.toString(), cookieName)) {
                    Log.i(TAG, "signed in (" + cookieName + " set)");
                    // The result before `open` goes false: the poller reads them in that order.
                    result = all.toString();
                    dismiss();
                    return;
                }
                handler.postDelayed(this, POLL_MS);
            }
        }, POLL_MS);
    }

    /** Closes the sign-in for the browser when {@code host} is a hand-off host. UI thread. */
    private static boolean handOffTo(int id, String host) {
        if (host == null || !handOffHosts.contains(host.toLowerCase())) {
            return false;
        }
        Log.i(TAG, "hand off: " + host);
        if (id == session) {
            handedOff = host;
            dismiss();
        }
        return true;
    }

    /** Wipes what the pages kept on the phone. Nothing else in noxx uses a WebView. A sign-in that
     *  starts meanwhile clears again before it loads its page. */
    private static void forget() {
        WebStorage.getInstance().deleteAllData();
        final CookieManager cookies = CookieManager.getInstance();
        cookies.removeAllCookies(new ValueCallback<Boolean>() {
            @Override public void onReceiveValue(Boolean removed) {
                cookies.flush();
            }
        });
    }

    private static void dismiss() {
        Dialog d = dialog;
        dialog = null;
        if (d != null && d.isShowing()) {
            d.dismiss();
        }
    }

    private static List<String> split(String list) {
        List<String> out = new ArrayList<>();
        if (list != null) {
            for (String p : list.split(",")) {
                String t = p.trim().toLowerCase();
                if (!t.isEmpty()) {
                    out.add(t);
                }
            }
        }
        return out;
    }

    private static String cookieNames(String header) {
        if (header == null || header.isEmpty()) {
            return "[]";
        }
        StringBuilder b = new StringBuilder("[");
        for (String part : header.split(";")) {
            int eq = part.indexOf('=');
            String name = (eq < 0 ? part : part.substring(0, eq)).trim();
            if (b.length() > 1) {
                b.append(',');
            }
            b.append(name);
        }
        return b.append(']').toString();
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
