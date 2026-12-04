pub mod docx;
pub mod pdf;
pub mod pptx;
pub mod spreadsheet;

use anyhow::{bail, Context, Result};
use mcp_kit::limits::{
    check_file_size, read_bounded, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_ZIP_ENTRIES,
    DEFAULT_MAX_ZIP_ENTRY_BYTES, DEFAULT_MAX_ZIP_TOTAL_BYTES,
};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

/// Supported office and PDF document formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentFormat {
    Xlsx,
    Xls,
    Ods,
    Docx,
    Pptx,
    Pdf,
}

impl DocumentFormat {
    /// Detect format from file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Result<Self> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "xlsx" | "xlsm" => Ok(Self::Xlsx),
            "xls" => Ok(Self::Xls),
            "ods" => Ok(Self::Ods),
            "docx" => Ok(Self::Docx),
            "pptx" => Ok(Self::Pptx),
            "pdf" => Ok(Self::Pdf),
            "" => bail!(
                "Unsupported file '{}': missing file extension. Supported: .xlsx, .xls, .ods, .docx, .pptx, .pdf.",
                path.display()
            ),
            other => bail!(
                "Unsupported format '.{}' for '{}'. Supported: .xlsx, .xls, .ods, .docx, .pptx, .pdf.",
                other,
                path.display()
            ),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Xlsx => "XLSX",
            Self::Xls => "XLS",
            Self::Ods => "ODS",
            Self::Docx => "DOCX",
            Self::Pptx => "PPTX",
            Self::Pdf => "PDF",
        }
    }

    pub fn unit_noun_plural(self) -> &'static str {
        match self {
            Self::Xlsx | Self::Xls | Self::Ods => "sheets",
            Self::Docx => "sections",
            Self::Pptx => "slides",
            Self::Pdf => "pages",
        }
    }

    pub fn is_spreadsheet(self) -> bool {
        matches!(self, Self::Xlsx | Self::Xls | Self::Ods)
    }
}

/// A single logical unit of a parsed document (page, slide, sheet, or section).
#[derive(Debug, Clone)]
pub struct DocumentUnit {
    /// 1-based for pages/slides/sheets, 0-based for DOCX sections.
    pub index: usize,
    pub title: String,
    /// `(rows, cols)` for spreadsheets.
    pub dimensions: Option<(usize, usize)>,
    /// Full Markdown/text content of this unit.
    pub content: String,
    /// Row-by-row Markdown/text lines for spreadsheets (1-indexed via `index + 1`).
    pub rows: Vec<String>,
}

/// Unified parsed representation of any supported document.
#[derive(Debug, Clone)]
pub struct ParsedDocument {
    pub format: DocumentFormat,
    pub file_size: u64,
    pub units: Vec<DocumentUnit>,
    pub notes: Vec<String>,
}

impl ParsedDocument {
    pub fn estimated_chars(&self) -> usize {
        self.units.iter().map(|u| u.content.chars().count()).sum()
    }
}

/// Parse a validated, size-checked document from disk.
pub fn parse_document(path: &Path) -> Result<ParsedDocument> {
    let format = DocumentFormat::from_path(path)?;
    let file_size = check_file_size(path, DEFAULT_MAX_FILE_BYTES)?;

    match format {
        DocumentFormat::Xlsx | DocumentFormat::Xls | DocumentFormat::Ods => {
            spreadsheet::parse(path, format, file_size)
        }
        DocumentFormat::Docx => docx::parse(path, file_size),
        DocumentFormat::Pptx => pptx::parse(path, file_size),
        DocumentFormat::Pdf => pdf::parse(path, file_size),
    }
}

/// Open a ZIP archive with entry-count and total-decompressed-size tracking.
pub(crate) fn open_safe_zip(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open archive '{}'", path.display()))?;
    let archive = ZipArchive::new(file)
        .with_context(|| format!("Invalid ZIP archive '{}'", path.display()))?;
    if archive.len() > DEFAULT_MAX_ZIP_ENTRIES {
        bail!(
            "Archive '{}' contains {} entries (limit {}).",
            path.display(),
            archive.len(),
            DEFAULT_MAX_ZIP_ENTRIES
        );
    }
    Ok(archive)
}

/// Read a named entry from a ZIP archive with per-entry and cumulative size caps.
pub(crate) fn read_zip_entry_opt(
    archive: &mut ZipArchive<File>,
    name: &str,
    total_bytes: &mut u64,
) -> Result<Option<String>> {
    let entry = match archive.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(anyhow::anyhow!("Failed to read zip entry '{}': {}", name, e)),
    };
    let bytes = read_bounded(entry, DEFAULT_MAX_ZIP_ENTRY_BYTES, name)?;
    *total_bytes = total_bytes.saturating_add(bytes.len() as u64);
    if *total_bytes > DEFAULT_MAX_ZIP_TOTAL_BYTES {
        bail!(
            "Cumulative decompressed archive size exceeds safety limit of {} bytes.",
            DEFAULT_MAX_ZIP_TOTAL_BYTES
        );
    }
    let text = String::from_utf8(bytes)
        .with_context(|| format!("Zip entry '{}' is not valid UTF-8", name))?;
    Ok(Some(text))
}

/// Pre-validate a ZIP archive's entry count, per-entry decompressed size, and
/// cumulative decompressed size in O(1) memory before passing to external parsers.
pub(crate) fn validate_zip_archive(path: &Path) -> Result<()> {
    let mut archive = open_safe_zip(path)?;
    let mut total_bytes = 0u64;
    let mut buf = [0u8; 8192];

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .with_context(|| format!("Failed to open zip entry #{} in '{}'", i, path.display()))?;
        let name = entry.name().to_string();
        let mut entry_bytes = 0u64;

        loop {
            let n = entry
                .read(&mut buf)
                .with_context(|| format!("Failed reading zip entry '{}'", name))?;
            if n == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(n as u64);
            if entry_bytes > DEFAULT_MAX_ZIP_ENTRY_BYTES {
                bail!(
                    "Decompressed size for '{}' exceeds safety limit of {} bytes (possible zip bomb).",
                    name,
                    DEFAULT_MAX_ZIP_ENTRY_BYTES
                );
            }
            total_bytes = total_bytes.saturating_add(n as u64);
            if total_bytes > DEFAULT_MAX_ZIP_TOTAL_BYTES {
                bail!(
                    "Cumulative decompressed archive size exceeds safety limit of {} bytes (possible zip bomb).",
                    DEFAULT_MAX_ZIP_TOTAL_BYTES
                );
            }
        }
    }

    Ok(())
}
