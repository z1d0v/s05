//! Local filesystem helpers for the Attach browser (`a`) and safe attachment
//! downloads (`d` -> `XDG_DOWNLOAD_DIR`/Downloads).

use std::fs;
use std::path::{Component, Path, PathBuf};

use sc_core::media::AttachEntry;

/// Resolve `$HOME` cleanly.
pub fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

/// Expand leading `~` or `~/...` against `home`.
pub fn expand_home(raw: &str, home: &Path) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// List visible (non-dot) entries in `dir`, sorting directories before files.
pub fn list_directory(dir: &Path) -> Vec<AttachEntry> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let name_os = item.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = item.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_dir() && !meta.is_file() {
            continue;
        }
        let is_dir = meta.is_dir();
        entries.push(AttachEntry {
            name: name.to_string(),
            path: path.to_string_lossy().to_string(),
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    entries
}

/// Complete a partial `/...` or `~/...` path against visible entries.
pub fn complete_path(query: &str, home: &Path) -> Option<String> {
    let trimmed = query.trim();
    let expanded = expand_home(trimmed, home);
    let (dir, prefix) = if trimmed.ends_with('/') {
        (expanded, String::new())
    } else {
        let parent = expanded.parent()?.to_path_buf();
        let pref = expanded
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (parent, pref)
    };
    let pick = list_directory(&dir)
        .into_iter()
        .find(|e| e.name.starts_with(&prefix))?;
    let shown = if trimmed.starts_with('~') {
        if let Ok(rel) = Path::new(&pick.path).strip_prefix(home) {
            format!("~/{}", rel.to_string_lossy().trim_start_matches('/'))
        } else {
            pick.path
        }
    } else {
        pick.path
    };
    if pick.is_dir {
        Some(format!("{}/", shown.trim_end_matches('/')))
    } else {
        Some(shown)
    }
}

/// Sanitize an untrusted attachment filename and allocate a non-colliding path
/// strictly inside `downloads_dir` (never following dangling symlinks or overwriting).
pub fn safe_download_destination(downloads_dir: &Path, untrusted_name: &str) -> PathBuf {
    let basename = Path::new(untrusted_name)
        .components()
        .filter_map(|c| match c {
            Component::Normal(os) => os.to_str(),
            _ => None,
        })
        .next_back()
        .unwrap_or("file");

    let cleaned: String = basename
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '\0')
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    let safe_name = if trimmed.is_empty() { "file" } else { trimmed };

    let candidate = downloads_dir.join(safe_name);
    if fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    let stem = Path::new(safe_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(safe_name).extension().and_then(|s| s.to_str());
    for n in 1u32..10_000 {
        let next_name = match ext {
            Some(e) => format!("{stem}-{n}.{e}"),
            None => format!("{stem}-{n}"),
        };
        let next = downloads_dir.join(next_name);
        if fs::symlink_metadata(&next).is_err() {
            return next;
        }
    }
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    match ext {
        Some(e) => downloads_dir.join(format!("{stem}-{unique}.{e}")),
        None => downloads_dir.join(format!("{stem}-{unique}")),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{expand_home, list_directory, safe_download_destination};

    #[test]
    fn sanitizes_traversal_avoids_overwrite_and_lists_dirs_first() {
        let root = std::env::temp_dir().join(format!("sc-attach-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(fs::create_dir_all(root.join("sub")).is_ok());
        assert!(fs::write(root.join(".hidden"), b"x").is_ok());
        assert!(fs::write(root.join("report.pdf"), b"hello").is_ok());

        let entries = list_directory(&root);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir && entries[0].name == "sub");
        assert!(!entries[1].is_dir && entries[1].name == "report.pdf");

        assert_eq!(expand_home("~/sub", &root), root.join("sub"));

        // Path traversal stripped cleanly.
        let dest = safe_download_destination(&root, "../../etc/passwd");
        assert_eq!(dest, root.join("passwd"));

        // Collision generates `-1` suffix.
        let dup = safe_download_destination(&root, "report.pdf");
        assert_eq!(dup, root.join("report-1.pdf"));

        let _ = fs::remove_dir_all(&root);
    }
}
