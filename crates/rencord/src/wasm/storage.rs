//! Per-plugin storage: one blob per plugin in a directory, size-capped on write.

use std::fs;
use std::path::{Path, PathBuf};

/// Largest blob a plugin may save.
pub const STORAGE_CAP_BYTES: usize = 8 * 1024 * 1024;

fn storage_path(dir: &Path, plugin_id: &str) -> PathBuf {
    dir.join(format!("{plugin_id}.json"))
}

/// The plugin's saved blob, or an empty `Vec` if it is missing or unreadable.
pub fn load_storage(dir: &Path, plugin_id: &str) -> Vec<u8> {
    fs::read(storage_path(dir, plugin_id)).unwrap_or_default()
}

/// Replaces the plugin's blob. Oversized data is rejected before touching the disk, so the
/// previous blob survives.
pub fn save_storage(dir: &Path, plugin_id: &str, data: &[u8]) -> Result<(), String> {
    if data.len() > STORAGE_CAP_BYTES {
        return Err(format!(
            "storage for {plugin_id} is {} bytes, over the {STORAGE_CAP_BYTES}-byte cap",
            data.len()
        ));
    }
    fs::write(storage_path(dir, plugin_id), data).map_err(|e| e.to_string())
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
}
