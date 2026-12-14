//! Per-plugin storage: one blob per plugin in a directory, size-capped on write and on read.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Largest blob a plugin may save.
pub const STORAGE_CAP_BYTES: usize = 8 * 1024 * 1024;

/// Whether `plugin_id` can name a file directly inside the storage directory. Ids come from
/// plugin manifests, so they are rejected rather than rewritten: separators, NUL, and `:`
/// (a Windows drive prefix or alternate-stream marker) can all escape the directory, and
/// `.`/`..` name the directory itself or its parent.
fn is_valid_plugin_id(plugin_id: &str) -> bool {
    !plugin_id.is_empty()
        && !plugin_id.contains(['/', '\\', '\0', ':'])
        && plugin_id != "."
        && plugin_id != ".."
}

fn storage_path(dir: &Path, plugin_id: &str) -> PathBuf {
    dir.join(format!("{plugin_id}.json"))
}

/// The plugin's saved blob, or an empty `Vec` if the id is invalid, the file is missing or
/// unreadable, or the file is larger than the cap (it can only have been written outside
/// `save_storage`, and is not loaded).
pub fn load_storage(dir: &Path, plugin_id: &str) -> Vec<u8> {
    if !is_valid_plugin_id(plugin_id) {
        return Vec::new();
    }
    let Ok(file) = File::open(storage_path(dir, plugin_id)) else {
        return Vec::new();
    };
    // Read at most one byte past the cap, so an oversized file is detected without reading
    // all of it, even if it grew after any earlier size check.
    let mut data = Vec::new();
    let read = file.take(STORAGE_CAP_BYTES as u64 + 1).read_to_end(&mut data);
    if read.is_err() || data.len() > STORAGE_CAP_BYTES {
        return Vec::new();
    }
    data
}

/// Replaces the plugin's blob. The data is written and synced to a temp file in the same
/// directory, then renamed over the real file, so a crash leaves either the old blob or the
/// new one. Invalid ids and oversized data are rejected before anything touches the disk.
pub fn save_storage(dir: &Path, plugin_id: &str, data: &[u8]) -> Result<(), String> {
    if !is_valid_plugin_id(plugin_id) {
        return Err(format!("invalid plugin id {plugin_id:?}"));
    }
    if data.len() > STORAGE_CAP_BYTES {
        return Err(format!(
            "storage for {plugin_id} is {} bytes, over the {STORAGE_CAP_BYTES}-byte cap",
            data.len()
        ));
    }
    let path = storage_path(dir, plugin_id);
    let tmp = dir.join(format!("{plugin_id}.json.tmp"));
    let result = write_synced(&tmp, data).and_then(|()| fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| e.to_string())
}

fn write_synced(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(data)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::process;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A scratch directory under the OS temp dir, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tempdir() -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("rencord-storage-{}-{n}", process::id()));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    #[test]
    fn storage_round_trips_through_save_and_load() {
        let dir = tempdir();
        save_storage(dir.path(), "demo", b"hello").unwrap();
        assert_eq!(load_storage(dir.path(), "demo"), b"hello");
    }

    #[test]
    fn storage_over_the_cap_is_rejected_and_old_data_kept() {
        let dir = tempdir();
        save_storage(dir.path(), "demo", b"hello").unwrap();
        let huge = vec![0u8; STORAGE_CAP_BYTES + 1];
        assert!(save_storage(dir.path(), "demo", &huge).is_err());
        assert_eq!(load_storage(dir.path(), "demo"), b"hello");
    }

    #[test]
    fn traversal_ids_are_rejected_and_write_nothing_outside_the_directory() {
        let dir = tempdir();
        let escape = format!("../rencord-escape-{}", process::id());
        let outside = dir.path().parent().unwrap().join(format!("{escape}.json"));

        assert!(save_storage(dir.path(), &escape, b"evil").is_err());
        assert!(!outside.exists());
        assert!(load_storage(dir.path(), &escape).is_empty());
    }

    #[test]
    fn invalid_ids_are_all_rejected() {
        let dir = tempdir();
        for id in ["", ".", "..", "../evil", "a/b", "a\\b", "a\0b", "C:evil", "a:stream"] {
            assert!(save_storage(dir.path(), id, b"x").is_err(), "saved with id {id:?}");
            assert!(load_storage(dir.path(), id).is_empty(), "loaded with id {id:?}");
        }
        // Nothing was written into the directory under any of those ids.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_leftover_temp_file_does_not_block_or_leak_into_saves() {
        let dir = tempdir();
        fs::write(dir.path().join("demo.json.tmp"), b"half-written").unwrap();
        save_storage(dir.path(), "demo", b"fresh").unwrap();
        assert_eq!(load_storage(dir.path(), "demo"), b"fresh");
        assert!(!dir.path().join("demo.json.tmp").exists());
    }

    #[test]
    fn a_file_over_the_cap_on_disk_loads_as_empty() {
        let dir = tempdir();
        fs::write(dir.path().join("demo.json"), vec![7u8; STORAGE_CAP_BYTES + 1]).unwrap();
        assert!(load_storage(dir.path(), "demo").is_empty());
    }
}
