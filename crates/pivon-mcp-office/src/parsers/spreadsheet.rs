use super::{DocumentFormat, DocumentUnit, ParsedDocument};
use anyhow::{Context, Result};
use calamine::{open_workbook_auto, Data, Reader};
use std::path::Path;

pub fn parse(path: &Path, format: DocumentFormat, file_size: u64) -> Result<ParsedDocument> {
    if matches!(format, DocumentFormat::Xlsx | DocumentFormat::Ods) {
        super::validate_zip_archive(path)?;
    }
    let mut workbook = open_workbook_auto(path)
        .with_context(|| format!("Failed to open spreadsheet '{}'", path.display()))?;

    let sheet_names = workbook.sheet_names();
    let mut units = Vec::with_capacity(sheet_names.len());

    for (idx, name) in sheet_names.iter().enumerate() {
        let range = workbook
            .worksheet_range(name)
            .with_context(|| format!("Failed to read sheet '{}'", name))?;

        let (row_count, col_count) = range.get_size();
        let mut rows = Vec::with_capacity(row_count);
        let mut md = String::new();

        for (r_idx, row) in range.rows().enumerate() {
            let cells: Vec<String> = row.iter().map(format_cell).collect();
            let line = format!("| {} |", cells.join(" | "));
            rows.push(line.clone());

            md.push_str(&line);
            md.push('\n');
            if r_idx == 0 && !cells.is_empty() {
                let sep = vec!["---"; cells.len()].join(" | ");
                md.push_str(&format!("| {} |\n", sep));
            }
        }

        units.push(DocumentUnit {
            index: idx + 1,
            title: name.clone(),
            dimensions: Some((row_count, col_count)),
            content: md.trim_end().to_string(),
            rows,
        });
    }

    Ok(ParsedDocument {
        format,
        file_size,
        units,
        notes: Vec::new(),
    })
}

fn format_cell(cell: &Data) -> String {
    let raw = match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}", *f as i64)
            } else {
                format!("{}", f)
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => dt.to_string(),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#ERR:{:?}", e),
    };
    raw.replace('|', "\\|").replace(['\r', '\n'], " ")
}
