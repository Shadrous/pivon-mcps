use super::{open_safe_zip, read_zip_entry_opt, DocumentFormat, DocumentUnit, ParsedDocument};
use anyhow::{bail, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::path::Path;

pub fn parse(path: &Path, file_size: u64) -> Result<ParsedDocument> {
    let mut archive = open_safe_zip(path)?;
    let mut total_bytes = 0u64;
    let xml = read_zip_entry_opt(&mut archive, "word/document.xml", &mut total_bytes)?
        .ok_or_else(|| anyhow::anyhow!("Invalid DOCX '{}': missing word/document.xml", path.display()))?;

    let blocks = parse_body_blocks(&xml)?;
    let units = split_into_sections(blocks);

    Ok(ParsedDocument {
        format: DocumentFormat::Docx,
        file_size,
        units,
        notes: Vec::new(),
    })
}

#[derive(Debug)]
enum DocxBlock {
    Heading { level: usize, text: String },
    Paragraph(String),
    Table(Vec<Vec<String>>),
}

fn parse_body_blocks(xml: &str) -> Result<Vec<DocxBlock>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks = Vec::new();
    let mut in_body = false;
    let mut in_table = false;
    let mut in_row = false;
    let mut in_cell = false;
    let mut in_para = false;
    let mut in_text = false;

    let mut current_style: Option<String> = None;
    let mut current_para = String::new();
    let mut current_cell_paras: Vec<String> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_table: Vec<Vec<String>> = Vec::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                b"body" => in_body = true,
                b"tbl" if in_body && !in_table => {
                    in_table = true;
                    current_table.clear();
                }
                b"tr" if in_table => {
                    in_row = true;
                    current_row.clear();
                }
                b"tc" if in_row => {
                    in_cell = true;
                    current_cell_paras.clear();
                }
                b"p" if in_body => {
                    in_para = true;
                    current_style = None;
                    current_para.clear();
                }
                b"pStyle" if in_para => {
                    if let Some(val) = attr_val(e, b"val") {
                        current_style = Some(val);
                    }
                }
                b"t" | b"delText" if in_para => {
                    in_text = true;
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                b"pStyle" if in_para => {
                    if let Some(val) = attr_val(e, b"val") {
                        current_style = Some(val);
                    }
                }
                b"tab" if in_para => current_para.push('\t'),
                b"br" | b"cr" if in_para => current_para.push('\n'),
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_text && in_para => {
                let text = e.unescape().map_err(|err| anyhow::anyhow!("XML unescape error: {}", err))?;
                current_para.push_str(&text);
            }
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                b"body" => in_body = false,
                b"t" | b"delText" => in_text = false,
                b"p" if in_para => {
                    in_para = false;
                    let text = current_para.trim().to_string();
                    if in_cell {
                        if !text.is_empty() {
                            current_cell_paras.push(text);
                        }
                    } else if !text.is_empty() {
                        if let Some(level) = heading_level(current_style.as_deref()) {
                            blocks.push(DocxBlock::Heading { level, text });
                        } else {
                            blocks.push(DocxBlock::Paragraph(text));
                        }
                    }
                }
                b"tc" if in_cell => {
                    in_cell = false;
                    current_row.push(current_cell_paras.join(" "));
                }
                b"tr" if in_row => {
                    in_row = false;
                    if !current_row.is_empty() {
                        current_table.push(std::mem::take(&mut current_row));
                    }
                }
                b"tbl" if in_table => {
                    in_table = false;
                    if !current_table.is_empty() {
                        blocks.push(DocxBlock::Table(std::mem::take(&mut current_table)));
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => bail!("Malformed DOCX XML: {}", e),
            _ => {}
        }
        buf.clear();
    }

    Ok(blocks)
}

fn attr_val(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == name {
            if let Ok(v) = attr.unescape_value() {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn heading_level(style: Option<&str>) -> Option<usize> {
    let s = style?.trim();
    if s.eq_ignore_ascii_case("Title") {
        return Some(1);
    }
    if s.eq_ignore_ascii_case("Subtitle") {
        return Some(2);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("heading") {
        let digits: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<usize>() {
            return Some(n.clamp(1, 6));
        }
    }
    None
}

fn split_into_sections(blocks: Vec<DocxBlock>) -> Vec<DocumentUnit> {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut current_title = "Document".to_string();
    let mut current_lines: Vec<String> = Vec::new();

    for block in blocks {
        match block {
            DocxBlock::Heading { level, text } => {
                if level <= 2 && (!current_lines.is_empty() || !sections.is_empty()) {
                    sections.push((current_title, std::mem::take(&mut current_lines)));
                    current_title = text.clone();
                } else if sections.is_empty() && current_lines.is_empty() {
                    current_title = text.clone();
                }
                let hashes = "#".repeat(level);
                current_lines.push(format!("{} {}", hashes, text));
            }
            DocxBlock::Paragraph(text) => {
                current_lines.push(text);
            }
            DocxBlock::Table(rows) => {
                current_lines.push(format_markdown_table(&rows));
            }
        }
    }

    if !current_lines.is_empty() || sections.is_empty() {
        sections.push((current_title, current_lines));
    }

    sections
        .into_iter()
        .enumerate()
        .map(|(idx, (title, lines))| DocumentUnit {
            index: idx,
            title,
            dimensions: None,
            content: lines.join("\n\n"),
            rows: Vec::new(),
        })
        .collect()
}

fn format_markdown_table(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let col_count = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if col_count == 0 {
        return String::new();
    }

    let mut out = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        let mut cells = Vec::with_capacity(col_count);
        for c in 0..col_count {
            let val = row.get(c).map(|s| s.as_str()).unwrap_or("");
            cells.push(val.replace('|', "\\|").replace(['\r', '\n'], " "));
        }
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
        if r_idx == 0 {
            let sep = vec!["---"; col_count].join(" | ");
            out.push_str(&format!("| {} |\n", sep));
        }
    }
    out.trim_end().to_string()
}
