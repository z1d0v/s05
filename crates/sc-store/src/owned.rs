//! Safe store erasure for Unlink.
//!
//! Never erases `~/.config/Session`, `Session Desktop`, `session.db`, system
//! roots, `$HOME`, symlinks (even with trailing `/`), or any directory lacking
//! `.session-cli-owned`. Deletes `.session-cli-owned` last so failures can retry.

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::STORE_MARKER;

/// Errors returned when refusing or failing to erase a store directory.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EraseError {
    #[error("Refusing to erase a database this program does not own.")]
    Foreign,
    #[error("The account store path is a symlink.")]
    Symlink,
    #[error("Refusing to erase a directory this app does not own.")]
    NotOwned,
    #[error("The account store could not be cleared.")]
    Io,
}

/// Strip trailing `/` characters (keeping root `"/"` intact) so POSIX
/// `lstat`/`symlink_metadata` cannot dereference a symlinked directory path.
fn strip_trailing_slashes(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(trimmed)
    }
}

/// Returns true if a path targets Session Desktop or any foreign database.
pub fn is_foreign_session_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('\\', "/");
    normalized == "/"
        || normalized.contains("/.config/Session")
        || normalized.contains("/Session Desktop")
        || normalized.ends_with("/session.db")
}

fn is_too_broad(real_path: &Path) -> bool {
    let mut banned: Vec<PathBuf> = vec![
        PathBuf::from("/"),
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/home"),
        std::env::temp_dir(),
    ];
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            banned.push(PathBuf::from(home));
        }
    }
    banned.iter().any(|b| {
        let canon = fs::canonicalize(b).unwrap_or_else(|_| b.clone());
        real_path == canon
    })
}

/// Verify that `root` is a real, non-symlink, app-owned directory (containing
/// `.session-cli-owned`) safe to erase. Returns `Ok(Some(real_path))` when
/// erasable, `Ok(None)` if `root` does not exist.
pub fn verify_owned_store(root: &Path) -> Result<Option<(PathBuf, PathBuf)>, EraseError> {
    let clean = strip_trailing_slashes(root);
    if is_foreign_session_path(&clean) {
        return Err(EraseError::Foreign);
    }
    let meta = match fs::symlink_metadata(&clean) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(EraseError::Io),
    };
    if meta.file_type().is_symlink() {
        return Err(EraseError::Symlink);
    }
    if !meta.is_dir() {
        return Err(EraseError::Io);
    }
    let root_real = fs::canonicalize(&clean).map_err(|_| EraseError::Io)?;
    if is_foreign_session_path(&root_real) || is_too_broad(&root_real) {
        return Err(EraseError::Foreign);
    }

    let marker = clean.join(STORE_MARKER);
    let marker_ok = fs::symlink_metadata(&marker)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false);
    if !marker_ok {
        return Err(EraseError::NotOwned);
    }
    Ok(Some((clean, root_real)))
}

/// Delete all children inside an app-owned store directory.
/// Symlinks are unlinked without following their targets.
/// `.session-cli-owned` is deleted last so partial failures remain retryable.
pub fn erase_owned_store(root: &Path) -> Result<bool, EraseError> {
    let Some((clean, root_real)) = verify_owned_store(root)? else {
        return Ok(false);
    };
    remove_children(&clean, &root_real, true)?;
    let marker = clean.join(STORE_MARKER);
    if marker.exists() {
        fs::remove_file(&marker).map_err(|_| EraseError::Io)?;
    }
    Ok(true)
}

fn remove_children(dir: &Path, root_real: &Path, skip_marker: bool) -> Result<(), EraseError> {
    let entries = fs::read_dir(dir).map_err(|_| EraseError::Io)?;
    for entry in entries {
        let entry = entry.map_err(|_| EraseError::Io)?;
        if skip_marker && entry.file_name() == STORE_MARKER {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|_| EraseError::Io)?;
        if meta.file_type().is_symlink() {
            fs::remove_file(&path).map_err(|_| EraseError::Io)?;
            continue;
        }
        let real = fs::canonicalize(&path).map_err(|_| EraseError::Io)?;
        if !real.starts_with(root_real) {
            return Err(EraseError::Foreign);
        }
        if meta.is_dir() {
            remove_children(&path, root_real, false)?;
            fs::remove_dir(&path).map_err(|_| EraseError::Io)?;
        } else {
            fs::remove_file(&path).map_err(|_| EraseError::Io)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{erase_owned_store, is_foreign_session_path, EraseError};
    use crate::STORE_MARKER;

    #[test]
    fn refuses_session_desktop_unowned_and_trailing_slash_symlinks() {
        assert!(is_foreign_session_path(Path::new(
            "/tmp/fake/.config/Session"
        )));
        assert_eq!(
            erase_owned_store(Path::new("/tmp/fake/.config/Session")),
            Err(EraseError::Foreign)
        );
        assert_eq!(
            erase_owned_store(Path::new("/tmp")),
            Err(EraseError::Foreign)
        );

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sc-owned-{}-{nanos}", std::process::id()));
        let link = std::env::temp_dir().join(format!("sc-link-{}-{nanos}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("db.sqlite"), b"data");
        assert_eq!(erase_owned_store(&dir), Err(EraseError::NotOwned));

        let _ = fs::write(dir.join(STORE_MARKER), b"session-cli store\n");
        let _ = symlink(&dir, &link);
        // Trailing slash on symlink MUST still be rejected as Symlink!
        let with_slash = Path::new(&format!("{}/", link.display())).to_path_buf();
        assert_eq!(erase_owned_store(&with_slash), Err(EraseError::Symlink));
        let _ = fs::remove_file(&link);

        assert_eq!(erase_owned_store(&dir), Ok(true));
        assert!(!dir.join("db.sqlite").exists());
        assert!(!dir.join(STORE_MARKER).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
