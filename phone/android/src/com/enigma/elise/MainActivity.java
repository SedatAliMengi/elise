package com.enigma.elise;

import android.app.Activity;
import android.content.SharedPreferences;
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
import org.json.JSONObject;

/** Shows the phone page (phone/src), which is packed inside the app. */
public class MainActivity extends Activity {
    /** A name reserved for this: never a real website. */
    private static final String HOST = "appassets.androidplatform.net";

    private final ExecutorService work = Executors.newFixedThreadPool(4);
    private Laptop laptop;
    private SharedPreferences store;
    private WebView web;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        laptop = new Laptop(getString(R.string.laptop));
        store = getSharedPreferences("elise", MODE_PRIVATE);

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

    /** What the page may ask of the app. Only the page inside the app is ever loaded. */
    private final class Bridge {
        @JavascriptInterface
        public void send(String id, String path, String key, String body) {
            if (!path.matches("/api/[a-z_]{1,40}")) return;
            work.execute(() -> {
                Laptop.Answer a = laptop.post(path, key, body);
                String js = "eliseAnswer(" + JSONObject.quote(id) + "," + a.status + "," + JSONObject.quote(a.body) + ")";
                runOnUiThread(() -> {
                    if (!isDestroyed()) web.evaluateJavascript(js, null);
                });
            });
        }

        @JavascriptInterface
        public void keep(String text) {
            store.edit().putString("waiting", text).commit();
        }

        @JavascriptInterface
        public String key() {
            return store.getString("key", "");
        }

        @JavascriptInterface
        public void setKey(String key) {
            store.edit().putString("key", key).commit();
        }

        @JavascriptInterface
        public String kept() {
            return store.getString("waiting", "");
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
