package com.enigma.elise;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;
import org.json.JSONObject;

/** Shows the phone page (phone/src), which is packed inside the app. */
public class MainActivity extends Activity {
    /** A name reserved for this: never a real website. */
    private static final String HOST = "appassets.androidplatform.net";

    private final ExecutorService work = Executors.newFixedThreadPool(4);
    private WebView web;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (!Store.key(this).isEmpty()) SyncJob.schedule(this);
        Reminders.check(this);
        askToNotify();

        web = new WebView(this);
        web.setBackgroundColor(getColor(R.color.night));
        web.setOverScrollMode(View.OVER_SCROLL_NEVER);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        web.addJavascriptInterface(new Bridge(), "EliseApp");
        web.setWebViewClient(new Pages());

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(getColor(R.color.night));
        root.addView(web);
        // Clear of the clock, the camera hole, the bottom bar and the keyboard.
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            root.setOnApplyWindowInsetsListener((v, in) -> {
                Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            });
        }
        setContentView(root);
        web.loadUrl("https://" + HOST + "/index.html");
    }

    /** Back closes what is open on the page; with nothing open it leaves the app as it is. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (web.canGoBack()) web.goBack();
        else moveTaskToBack(true);
    }

    @Override
    protected void onDestroy() {
        work.shutdownNow();
        web.destroy();
        super.onDestroy();
    }

    /** Android asks once; the owner can change it in the phone's own settings. */
    private void askToNotify() {
        if (Build.VERSION.SDK_INT < 33 || Store.key(this).isEmpty()) return;
        String p = Manifest.permission.POST_NOTIFICATIONS;
        if (checkSelfPermission(p) != PackageManager.PERMISSION_GRANTED) requestPermissions(new String[] {p}, 1);
    }

    /** What the page may ask of the app (phone/src/store.ts). Only the page inside the app is ever loaded. */
    private final class Bridge {
        private void answer(String id, int status, String body) {
            String js = "eliseAnswer(" + JSONObject.quote(id) + "," + status + "," + JSONObject.quote(body) + ")";
            runOnUiThread(() -> {
                if (!isDestroyed()) web.evaluateJavascript(js, null);
            });
        }

        @JavascriptInterface
        public void sync(String id) {
            work.execute(() -> answer(id, Sync.run(getApplicationContext()), ""));
        }

        @JavascriptInterface
        public void pair(String id, String code) {
            work.execute(() -> {
                Laptop.Answer a = Laptop.pair("{\"code\":" + JSONObject.quote(code) + "}");
                try {
                    JSONObject j = new JSONObject(a.body);
                    if (j.getBoolean("ok")) {
                        Store.connect(getApplicationContext(), j.getString("result"));
                        SyncJob.schedule(getApplicationContext());
                        runOnUiThread(MainActivity.this::askToNotify);
                        answer(id, 200, "");
                    } else answer(id, 400, j.getString("error"));
                } catch (JSONException e) {
                    answer(id, 0, "");
                }
            });
        }

        @JavascriptInterface
        public String key() {
            return Store.key(MainActivity.this).isEmpty() ? "" : "yes"; // the page needs no more than that
        }

        @JavascriptInterface
        public String snapshot() {
            return Store.read(MainActivity.this, Store.SNAPSHOT);
        }

        @JavascriptInterface
        public String queue() {
            return Store.queue(MainActivity.this).toString();
        }

        @JavascriptInterface
        public int stamp() {
            return Store.stamp();
        }

        @JavascriptInterface
        public int push(String op) throws JSONException {
            int n = Store.push(MainActivity.this, op);
            SyncJob.somethingWaits(MainActivity.this);
            return n;
        }

        @JavascriptInterface
        public int swap(String old, String op) throws JSONException {
            return Store.swap(MainActivity.this, old, op);
        }

        @JavascriptInterface
        public void remind(String list) {
            Reminders.set(MainActivity.this, list);
        }

        @JavascriptInterface
        public String notes() {
            return Store.notes(MainActivity.this);
        }

        @JavascriptInterface
        public void clearNotes() {
            Store.prefs(MainActivity.this).edit().remove("notes").commit();
        }

        /** Ideas and notes kept by the first version of the app, until they are brought over. */
        @JavascriptInterface
        public String kept() {
            return Store.prefs(MainActivity.this).getString("waiting", "");
        }

        @JavascriptInterface
        public void keep(String text) {
            Store.prefs(MainActivity.this).edit().putString("waiting", text).commit();
        }
    }

    private final class Pages extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
            return true; // no page but her own
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            Map<String, String> h = new HashMap<>();
            h.put("Cache-Control", "no-store");
            h.put("X-Content-Type-Options", "nosniff");
            h.put("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'none'; base-uri 'none'; form-action 'none'");
            String path = r.getUrl().getPath();
            if (HOST.equals(r.getUrl().getHost()) && path != null && !path.contains("..")) {
                try {
                    return new WebResourceResponse(kind(path), "utf-8", 200, "OK", h, getAssets().open("page" + path));
                } catch (IOException e) {
                    // not one of hers
                }
            }
            return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found", h, new ByteArrayInputStream(new byte[0]));
        }
    }

    private static String kind(String path) {
        switch (path.substring(path.lastIndexOf('.') + 1)) {
            case "html": return "text/html";
            case "js": return "text/javascript";
            case "css": return "text/css";
            case "svg": return "image/svg+xml";
            case "png": return "image/png";
            case "woff2": return "font/woff2";
            case "woff": return "font/woff";
            case "webmanifest": return "application/manifest+json";
            default: return "application/octet-stream";
        }
    }
}
