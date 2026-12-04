//! Encrypted store, key custody, `wrap.bin`, keyring client, 13-word mnemonic,
//! safe unlink erasure, and XDG paths for `s05`.

pub mod custody;
pub mod database;
pub mod identity;
pub mod keyring;
pub mod mnemonic;
pub mod owned;
pub mod rewrap;
pub mod secret_crypto;
pub mod wrap;

use std::path::{Path, PathBuf};

/// Store ownership marker required before unlink will wipe a directory.
pub const STORE_MARKER: &str = ".s05-owned";

/// Secret Service attribute values for `s05`.
pub const KEYRING_APPLICATION: &str = "s05";
pub const KEYRING_PURPOSE: &str = "db-key";

/// Current store and settings format version.
pub const FORMAT_VERSION: u32 = 1;

/// Resolved XDG directories for `s05`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub store_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub downloads_dir: PathBuf,
}

fn absolute_override(value: Option<&str>) -> Option<PathBuf> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        Some(path)
    } else {
        None
    }
}

/// Resolve XDG directories from explicit environment values, honoring overrides
/// only when they are absolute paths.
pub fn resolve_paths(
    home: &Path,
    xdg_config_home: Option<&str>,
    xdg_data_home: Option<&str>,
    xdg_cache_home: Option<&str>,
    xdg_download_dir: Option<&str>,
    store_override: Option<&str>,
) -> AppPaths {
    let config_dir = absolute_override(xdg_config_home)
        .unwrap_or_else(|| home.join(".config"))
        .join("s05");
    let store_dir = absolute_override(store_override).unwrap_or_else(|| {
        absolute_override(xdg_data_home)
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join("s05")
            .join("store")
    });
    let cache_dir = absolute_override(xdg_cache_home)
        .unwrap_or_else(|| home.join(".cache"))
        .join("s05");
    let downloads_dir =
        absolute_override(xdg_download_dir).unwrap_or_else(|| home.join("Downloads"));
    AppPaths {
        config_dir,
        store_dir,
        cache_dir,
        downloads_dir,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::resolve_paths;

    #[test]
    fn xdg_overrides_apply_only_when_absolute() {
        let home = Path::new("/tmp/test-home");
        let paths = resolve_paths(
            home,
            Some("relative/config"),
            Some("/tmp/custom-data"),
            None,
            Some("relative/dl"),
            None,
        );
        assert_eq!(paths.config_dir, home.join(".config/s05"));
        assert_eq!(paths.store_dir, Path::new("/tmp/custom-data/s05/store"));
        assert_eq!(paths.cache_dir, home.join(".cache/s05"));
        assert_eq!(paths.downloads_dir, home.join("Downloads"));
    }
}
