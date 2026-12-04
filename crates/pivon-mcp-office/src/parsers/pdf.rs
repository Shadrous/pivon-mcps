use super::{DocumentFormat, DocumentUnit, ParsedDocument};
use anyhow::{Context, Result};
use lopdf::Document;
use std::path::Path;

const SCANNED_PDF_MIN_NON_WS_CHARS: usize = 10;

pub fn parse(path: &Path, file_size: u64) -> Result<ParsedDocument> {
    let doc = Document::load(path)
        .with_context(|| format!("Failed to parse PDF '{}'", path.display()))?;

    let pages = doc.get_pages();
    let mut units = Vec::with_capacity(pages.len());
    let mut total_non_ws = 0usize;

    for &page_num in pages.keys() {
        let raw = doc.extract_text(&[page_num]).unwrap_or_default();
        let cleaned = normalize_pdf_text(&raw);
        total_non_ws += cleaned.chars().filter(|c| !c.is_whitespace()).count();

        let title = cleaned
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| {
                let mut s: String = l.chars().take(60).collect();
                if l.chars().count() > 60 {
                    s.push_str("...");
                }
                s
            })
            .unwrap_or_else(|| format!("Page {}", page_num));

        units.push(DocumentUnit {
            index: page_num as usize,
            title,
            dimensions: None,
            content: cleaned,
            rows: Vec::new(),
        });
    }

    let mut notes = Vec::new();
    if !pages.is_empty() && total_non_ws < SCANNED_PDF_MIN_NON_WS_CHARS {
        notes.push(
            "This PDF appears to be scanned or image-only with no extractable text layer. \
             OCR is required to read its contents."
                .to_string(),
        );
    }

    Ok(ParsedDocument {
        format: DocumentFormat::Pdf,
        file_size,
        units,
        notes,
    })
}

fn normalize_pdf_text(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_string()
}
