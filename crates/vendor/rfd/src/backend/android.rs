//! RustCord Android: rfd's dialogs through the Java layer (`UiBridge.pick`).
//! The system file picker / folder picker / save dialog is opened by
//! `MainActivity`; the chosen documents are copied into the app's cache and
//! their paths returned here. Cancel gives an empty list.

use crate::backend::{
    AsyncFilePickerDialogImpl, AsyncFileSaveDialogImpl, AsyncFolderPickerDialogImpl,
    AsyncMessageDialogImpl, FilePickerDialogImpl, FileSaveDialogImpl, FolderPickerDialogImpl,
    MessageDialogImpl,
};
use crate::file_dialog::FileDialog;
use crate::message_dialog::{MessageDialog, MessageDialogResult};
use jni::objects::{JObject, JObjectArray, JString, JValue};
use std::path::PathBuf;

/// kind: 0 = open file(s), 1 = save file, 2 = folder.
fn pick_paths(dialog: &FileDialog, kind: i32, multiple: bool) -> Vec<PathBuf> {
    let exts: Vec<String> =
        dialog.filters.iter().flat_map(|f| f.extensions.iter().cloned()).collect();
    let title = dialog.title.clone().unwrap_or_default();
    let name = dialog.file_name.clone().unwrap_or_default();
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else { return Vec::new() };
    let Ok(mut env) = vm.attach_current_thread() else { return Vec::new() };
    let result = (|| -> Option<Vec<String>> {
        let jtitle = env.new_string(title).ok()?;
        let jname = env.new_string(name).ok()?;
        let empty = JObject::null();
        let jexts =
            env.new_object_array(exts.len() as i32, "java/lang/String", &empty).ok()?;
        for (i, e) in exts.iter().enumerate() {
            let s = env.new_string(e).ok()?;
            env.set_object_array_element(&jexts, i as i32, &s).ok()?;
        }
        let value = env
            .call_static_method(
                "app/rustcord/android/UiBridge",
                "pick",
                "(IZLjava/lang/String;Ljava/lang/String;[Ljava/lang/String;)[Ljava/lang/String;",
                &[
                    JValue::Int(kind),
                    JValue::Bool(multiple as u8),
                    JValue::Object(&jtitle),
                    JValue::Object(&jname),
                    JValue::Object(&jexts),
                ],
            )
            .ok()?;
        let arr = value.l().ok()?;
        if arr.is_null() {
            return Some(Vec::new());
        }
        let arr = JObjectArray::from(arr);
        let len = env.get_array_length(&arr).ok()?;
        let mut out = Vec::with_capacity(len as usize);
        for i in 0..len {
            let s = env.get_object_array_element(&arr, i).ok()?;
            let s = JString::from(s);
            let s: String = env.get_string(&s).ok()?.into();
            if !s.is_empty() {
                out.push(s);
            }
        }
        Some(out)
    })();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result.unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

impl FilePickerDialogImpl for FileDialog {
    fn pick_file(self) -> Option<PathBuf> {
        pick_paths(&self, 0, false).into_iter().next()
    }
    fn pick_files(self) -> Option<Vec<PathBuf>> {
        let v = pick_paths(&self, 0, true);
        if v.is_empty() {
            None
        } else {
            Some(v)
        }
    }
}

impl FileSaveDialogImpl for FileDialog {
    fn save_file(self) -> Option<PathBuf> {
        pick_paths(&self, 1, false).into_iter().next()
    }
}

impl FolderPickerDialogImpl for FileDialog {
    fn pick_folder(self) -> Option<PathBuf> {
        pick_paths(&self, 2, false).into_iter().next()
    }
    fn pick_folders(self) -> Option<Vec<PathBuf>> {
        let v = pick_paths(&self, 2, true);
        if v.is_empty() {
            None
        } else {
            Some(v)
        }
    }
}

impl AsyncFilePickerDialogImpl for FileDialog {
    fn pick_file_async(self) -> crate::backend::DialogFutureType<Option<crate::FileHandle>> {
        Box::pin(async move { self.pick_file().map(crate::FileHandle::from) })
    }
    fn pick_files_async(
        self,
    ) -> crate::backend::DialogFutureType<Option<Vec<crate::FileHandle>>> {
        Box::pin(async move {
            self.pick_files().map(|v| v.into_iter().map(crate::FileHandle::from).collect())
        })
    }
}

impl AsyncFileSaveDialogImpl for FileDialog {
    fn save_file_async(self) -> crate::backend::DialogFutureType<Option<crate::FileHandle>> {
        Box::pin(async move { self.save_file().map(crate::FileHandle::from) })
    }
}

impl AsyncFolderPickerDialogImpl for FileDialog {
    fn pick_folder_async(self) -> crate::backend::DialogFutureType<Option<crate::FileHandle>> {
        Box::pin(async move { self.pick_folder().map(crate::FileHandle::from) })
    }
    fn pick_folders_async(
        self,
    ) -> crate::backend::DialogFutureType<Option<Vec<crate::FileHandle>>> {
        Box::pin(async move {
            self.pick_folders().map(|v| v.into_iter().map(crate::FileHandle::from).collect())
        })
    }
}

impl MessageDialogImpl for MessageDialog {
    fn show(self) -> MessageDialogResult {
        MessageDialogResult::Cancel
    }
}

impl AsyncMessageDialogImpl for MessageDialog {
    fn show_async(self) -> crate::backend::DialogFutureType<MessageDialogResult> {
        Box::pin(async move { self.show() })
    }
}
