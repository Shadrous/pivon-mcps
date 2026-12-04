use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Read;
use std::path::Path;

/// Default maximum input file size (50 MiB).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Default maximum decompressed size for a single archive entry (50 MiB).
pub const DEFAULT_MAX_ZIP_ENTRY_BYTES: u64 = 50 * 1024 * 1024;

/// Default maximum total decompressed bytes across all read archive entries (150 MiB).
pub const DEFAULT_MAX_ZIP_TOTAL_BYTES: u64 = 150 * 1024 * 1024;

/// Default maximum number of entries allowed in a zip archive.
pub const DEFAULT_MAX_ZIP_ENTRIES: usize = 10_000;

/// Verify that `path` exists, is a regular file, and does not exceed `max_bytes`.
/// Returns the file's byte size.
pub fn check_file_size(path: &Path, max_bytes: u64) -> Result<u64> {
    let meta = fs::metadata(path)
        .with_context(|| format!("Cannot access file '{}'", path.display()))?;
    if !meta.is_file() {
        bail!("'{}' is not a regular file.", path.display());
    }
    let size = meta.len();
    if size > max_bytes {
        bail!(
            "File '{}' is too large ({} bytes, limit {} bytes).",
            path.display(),
            size,
            max_bytes
        );
    }
    Ok(size)
}

/// Read from `reader` up to `max_bytes`, failing immediately if the stream
/// produces more than `max_bytes` (protects against zip-bombs / spoofed headers).
pub fn read_bounded<R: Read>(reader: R, max_bytes: u64, label: &str) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let limit = max_bytes.saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut buf)
        .with_context(|| format!("Failed reading {}", label))?;
    if buf.len() as u64 > max_bytes {
        bail!(
            "Decompressed size for {} exceeds safety limit of {} bytes (possible zip bomb).",
            label,
            max_bytes
        );
    }
    Ok(buf)
}

/// Truncate `text` safely on a UTF-8 character boundary to at most `max_chars`
/// characters, appending a `[truncated — ...]` footer when truncated.
pub fn truncate_utf8(text: &str, max_chars: usize, extra_hint: Option<&str>) -> String {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        return text.to_string();
    }

    let cutoff_byte = text
        .char_indices()
        .nth(max_chars)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let sliced = text[..cutoff_byte].trim_end();
    let shown_chars = sliced.chars().count();

    match extra_hint {
        Some(hint) if !hint.is_empty() => format!(
            "{}\n\n[truncated — showing {} of {} chars; {}]",
            sliced, shown_chars, total_chars, hint
        ),
        _ => format!(
            "{}\n\n[truncated — showing {} of {} chars]",
            sliced, shown_chars, total_chars
        ),
    }
}
