use crate::parsers::{parse_document, DocumentFormat, DocumentUnit, ParsedDocument};
use anyhow::{bail, Result};
use mcp_kit::limits::truncate_utf8;
use mcp_kit::path_policy::PathPolicy;
use mcp_kit::protocol::{error_codes, McpToolCallResult, McpToolInfo};
use mcp_kit::server::ToolHandler;
use serde_json::{json, Value};

const DEFAULT_MAX_CHARS: usize = 6_000;
const HARD_MAX_CHARS: usize = 12_000;
const DEFAULT_MAX_MATCHES: usize = 20;
const HARD_MAX_MATCHES: usize = 50;
const DEFAULT_SPREADSHEET_ROWS: usize = 50;
const DEFAULT_PDF_PAGES: usize = 3;
const DEFAULT_PPTX_SLIDES: usize = 5;

pub struct OfficeHandler {
    policy: PathPolicy,
}

impl OfficeHandler {
    pub fn new(policy: PathPolicy) -> Self {
        Self { policy }
    }

    fn load_doc(&self, raw_path: &str) -> Result<ParsedDocument> {
        let resolved = self.policy.resolve_read(raw_path)?;
        parse_document(&resolved)
    }

    fn inspect_document(&self, args: &Value) -> Result<String> {
        let path = required_str(args, "path")?;
        let doc = self.load_doc(path)?;

        let mut out = String::new();
        out.push_str(&format!("Format: {}\n", doc.format.label()));
        out.push_str(&format!(
            "File size: {} bytes ({:.1} KiB)\n",
            doc.file_size,
            doc.file_size as f64 / 1024.0
        ));
        out.push_str(&format!(
            "Count: {} {}\n",
            doc.units.len(),
            doc.format.unit_noun_plural()
        ));
        out.push_str(&format!("Estimated chars: {}\n", doc.estimated_chars()));

        for note in &doc.notes {
            out.push_str(&format!("\nNote: {}\n", note));
        }

        out.push_str("\nOutline:\n");
        if doc.units.is_empty() {
            out.push_str("  (empty document)\n");
        } else {
            for unit in &doc.units {
                match doc.format {
                    DocumentFormat::Xlsx | DocumentFormat::Xls | DocumentFormat::Ods => {
                        let (r, c) = unit.dimensions.unwrap_or((0, 0));
                        out.push_str(&format!(
                            "  - sheet:{} ({} rows x {} cols)\n",
                            unit.title, r, c
                        ));
                    }
                    DocumentFormat::Docx => {
                        out.push_str(&format!("  - section:{}: {}\n", unit.index, unit.title));
                    }
                    DocumentFormat::Pptx => {
                        out.push_str(&format!("  - Slide {}: {}\n", unit.index, unit.title));
                    }
                    DocumentFormat::Pdf => {
                        out.push_str(&format!("  - Page {}: {}\n", unit.index, unit.title));
                    }
                }
            }
        }

        if let Some(default_sel) = default_selector_for(&doc) {
            out.push_str(&format!("\nSuggested selector: {}\n", default_sel));
        }

        Ok(truncate_utf8(&out, HARD_MAX_CHARS, None))
    }

    fn read_document_slice(&self, args: &Value) -> Result<String> {
        let path = required_str(args, "path")?;
        let selector_raw = args
            .get("selector")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let max_chars = args
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(1, HARD_MAX_CHARS))
            .unwrap_or(DEFAULT_MAX_CHARS);

        let doc = self.load_doc(path)?;

        for note in &doc.notes {
            if doc.estimated_chars() < 10 {
                return Ok(format!("Note: {}", note));
            }
        }

        let (body, pagination_footer) = if doc.format.is_spreadsheet() {
            read_spreadsheet_slice(&doc, selector_raw)?
        } else {
            read_unit_slice(&doc, selector_raw)?
        };

        let mut combined = body;
        if !pagination_footer.is_empty() {
            if !combined.is_empty() {
                combined.push_str("\n\n");
            }
            combined.push_str(&pagination_footer);
        }

        Ok(truncate_utf8(
            &combined,
            max_chars,
            Some("narrow selector or increase max_chars up to 12000"),
        ))
    }

    fn search_document(&self, args: &Value) -> Result<String> {
        let path = required_str(args, "path")?;
        let query = required_str(args, "query")?;
        if query.trim().is_empty() {
            bail!("'query' cannot be empty.");
        }
        let max_matches = args
            .get("max_matches")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(1, HARD_MAX_MATCHES))
            .unwrap_or(DEFAULT_MAX_MATCHES);

        let doc = self.load_doc(path)?;
        let query_lower = query.to_lowercase();

        let mut matches: Vec<(String, String)> = Vec::new();
        let mut total_found = 0usize;

        for unit in &doc.units {
            if doc.format.is_spreadsheet() {
                for (r_idx, row_text) in unit.rows.iter().enumerate() {
                    if let Some(snippet) = find_case_insensitive_snippet(row_text, &query_lower) {
                        total_found += 1;
                        if matches.len() < max_matches {
                            let coord = format!("Sheet '{}', Row {}", unit.title, r_idx + 1);
                            matches.push((coord, snippet));
                        }
                    }
                }
            } else {
                for line in unit.content.lines() {
                    if let Some(snippet) = find_case_insensitive_snippet(line, &query_lower) {
                        total_found += 1;
                        if matches.len() < max_matches {
                            let coord = match doc.format {
                                DocumentFormat::Pdf => format!("Page {}", unit.index),
                                DocumentFormat::Pptx => {
                                    format!("Slide {} ('{}')", unit.index, unit.title)
                                }
                                DocumentFormat::Docx => {
                                    format!("Section {} ('{}')", unit.index, unit.title)
                                }
                                _ => format!("Unit {}", unit.index),
                            };
                            matches.push((coord, snippet));
                        }
                    }
                }
            }
        }

        if matches.is_empty() {
            let mut msg = format!("No matches found for '{}'.", query);
            if !doc.notes.is_empty() {
                msg.push_str(&format!("\nNote: {}", doc.notes.join(" ")));
            }
            return Ok(msg);
        }

        let mut out = format!(
            "Found {} match(es) for '{}' (showing {}):\n",
            total_found,
            query,
            matches.len()
        );
        for (idx, (coord, snippet)) in matches.iter().enumerate() {
            out.push_str(&format!("{}. [{}] {}\n", idx + 1, coord, snippet));
        }
        if total_found > matches.len() {
            out.push_str(&format!(
                "\n[{} more match(es) omitted — refine query or increase max_matches up to {}]",
                total_found - matches.len(),
                HARD_MAX_MATCHES
            ));
        }

        Ok(truncate_utf8(&out, HARD_MAX_CHARS, None))
    }
}

impl ToolHandler for OfficeHandler {
    fn tools(&self) -> Vec<McpToolInfo> {
        vec![
            McpToolInfo {
                name: "inspect_document".to_string(),
                description: "Inspect a local office document or PDF (.pdf, .docx, .pptx, .xlsx, .xls, .ods) and return its format, size, page/slide/sheet/section count, outline, and estimated character count.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path to the document file."
                        }
                    },
                    "required": ["path"]
                }),
            },
            McpToolInfo {
                name: "read_document_slice".to_string(),
                description: "Read a bounded slice of a local office document or PDF using a selector such as 'pages:1-3', 'slides:1-5', 'sheet:Sales,rows:1-50', or 'section:0'.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path to the document file."
                        },
                        "selector": {
                            "type": "string",
                            "description": "Optional slice selector (e.g. 'pages:1-3', 'slides:1-5', 'sheet:Sales,rows:1-50', 'section:0'). Defaults to the first slice."
                        },
                        "max_chars": {
                            "type": "integer",
                            "description": "Maximum characters to return (default 6000, hard cap 12000)."
                        }
                    },
                    "required": ["path"]
                }),
            },
            McpToolInfo {
                name: "search_document".to_string(),
                description: "Search a local office document or PDF case-insensitively and return exact coordinates (page/slide/sheet+row/section) with concise snippets.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path to the document file."
                        },
                        "query": {
                            "type": "string",
                            "description": "Case-insensitive text to search for."
                        },
                        "max_matches": {
                            "type": "integer",
                            "description": "Maximum matches to return (default 20, hard cap 50)."
                        }
                    },
                    "required": ["path", "query"]
                }),
            },
        ]
    }

    fn call(
        &self,
        name: &str,
        arguments: Value,
    ) -> std::result::Result<McpToolCallResult, (i64, String)> {
        let res = match name {
            "inspect_document" => self.inspect_document(&arguments),
            "read_document_slice" => self.read_document_slice(&arguments),
            "search_document" => self.search_document(&arguments),
            _ => {
                return Err((
                    error_codes::INVALID_PARAMS,
                    format!("Unknown tool '{}'", name),
                ))
            }
        };

        Ok(match res {
            Ok(text) => McpToolCallResult::text(text),
            Err(err) => McpToolCallResult::error(err.to_string()),
        })
    }
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing required string argument '{}'.", key))
}

fn default_selector_for(doc: &ParsedDocument) -> Option<String> {
    let first = doc.units.first()?;
    Some(match doc.format {
        DocumentFormat::Xlsx | DocumentFormat::Xls | DocumentFormat::Ods => {
            let end = first.rows.len().clamp(1, DEFAULT_SPREADSHEET_ROWS);
            format!("sheet:{},rows:1-{}", first.title, end)
        }
        DocumentFormat::Docx => "section:0".to_string(),
        DocumentFormat::Pptx => {
            let end = doc.units.len().min(DEFAULT_PPTX_SLIDES);
            format!("slides:1-{}", end)
        }
        DocumentFormat::Pdf => {
            let end = doc.units.len().min(DEFAULT_PDF_PAGES);
            format!("pages:1-{}", end)
        }
    })
}

fn read_spreadsheet_slice(
    doc: &ParsedDocument,
    selector_raw: Option<&str>,
) -> Result<(String, String)> {
    let mut sheet_name: Option<String> = None;
    let mut start_row = 1usize;
    let mut end_row = DEFAULT_SPREADSHEET_ROWS;

    if let Some(sel) = selector_raw {
        for part in sel.split(',') {
            let part = part.trim();
            if let Some(name) = part.strip_prefix("sheet:") {
                sheet_name = Some(name.trim().to_string());
            } else if let Some(rows_spec) = part.strip_prefix("rows:") {
                let (s, e) = parse_range(rows_spec, 1)?;
                start_row = s;
                end_row = e;
            } else {
                bail!(
                    "Invalid spreadsheet selector '{}'. Expected format like 'sheet:Sales,rows:1-50'.",
                    sel
                );
            }
        }
    }

    let unit = match sheet_name {
        Some(ref target) => doc
            .units
            .iter()
            .find(|u| u.title.eq_ignore_ascii_case(target))
            .ok_or_else(|| {
                let avail: Vec<&str> = doc.units.iter().map(|u| u.title.as_str()).collect();
                anyhow::anyhow!(
                    "Sheet '{}' not found. Available sheets: {}",
                    target,
                    avail.join(", ")
                )
            })?,
        None => doc
            .units
            .first()
            .ok_or_else(|| anyhow::anyhow!("Spreadsheet has no sheets."))?,
    };

    let total_rows = unit.rows.len();
    if total_rows == 0 {
        return Ok((
            format!("### Sheet: {} (empty)", unit.title),
            "[end of sheet]".to_string(),
        ));
    }

    let clamped_start = start_row.clamp(1, total_rows);
    let clamped_end = end_row.clamp(clamped_start, total_rows);

    let mut out = format!("### Sheet: {}\n\n", unit.title);
    for r in clamped_start..=clamped_end {
        out.push_str(&format!("{}: {}\n", r, unit.rows[r - 1]));
    }

    let footer = if clamped_end < total_rows {
        let next_start = clamped_end + 1;
        let next_end = (clamped_end + DEFAULT_SPREADSHEET_ROWS).min(total_rows);
        format!(
            "[showing rows {}-{} of {} in '{}' — next: sheet:{},rows:{}-{}]",
            clamped_start, next_end.min(clamped_end), total_rows, unit.title, unit.title, next_start, next_end
        )
        .replace(
            &format!("{}-{}", clamped_start, next_end.min(clamped_end)),
            &format!("{}-{}", clamped_start, clamped_end),
        )
    } else {
        format!(
            "[showing rows {}-{} of {} in '{}' — end of sheet]",
            clamped_start, clamped_end, total_rows, unit.title
        )
    };

    Ok((out.trim_end().to_string(), footer))
}

fn read_unit_slice(doc: &ParsedDocument, selector_raw: Option<&str>) -> Result<(String, String)> {
    if doc.units.is_empty() {
        return Ok((String::new(), "[empty document]".to_string()));
    }

    let (start_idx, end_idx) = match selector_raw {
        None => match doc.format {
            DocumentFormat::Docx => (0, 0),
            DocumentFormat::Pptx => (1, doc.units.len().min(DEFAULT_PPTX_SLIDES)),
            DocumentFormat::Pdf => (1, doc.units.len().min(DEFAULT_PDF_PAGES)),
            _ => (1, 1),
        },
        Some(sel) => parse_unit_selector(doc, sel)?,
    };

    let selected: Vec<&DocumentUnit> = doc
        .units
        .iter()
        .filter(|u| u.index >= start_idx && u.index <= end_idx)
        .collect();

    if selected.is_empty() {
        bail!(
            "Selector '{}' matched no {} (available: {}-{}).",
            selector_raw.unwrap_or(""),
            doc.format.unit_noun_plural(),
            doc.units.first().map(|u| u.index).unwrap_or(0),
            doc.units.last().map(|u| u.index).unwrap_or(0)
        );
    }

    let mut parts = Vec::with_capacity(selected.len());
    for unit in &selected {
        match doc.format {
            DocumentFormat::Pdf => {
                parts.push(format!("### Page {}\n{}", unit.index, unit.content));
            }
            DocumentFormat::Pptx | DocumentFormat::Docx => {
                parts.push(unit.content.clone());
            }
            _ => parts.push(unit.content.clone()),
        }
    }

    let last_available = doc.units.last().map(|u| u.index).unwrap_or(0);
    let shown_first = selected.first().unwrap().index;
    let shown_last = selected.last().unwrap().index;
    let noun = doc.format.unit_noun_plural();
    let prefix = match doc.format {
        DocumentFormat::Pdf => "pages",
        DocumentFormat::Pptx => "slides",
        DocumentFormat::Docx => "section",
        _ => "unit",
    };

    let footer = if shown_last < last_available {
        let step = match doc.format {
            DocumentFormat::Docx => 0,
            DocumentFormat::Pptx => DEFAULT_PPTX_SLIDES - 1,
            DocumentFormat::Pdf => DEFAULT_PDF_PAGES - 1,
            _ => 0,
        };
        let next_start = shown_last + 1;
        let next_end = (next_start + step).min(last_available);
        let next_sel = if next_start == next_end {
            format!("{}:{}", prefix, next_start)
        } else {
            format!("{}:{}-{}", prefix, next_start, next_end)
        };
        format!(
            "[showing {} {}-{} of {} — next: {}]",
            noun,
            shown_first,
            shown_last,
            doc.units.len(),
            next_sel
        )
    } else {
        format!(
            "[showing {} {}-{} of {} — end of document]",
            noun,
            shown_first,
            shown_last,
            doc.units.len()
        )
    };

    Ok((parts.join("\n\n"), footer))
}

fn parse_unit_selector(doc: &ParsedDocument, sel: &str) -> Result<(usize, usize)> {
    let min_idx = doc.units.first().map(|u| u.index).unwrap_or(0);
    if let Some(rest) = sel
        .strip_prefix("pages:")
        .or_else(|| sel.strip_prefix("page:"))
        .or_else(|| sel.strip_prefix("slides:"))
        .or_else(|| sel.strip_prefix("slide:"))
        .or_else(|| sel.strip_prefix("sections:"))
        .or_else(|| sel.strip_prefix("section:"))
    {
        return parse_range(rest, min_idx);
    }

    if let Ok((s, e)) = parse_range(sel, min_idx) {
        return Ok((s, e));
    }

    bail!(
        "Invalid selector '{}'. Expected e.g. 'pages:1-3', 'slides:1-5', or 'section:0'.",
        sel
    );
}

fn parse_range(spec: &str, min_allowed: usize) -> Result<(usize, usize)> {
    let spec = spec.trim();
    if let Some((a, b)) = spec.split_once('-') {
        let start: usize = a
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid range start in '{}'", spec))?;
        let end: usize = b
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid range end in '{}'", spec))?;
        if start < min_allowed || end < start {
            bail!("Invalid range '{}' (minimum {})", spec, min_allowed);
        }
        Ok((start, end))
    } else {
        let val: usize = spec
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid index '{}'", spec))?;
        if val < min_allowed {
            bail!("Index {} is below minimum {}", val, min_allowed);
        }
        Ok((val, val))
    }
}

fn find_case_insensitive_snippet(text: &str, query_lower: &str) -> Option<String> {
    let text_lower = text.to_lowercase();
    let byte_idx = text_lower.find(query_lower)?;

    // Convert byte offset in lowercased string to approximate char index safely.
    let match_char_idx = text_lower[..byte_idx].chars().count();
    let query_chars = query_lower.chars().count();

    let chars: Vec<char> = text.chars().collect();
    let start = match_char_idx.saturating_sub(45);
    let end = (match_char_idx + query_chars + 55).min(chars.len());

    let mut snippet: String = chars[start..end].iter().collect();
    snippet = snippet.trim().to_string();
    if start > 0 {
        snippet.insert_str(0, "...");
    }
    if end < chars.len() {
        snippet.push_str("...");
    }
    Some(snippet)
}
