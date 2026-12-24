//! Image clips on disk: the copied picture and a small preview, named by clip
//! id, in an owner-only folder beside the database. They are not encrypted
//! and can't be checked for secrets, which is why keeping them is opt-in.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Larger copies aren't kept.
pub const MAX_BYTES: usize = 25 * 1024 * 1024;
pub const PREVIEW_EDGE: u32 = 640;

pub fn dir(store: &Path) -> PathBuf {
    store.join("images")
}

pub fn original(store: &Path, id: &str) -> PathBuf {
    dir(store).join(format!("{id}.png"))
}

pub fn preview(store: &Path, id: &str) -> PathBuf {
    dir(store).join(format!("{id}.preview.png"))
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Couldn't keep the image: {e}");
    let parent = path.parent().ok_or("Couldn't keep the image.")?;
    std::fs::create_dir_all(parent).map_err(fail)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(fail)
}

/// Removes pictures whose clip is gone.
pub fn sweep(store: &Path, live: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir(store)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let id = name.to_string_lossy();
        if !id.split('.').next().is_some_and(|id| live.contains(id)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweeping_keeps_only_live_pictures_owner_only() {
        let store = std::env::temp_dir().join(format!("mouthpiece-media-{}", uuid::Uuid::new_v4()));
        for id in ["keep", "gone"] {
            write(&original(&store, id), b"x").unwrap();
            write(&preview(&store, id), b"x").unwrap();
        }
        sweep(&store, &HashSet::from(["keep".to_string()]));
        assert!(original(&store, "keep").exists() && preview(&store, "keep").exists());
        assert!(!original(&store, "gone").exists() && !preview(&store, "gone").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(original(&store, "keep"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(store);
    }
}
