package app.rustcord.android;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.JavascriptInterface;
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
        public void onToken(String token) {
            if (token == null || token.length() < 16) {
                return;
            }
            saved = true;
            UiBridge.secureSave(token.trim());
            UiBridge.setLoginState("done");
            try {
                UiBridge.nativeTokenReady();
            } catch (Throwable ignored) {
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

        web.setWebChromeClient(new WebChromeClient());
        web.setWebViewClient(new WebViewClient() {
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
