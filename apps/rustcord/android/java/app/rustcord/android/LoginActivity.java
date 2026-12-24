package app.rustcord.android;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebView;
import android.webkit.WebViewClient;

/**
 * Login screen: Discord's real login page (discord.com/login) in a WebView.
 * The user enters their own credentials (password, 2FA, captcha, QR: all
 * handled by Discord's page). When the session exists, the token is read
 * from the page's localStorage and handed to UiBridge, which encrypts it
 * with Android Keystore. No credential ever passes through Rust code.
 */
public final class LoginActivity extends Activity {

    private WebView web;
    private boolean saved;

    private final class Bridge {
        @JavascriptInterface
        public void log(String msg) {
            android.util.Log.i("RustCordLogin", String.valueOf(msg));
        }

        @JavascriptInterface
        public void onToken(String token) {
            android.util.Log.i("RustCordLogin", "onToken len=" + (token == null ? 0 : token.length()));
            if (token == null || token.length() < 16) {
                return;
            }
            saved = true;
            UiBridge.secureSave(token.trim());
            UiBridge.setLoginState("done");
            android.util.Log.i("RustCordLogin", "token saved, loadback len=" + UiBridge.secureLoad().length());
            try {
                UiBridge.nativeTokenReady();
            } catch (Throwable t) {
                android.util.Log.e("RustCordLogin", "nativeTokenReady failed", t);
            }
            runOnUiThread(() -> finish());
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        // Every attempt starts with no session, like the desktop login page.
        try {
            WebStorage.getInstance().deleteAllData();
        } catch (Exception ignored) {
        }

        web = new WebView(this);
        web.setBackgroundColor(Color.parseColor("#313338"));
        web.setLayoutParams(new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT));

        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setDatabaseEnabled(true);
        s.setLoadWithOverviewMode(true);
        s.setUseWideViewPort(true);
        s.setUserAgentString("Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
                + "AppleWebKit/537.36 (KHTML, like Gecko) "
                + "Chrome/140.0.0.0 Safari/537.36");

        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onPermissionRequest(PermissionRequest request) {
                // The WebView gets the microphone only if Android granted it
                // to the app (the native voice path uses the same permission).
                boolean ok = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO)
                        == android.content.pm.PackageManager.PERMISSION_GRANTED;
                String[] wanted = request.getResources();
                java.util.List<String> grant = new java.util.ArrayList<>();
                for (String r : wanted) {
                    if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(r) && ok) {
                        grant.add(r);
                    }
                    if (PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(r) && ok) {
                        grant.add(r);
                    }
                }
                if (grant.isEmpty()) {
                    request.deny();
                } else {
                    request.grant(grant.toArray(new String[0]));
                }
            }
        });
        web.setWebViewClient(new WebViewClient() {
            // Install the login-response hook before the page's own scripts
            // run (same protocol as the desktop login: the token arrives in
            // the /auth/login (or /auth/mfa/*) response body).
            @Override
            public void onPageStarted(WebView view, String url, android.graphics.Bitmap favicon) {
                super.onPageStarted(view, url, favicon);
                String host = Uri.parse(url).getHost();
                if (host == null || !(host.equals("discord.com") || host.endsWith(".discord.com"))) {
                    return;
                }
                view.evaluateJavascript(
                        "(function(){if(window.__rcHook)return;window.__rcHook=1;"
                                + "function grab(t){try{var j=JSON.parse(t);if(j&&typeof j.token==='string'&&j.token.length>16){RustCordBridge.log('hook captured token');RustCordBridge.onToken(j.token);}}catch(e){}}"
                                + "var OF=window.fetch;"
                                + "if(OF){window.fetch=function(){var p=OF.apply(this,arguments);try{var u=arguments[0];var url=(u&&u.url)||u;if(typeof url==='string'&&/\\/auth\\/(login|mfa)/.test(url)){p.then(function(r){try{r.clone().text().then(grab);}catch(e){}});}}catch(e){}return p;};}"
                                + "var OX=XMLHttpRequest.prototype.open,OS=XMLHttpRequest.prototype.send;"
                                + "XMLHttpRequest.prototype.open=function(m,u){this.__rcUrl=u;return OX.apply(this,arguments);};"
                                + "XMLHttpRequest.prototype.send=function(){try{if(this.__rcUrl&&/\\/auth\\/(login|mfa)/.test(this.__rcUrl)){var s=this;s.addEventListener('load',function(){grab(s.responseText);});}}catch(e){}return OS.apply(this,arguments);};"
                                + "RustCordBridge.log('hook installed');})()",
                        null);
            }
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri url = request.getUrl();
                String host = url.getHost();
                if (host != null && (host.equals("discord.com") || host.endsWith(".discord.com")
                        || host.equals("hcaptcha.com") || host.endsWith(".hcaptcha.com"))) {
                    return false;
                }
                try {
                    Intent intent = new Intent(Intent.ACTION_VIEW, url);
                    startActivity(intent);
                } catch (Exception ignored) {
                }
                return true;
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, String url) {
                Uri u = Uri.parse(url);
                String host = u.getHost();
                return host == null || !(host.equals("discord.com") || host.endsWith(".discord.com")
                        || host.endsWith("hcaptcha.com"));
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                String host = Uri.parse(url).getHost();
                if (host == null || !(host.equals("discord.com") || host.endsWith(".discord.com"))) {
                    return;
                }
                // Centre the login form on tall screens (desktop-like card).
                view.evaluateJavascript(
                        "(function(){try{"
                                + "var p=document.querySelector('input[type=password]');"
                                + "if(!p) return;"
                                + "var el=p; for(var i=0;i<5&&el.parentElement;i++) el=el.parentElement;"
                                + "el.style.transform='translateY(17vh)';"
                                + "}catch(e){}})()",
                        null);
                // Watch for the session token: Discord web keeps it in
                // localStorage['token'] (JSON string). Hand it over when it appears.
                view.evaluateJavascript(
                        "(function(){"
                                + "if(window.__rustcordWatch) return; window.__rustcordWatch=1;"
                                + "window.__rustcordTimer=setInterval(function(){"
                                + "try{var t=localStorage.getItem('token');"
                                + "if(t){var v=JSON.parse(t);"
                                + "if(typeof v==='string'&&v.length>16){"
                                + "clearInterval(window.__rustcordTimer);"
                                + "RustCordBridge.onToken(v);}}"
                                + "}catch(e){}},700);"
                                + "})()",
                        null);
            }
        });
        web.addJavascriptInterface(new Bridge(), "RustCordBridge");

        setContentView(web);
        web.loadUrl("https://discord.com/login");
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) {
            web.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        if (!saved) {
            UiBridge.setLoginState("cancelled");
        }
        if (web != null) {
            web.setVisibility(View.GONE);
            web.removeAllViews();
            web.destroy();
            web = null;
        }
        // Leave no session behind in the WebView.
        try {
            WebStorage.getInstance().deleteAllData();
        } catch (Exception ignored) {
        }
        super.onDestroy();
    }
}
