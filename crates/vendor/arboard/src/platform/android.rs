//! RustCord Android: the system clipboard's text through `UiBridge`
//! (`ClipboardManager` on the Java side). Android's clipboard has no RGBA
//! image or file list, so those answer `ContentNotAvailable`.

use crate::common::Error;
#[cfg(feature = "image-data")]
use crate::common::ImageData;
use jni::objects::{JObject, JString, JValue};
use std::borrow::Cow;
use std::path::Path;

fn with_env<R>(f: impl FnOnce(&mut jni::JNIEnv) -> Option<R>) -> Option<R> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let r = f(&mut env);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    r
}

pub(crate) struct Clipboard;

impl Clipboard {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Clipboard)
    }
}

pub(crate) struct Get<'a> {
    _clipboard: &'a mut Clipboard,
}

impl<'a> Get<'a> {
    pub(crate) fn new(clipboard: &'a mut Clipboard) -> Self {
        Get { _clipboard: clipboard }
    }

    pub(crate) fn text(self) -> Result<String, Error> {
        let text = with_env(|env| {
            let v = env
                .call_static_method(
                    "app/rustcord/android/UiBridge",
                    "clipGet",
                    "()Ljava/lang/String;",
                    &[],
                )
                .ok()?;
            let obj = v.l().ok()?;
            if obj.is_null() {
                return None;
            }
            let s = JString::from(obj);
            let s: String = env.get_string(&s).ok()?.into();
            Some(s)
        });
        match text {
            Some(t) if !t.is_empty() => Ok(t.replace("\r\n", "\n")),
            _ => Err(Error::ContentNotAvailable),
        }
    }

    #[cfg(feature = "image-data")]
    pub(crate) fn image(self) -> Result<ImageData<'static>, Error> {
        Err(Error::ContentNotAvailable)
    }

    pub(crate) fn html(self) -> Result<String, Error> {
        Err(Error::ContentNotAvailable)
    }

    pub(crate) fn file_list(self) -> Result<Vec<std::path::PathBuf>, Error> {
        Err(Error::ContentNotAvailable)
    }
}

pub(crate) struct Set<'a> {
    _clipboard: &'a mut Clipboard,
}

impl<'a> Set<'a> {
    pub(crate) fn new(clipboard: &'a mut Clipboard) -> Self {
        Set { _clipboard: clipboard }
    }

    pub(crate) fn text(self, text: Cow<'_, str>) -> Result<(), Error> {
        let ok = with_env(|env| {
            let s = env.new_string(text.as_ref()).ok()?;
            env.call_static_method(
                "app/rustcord/android/UiBridge",
                "clipSet",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&s)],
            )
            .ok()?;
            Some(())
        });
        ok.ok_or(Error::ClipboardNotSupported)
    }

    pub(crate) fn html(
        self,
        _html: Cow<'_, str>,
        _alt_text: Option<Cow<'_, str>>,
    ) -> Result<(), Error> {
        Err(Error::ContentNotAvailable)
    }

    #[cfg(feature = "image-data")]
    pub(crate) fn image(self, _image: ImageData) -> Result<(), Error> {
        Err(Error::ContentNotAvailable)
    }

    pub(crate) fn file_list(self, _file_list: &[impl AsRef<Path>]) -> Result<(), Error> {
        Err(Error::ContentNotAvailable)
    }
}

pub(crate) struct Clear<'a> {
    _clipboard: &'a mut Clipboard,
}

impl<'a> Clear<'a> {
    pub(crate) fn new(clipboard: &'a mut Clipboard) -> Self {
        Clear { _clipboard: clipboard }
    }

    pub(crate) fn clear(self) -> Result<(), Error> {
        let ok = with_env(|env| {
            let s = env.new_string("").ok()?;
            env.call_static_method(
                "app/rustcord/android/UiBridge",
                "clipSet",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&s)],
            )
            .ok()?;
            Some(())
        });
        ok.ok_or(Error::ClipboardNotSupported)
    }
}
