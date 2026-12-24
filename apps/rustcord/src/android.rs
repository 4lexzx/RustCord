//! Android entry point: `android_main` is what `android.app.NativeActivity`
//! calls from `librustcord.so`. It sets the app's internal folders first
//! (Android has no `directories` folders), then starts the same RustCord as
//! the desktop program, with the mobile layout (`ui/mobile`).
//!
//! Android-only glue (insets, keyboard bridge, background, back button, login
//! WebView, key store) is reached from here through JNI into the small Java
//! layer in `apps/rustcord/android/`.

use eframe::egui;
use jni::objects::{JClass, JIntArray, JObject, JString, JValue};
use jni::JavaVM;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};
use winit::platform::android::activity::AndroidApp;

/// Last window insets in physical pixels: left, top, right, bottom (system
/// bars, cutout and the soft keyboard), updated by `UiBridge.nativeInsetsChanged`.
static INSETS: [AtomicI32; 4] = [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)];

/// Loads the Android app's internal folders, starts logging, the network
/// thread, the saved session and the window.
///
/// `android-activity` declares this as an `extern "Rust"` function, so the
/// default Rust ABI is required (not `extern "C"`).
#[no_mangle]
pub fn android_main(app: AndroidApp) {
    // 1. Folders before anything reads or writes one.
    let data = app.internal_data_path().unwrap_or_else(|| PathBuf::from("/data/local/tmp/rustcord"));
    let config = data.join("config");
    let cache = data.join("cache");
    crate::paths::set_android_dirs(config.clone(), cache.clone());
    crate::cache::make_folders_private();

    // 2. Logging (stderr when redirected to logcat, and <config>/rustcord.log).
    crate::diagnostics::tune_allocator();
    crate::diagnostics::init();
    log::info!("android_main: data dir {}", data.display());
    crate::i18n::init();

    // 3. Demo or real session. Demo only when explicitly requested
    // (`adb shell am start ... --ez demo true`); the launcher icon now goes
    // through the real login (phase 2): a saved session token (encrypted by
    // Android Keystore, via `accounts`) reconnects directly, and with none
    // saved the native Discord login WebView opens first and this thread
    // waits for its result before the window starts.
    let demo_extra = jni_support::demo_extra();
    let demo = demo_extra == Some(true);
    log::info!("android_main: demo={} (intent extra: {:?})", demo, demo_extra);
    // No saved session: the window opens on the app's login screen, whose
    // button opens the native Discord login WebView (`ui/login.rs`). The
    // token arrives through `nativeTokenReady` and `RustCord::update` starts
    // the session. (Blocking here instead would deadlock: the main activity
    // does not finish creating until this thread starts the event loop, so
    // a login launched from the main thread could never run.)
    if !demo && saved_token().is_none() {
        log::info!("android_main: no saved session; login screen will offer the Discord login page");
    }

    // 4. Network thread and saved session in the background, as on the desktop.
    let backend = crate::backend::Backend::spawn(demo);
    let launch = crate::app::Launch::begin(&backend, demo);

    // 5. Window insets as they are right now (the listener updates them when
    //    the keyboard opens or the system bars change).
    jni_support::with_env(|env, activity| {
        jni_support::refresh_insets(env, activity);
        Some(())
    });
    log::info!("android_main: initial insets {:?}", insets_px());

    let viewport = egui::ViewportBuilder::default()
        .with_title(if demo { "RustCord (demo)" } else { "RustCord" })
        .with_inner_size([1080.0, 2340.0]);
    let options = eframe::NativeOptions {
        viewport,
        event_loop_builder: Some(Box::new(move |builder| {
            use winit::platform::android::EventLoopBuilderExtAndroid;
            builder.with_android_app(app);
        })),
        ..Default::default()
    };
    let result = eframe::run_native(
        "RustCord",
        options,
        Box::new(move |cc| Ok(Box::new(crate::app::RustCord::new(cc, demo, backend, launch)))),
    );
    match &result {
        Ok(()) => log::info!("RustCord exited normally"),
        Err(e) => log::error!("RustCord exited with an error: {e}"),
    }
}

/// The saved session token (decrypted by Android Keystore on the Java side),
/// or `None` when nobody has logged in yet on this device.
pub fn saved_token() -> Option<String> {
    jni_support::secure_load().filter(|t| !t.is_empty())
}

/// Encrypts and keeps a session token (see `saved_token`).
pub fn secure_save(token: &str) {
    jni_support::secure_save(token);
}

/// Deletes the saved session token (logout).
pub fn secure_clear() {
    let _ = jni_support::with_env(|env, activity| {
        jni_support::ui_static(env, activity, "secureClear", "()V", &[])?;
        Some(())
    });
}

/// Asks for the microphone permission (voice channels).
pub fn request_mic_permission() {
    jni_support::request_mic();
}

/// Set by `UiBridge.nativeTokenReady` when the login WebView hands over a
/// session token; consumed by `RustCord::update` on the login screen.
static TOKEN_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The egui context (set from `RustCord::new`), to wake the UI from Java.
static APP_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Records the app's egui context so Java-thread events can wake it.
pub fn note_context(ctx: egui::Context) {
    let _ = APP_CTX.set(ctx);
}

/// Wakes the UI (from a Java thread).
pub fn request_repaint() {
    if let Some(ctx) = APP_CTX.get() {
        ctx.request_repaint();
    }
}

/// Whether the login WebView just delivered a token (consumes the flag).
pub fn take_token_ready() -> bool {
    TOKEN_READY.swap(false, Ordering::Relaxed)
}

/// Opens the native Discord login WebView (from the login screen's button).
pub fn open_login() {
    jni_support::set_login_state("pending");
    jni_support::start_login();
}

/// `UiBridge.nativeTokenReady()`: the login page handed over its token.
#[no_mangle]
pub extern "system" fn Java_app_rustcord_android_UiBridge_nativeTokenReady(_env: jni::JNIEnv, _class: JClass) {
    TOKEN_READY.store(true, Ordering::Relaxed);
    request_repaint();
    crate::ui::mobile::request_repaint();
}

/// Re-reads the activity's current window insets (called periodically from
/// the UI thread; the Java listener is a best-effort instant update).
pub fn refresh_insets_now() {
    jni_support::with_env(|env, activity| {
        jni_support::refresh_insets(env, activity);
        Some(())
    });
}

/// Opens a web link in the system browser (`UiBridge.openUrl`).
pub fn open_url(url: &str) -> bool {
    jni_support::open_url(url)
}

/// The window insets in physical pixels: `[left, top, right, bottom]`.
pub fn insets_px() -> [i32; 4] {
    [
        INSETS[0].load(Ordering::Relaxed),
        INSETS[1].load(Ordering::Relaxed),
        INSETS[2].load(Ordering::Relaxed),
        INSETS[3].load(Ordering::Relaxed),
    ]
}

/// The window insets in egui points (dp), ready for a `Margin`.
pub fn insets_dp(ctx: &egui::Context) -> egui::Margin {
    let [l, t, r, b] = insets_px();
    let ppp = ctx.pixels_per_point().max(0.5);
    egui::Margin { left: l as f32 / ppp, right: r as f32 / ppp, top: t as f32 / ppp, bottom: b as f32 / ppp }
}

/// `MainActivity.nativeHandleBack()`: the Back button or gesture. True when
/// the mobile UI used it (left the chat or the member list).
#[no_mangle]
pub extern "system" fn Java_app_rustcord_android_MainActivity_nativeHandleBack(_env: jni::JNIEnv, _class: JClass) -> jni::sys::jboolean {
    if crate::ui::mobile::handle_back() {
        jni::sys::JNI_TRUE
    } else {
        jni::sys::JNI_FALSE
    }
}

/// `UiBridge.nativeInsetsChanged()`: the system bars or the keyboard moved.
#[no_mangle]
pub extern "system" fn Java_app_rustcord_android_UiBridge_nativeInsetsChanged(mut env: jni::JNIEnv, class: JClass) {
    jni_support::refresh_insets_class(&mut env, &class);
    crate::ui::mobile::request_repaint();
}

/// JNI calls into the Java layer (`UiBridge`, `KeyboardBridge`, `LoginActivity`).
pub mod jni_support {
    use super::*;

    /// Runs `f` with a JNI env attached to this thread and the activity object.
    pub fn with_env<R>(f: impl FnOnce(&mut jni::JNIEnv, &JObject) -> Option<R>) -> Option<R> {
        let ctx = ndk_context::android_context();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
        let r = f(&mut env, &activity);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        r
    }

    /// The `UiBridge` class. `find_class` alone fails from the native thread
    /// `android-activity` runs `android_main` on (its class loader cannot see
    /// the app's dex), which made the intent extra and the window insets read
    /// as empty. Loading through the activity's own class loader fixes that.
    pub fn ui_class<'local, 'a>(env: &mut jni::JNIEnv<'local>, activity: &JObject<'a>) -> Option<JClass<'local>> {
        if let Ok(c) = env.find_class("app/rustcord/android/UiBridge") {
            return Some(c);
        }
        let _ = env.exception_clear();
        let loader = env.call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[]).ok()?.l().ok()?;
        if loader.is_null() {
            return None;
        }
        let name = env.new_string("app.rustcord.android.UiBridge").ok()?;
        let cls = env
            .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])
            .ok()?
            .l()
            .ok()?;
        if cls.is_null() {
            return None;
        }
        Some(JClass::from(cls))
    }

    /// Calls a static method on `app.rustcord.android.UiBridge` (class already
    /// resolved, e.g. the `JClass` the JVM passes to a native entry point).
    pub fn ui_static_class<'local, 'c, 'obj_ref>(
        env: &mut jni::JNIEnv<'local>,
        class: &JClass<'c>,
        name: &str,
        sig: &str,
        args: &[JValue<'local, 'obj_ref>],
    ) -> Option<jni::objects::JValueOwned<'local>> {
        env.call_static_method(class, name, sig, args).ok()
    }

    /// Calls a static method on `app.rustcord.android.UiBridge`.
    pub fn ui_static<'local, 'a, 'obj_ref>(
        env: &mut jni::JNIEnv<'local>,
        activity: &JObject<'a>,
        name: &str,
        sig: &str,
        args: &[JValue<'local, 'obj_ref>],
    ) -> Option<jni::objects::JValueOwned<'local>> {
        let class = ui_class(env, activity)?;
        ui_static_class(env, &class, name, sig, args)
    }

    /// `UiBridge.insets()`: copies the activity's current insets into `INSETS`.
    /// Called from the Java UI thread (listener) or with an attached thread.
    pub fn refresh_insets<'local, 'a>(env: &mut jni::JNIEnv<'local>, activity: &JObject<'a>) {
        let Some(class) = ui_class(env, activity) else { return };
        refresh_insets_class(env, &class);
    }

    /// Same, with the `UiBridge` class the JVM handed to the native entry point.
    pub fn refresh_insets_class<'local, 'c>(env: &mut jni::JNIEnv<'local>, class: &JClass<'c>) {
        let Some(v) = ui_static_class(env, class, "insets", "()[I", &[]) else { return };
        let Ok(obj) = v.l() else { return };
        if obj.is_null() {
            return;
        }
        let arr = JIntArray::from(obj);
        let mut buf = [0i32; 4];
        if env.get_int_array_region(&arr, 0, &mut buf).is_ok() {
            let before = super::insets_px();
            for (slot, value) in INSETS.iter().zip(buf) {
                slot.store(value, Ordering::Relaxed);
            }
            if before != buf {
                log::info!("android: insets now {:?}", buf);
            }
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
        }
    }

    /// `UiBridge.demoRequested()`: the `demo` extra of the launch intent.
    pub fn demo_extra() -> Option<bool> {
        with_env(|env, activity| ui_static(env, activity, "demoRequested", "()Z", &[])?.z().ok())
    }

    /// `UiBridge.openUrl(url)`.
    pub fn open_url(url: &str) -> bool {
        with_env(|env, activity| {
            let s = env.new_string(url).ok()?;
            ui_static(env, activity, "openUrl", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
            Some(true)
        })
        .unwrap_or(false)
    }

    /// `UiBridge.clipGet()`: the clipboard's text, if any.
    pub fn clip_get() -> Option<String> {
        with_env(|env, activity| {
            let v = ui_static(env, activity, "clipGet", "()Ljava/lang/String;", &[])?;
            let obj = v.l().ok()?;
            if obj.is_null() {
                return None;
            }
            let s = JString::from(obj);
            let s: String = env.get_string(&s).ok()?.into();
            Some(s)
        })
    }

    /// `UiBridge.secureSave(token)`: encrypts with Android Keystore.
    pub fn secure_save(token: &str) {
        let _ = with_env(|env, activity| {
            let s = env.new_string(token).ok()?;
            ui_static(env, activity, "secureSave", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
            Some(())
        });
    }

    /// `UiBridge.secureLoad()`: the decrypted session token ("" when none).
    pub fn secure_load() -> Option<String> {
        with_env(|env, activity| {
            let v = ui_static(env, activity, "secureLoad", "()Ljava/lang/String;", &[])?;
            let obj = v.l().ok()?;
            if obj.is_null() {
                return None;
            }
            let s = JString::from(obj);
            let s: String = env.get_string(&s).ok()?.into();
            Some(s)
        })
    }

    /// `UiBridge.setLoginState(state)`.
    pub fn set_login_state(state: &str) {
        let _ = with_env(|env, activity| {
            let s = env.new_string(state).ok()?;
            ui_static(env, activity, "setLoginState", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
            Some(())
        });
    }

    /// `UiBridge.loginState()`: "pending" / "done" / "cancelled".
    pub fn login_state() -> Option<String> {
        with_env(|env, activity| {
            let v = ui_static(env, activity, "loginState", "()Ljava/lang/String;", &[])?;
            let obj = v.l().ok()?;
            if obj.is_null() {
                return None;
            }
            let s = JString::from(obj);
            let s: String = env.get_string(&s).ok()?.into();
            Some(s)
        })
    }

    /// `UiBridge.startLogin()`: opens the Discord login WebView.
    pub fn start_login() {
        let ok = with_env(|env, activity| {
            ui_static(env, activity, "startLogin", "()V", &[])?;
            Some(())
        });
        log::info!("android: startLogin JNI call -> {:?}", ok.map(|_| "ok"));
    }

    /// `UiBridge.requestMic()`: asks for the microphone permission.
    pub fn request_mic() {
        let _ = with_env(|env, activity| {
            ui_static(env, activity, "requestMic", "()V", &[])?;
            Some(())
        });
    }

    /// `UiBridge.finishMain()`: closes the main activity.
    pub fn finish_main() {
        let _ = with_env(|env, activity| {
            ui_static(env, activity, "finishMain", "()V", &[])?;
            Some(())
        });
    }

    /// `UiBridge.clipSet(text)`.
    pub fn clip_set(text: &str) -> bool {
        with_env(|env, activity| {
            let s = env.new_string(text).ok()?;
            ui_static(env, activity, "clipSet", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
            Some(true)
        })
        .unwrap_or(false)
    }
}
