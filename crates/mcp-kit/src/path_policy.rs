use anyhow::{bail, Result};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Confines file access to an allowed root directory when `confine` is true,
/// while unconditionally blocking protected secret files even inside `root`.
#[derive(Debug, Clone)]
pub struct PathPolicy {
    root: PathBuf,
    confine: bool,
}

impl PathPolicy {
    /// Create a new `PathPolicy` rooted at `root`.
    pub fn new(root: PathBuf, confine: bool) -> Self {
        Self { root, confine }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn confine(&self) -> bool {
        self.confine
    }

    /// Resolve a user/model-supplied path for reading.
    ///
    /// - Rejects empty paths, NUL bytes, and device/UNC paths.
    /// - Relative paths resolve against `self.root`.
    /// - When `self.confine` is `true`, canonicalizes both `root` and the target
    ///   and blocks `..` traversals or symlinks that escape `root`.
    /// - Always blocks secret files (`.env*`, `.ssh`, private keys, keychains)
    ///   even inside `root` and even when `confine` is `false`.
    pub fn resolve_read(&self, raw: &str) -> Result<PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("Path cannot be empty.");
        }
        if trimmed.contains('\0') {
            bail!("Path contains an invalid NUL byte.");
        }
        if is_forbidden_device_or_unc_path(trimmed) {
            bail!(
                "Access denied: '{}' is a device or network UNC path, which is not allowed.",
                raw
            );
        }

        let canonical_root = self.canonical_root()?;
        let candidate = {
            let p = Path::new(trimmed);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                canonical_root.join(p)
            }
        };

        // Check raw candidate before canonicalization too so a symlink named `.env`
        // pointing elsewhere cannot slip past.
        if is_secret_path(&candidate) {
            bail!(
                "Access denied: '{}' matches a protected secret file pattern \
                 (.env*, .ssh, private keys, keychains), which is always blocked.",
                raw
            );
        }

        let resolved = canonicalize_best_effort(&candidate)?;

        if self.confine && !resolved.starts_with(&canonical_root) {
            bail!(
                "Access denied: '{}' is outside the allowed root directory '{}'.",
                raw,
                canonical_root.display()
            );
        }

        if is_secret_path(&resolved) {
            bail!(
                "Access denied: '{}' matches a protected secret file pattern \
                 (.env*, .ssh, private keys, keychains), which is always blocked.",
                raw
            );
        }

        Ok(resolved)
    }

    fn canonical_root(&self) -> Result<PathBuf> {
        fs::canonicalize(&self.root).map_err(|e| {
            anyhow::anyhow!(
                "Failed to resolve root directory '{}': {}",
                self.root.display(),
                e
            )
        })
    }
}

/// Returns `true` if `path` matches any protected secret directory, filename, or extension.
pub fn is_secret_path(path: &Path) -> bool {
    for component in path.components() {
        if let Component::Normal(segment) = component {
            let lower = segment.to_string_lossy().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                ".ssh" | ".aws" | ".gnupg" | "keychains" | ".env"
            ) || lower.starts_with(".env.")
            {
                return true;
            }
        }
    }

    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower == ".env"
            || lower.starts_with(".env.")
            || lower.starts_with("id_rsa")
            || lower.starts_with("id_ed25519")
            || lower.starts_with("id_ecdsa")
            || lower.starts_with("id_dsa")
        {
            return true;
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "pem" | "key" | "p12" | "pfx" | "keychain" | "keychain-db"
        ) {
            return true;
        }
    }

    false
}

fn is_forbidden_device_or_unc_path(raw: &str) -> bool {
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return true;
    }
    let normalized = raw.replace('\\', "/");
    normalized == "/dev" || normalized.starts_with("/dev/")
}

/// Canonicalize `path` if it exists; otherwise canonicalize the nearest existing
/// ancestor and lexically normalize the remaining components without allowing
/// `..` to escape above that ancestor.
fn canonicalize_best_effort(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path)
            .map_err(|e| anyhow::anyhow!("Failed to canonicalize '{}': {}", path.display(), e));
    }

    let mut current = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();

    while !current.exists() {
        let Some(file_name) = current.file_name() else {
            break;
        };
        tail.push(file_name.to_os_string());
        if !current.pop() {
            break;
        }
    }

    let base = if current.exists() {
        fs::canonicalize(&current).map_err(|e| {
            anyhow::anyhow!(
                "Failed to canonicalize ancestor '{}': {}",
                current.display(),
                e
            )
        })?
    } else {
        current
    };

    let mut combined = base;
    for part in tail.into_iter().rev() {
        let part_str = part.to_string_lossy();
        if part_str == "." {
            continue;
        } else if part_str == ".." {
            combined.pop();
        } else {
            combined.push(part);
        }
    }

    Ok(combined)
}
