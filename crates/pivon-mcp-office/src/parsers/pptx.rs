use super::{open_safe_zip, read_zip_entry_opt, DocumentFormat, DocumentUnit, ParsedDocument};
use anyhow::{bail, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use std::path::Path;
use zip::ZipArchive;

pub fn parse(path: &Path, file_size: u64) -> Result<ParsedDocument> {
    let mut archive = open_safe_zip(path)?;
    let mut total_bytes = 0u64;

    let slide_paths = discover_slide_order(&mut archive, &mut total_bytes)?;
    if slide_paths.is_empty() {
        bail!("Invalid PPTX '{}': no slides found.", path.display());
    }

    let mut units = Vec::with_capacity(slide_paths.len());
    for (idx, slide_path) in slide_paths.iter().enumerate() {
        let slide_num = idx + 1;
        let slide_xml = read_zip_entry_opt(&mut archive, slide_path, &mut total_bytes)?
            .ok_or_else(|| anyhow::anyhow!("Missing slide XML '{}'", slide_path))?;

        let (title_opt, body_paras) = parse_slide_xml(&slide_xml)?;
        let title = title_opt
            .or_else(|| body_paras.first().cloned())
            .unwrap_or_else(|| format!("Slide {}", slide_num));

        let mut content_parts = Vec::new();
        content_parts.push(format!("## Slide {}: {}", slide_num, title));
        for p in &body_paras {
            if Some(p) != Some(&title) || body_paras.len() > 1 {
                content_parts.push(p.clone());
            }
        }

        if let Some(notes_path) = find_notes_path(&mut archive, slide_path, &mut total_bytes)? {
            if let Some(notes_xml) = read_zip_entry_opt(&mut archive, &notes_path, &mut total_bytes)? {
                let (_, notes_paras) = parse_slide_xml(&notes_xml)?;
                let notes_text: Vec<String> = notes_paras
                    .into_iter()
                    .filter(|p| !p.trim().is_empty())
                    .collect();
                if !notes_text.is_empty() {
                    content_parts.push(format!("### Speaker Notes\n{}", notes_text.join("\n")));
                }
            }
        }

        units.push(DocumentUnit {
            index: slide_num,
            title,
            dimensions: None,
            content: content_parts.join("\n\n"),
            rows: Vec::new(),
        });
    }

    Ok(ParsedDocument {
        format: DocumentFormat::Pptx,
        file_size,
        units,
        notes: Vec::new(),
    })
}

fn discover_slide_order(
    archive: &mut ZipArchive<std::fs::File>,
    total_bytes: &mut u64,
) -> Result<Vec<String>> {
    if let (Some(pres_xml), Some(rels_xml)) = (
        read_zip_entry_opt(archive, "ppt/presentation.xml", total_bytes)?,
        read_zip_entry_opt(archive, "ppt/_rels/presentation.xml.rels", total_bytes)?,
    ) {
        let rels = parse_rels(&rels_xml)?;
        let rids = parse_presentation_slide_rids(&pres_xml)?;
        let mut ordered = Vec::new();
        for rid in rids {
            if let Some(target) = rels.get(&rid) {
                ordered.push(normalize_ppt_target("ppt", target));
            }
        }
        if !ordered.is_empty() {
            return Ok(ordered);
        }
    }

    // Fallback: collect ppt/slides/slideN.xml sorted numerically.
    let mut slides: Vec<(usize, String)> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let name = entry.name().to_string();
            if let Some(rest) = name.strip_prefix("ppt/slides/slide") {
                if let Some(num_str) = rest.strip_suffix(".xml") {
                    if let Ok(num) = num_str.parse::<usize>() {
                        slides.push((num, name));
                    }
                }
            }
        }
    }
    slides.sort_by_key(|(num, _)| *num);
    Ok(slides.into_iter().map(|(_, name)| name).collect())
}

fn find_notes_path(
    archive: &mut ZipArchive<std::fs::File>,
    slide_path: &str,
    total_bytes: &mut u64,
) -> Result<Option<String>> {
    let file_name = Path::new(slide_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let rels_path = format!("ppt/slides/_rels/{}.rels", file_name);
    let Some(rels_xml) = read_zip_entry_opt(archive, &rels_path, total_bytes)? else {
        return Ok(None);
    };

    let mut reader = Reader::from_str(&rels_xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                if e.local_name().as_ref() == b"Relationship" {
                    let mut rel_type = None;
                    let mut target = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            b"Type" => rel_type = attr.unescape_value().ok().map(|v| v.into_owned()),
                            b"Target" => target = attr.unescape_value().ok().map(|v| v.into_owned()),
                            _ => {}
                        }
                    }
                    if let (Some(rt), Some(t)) = (rel_type, target) {
                        if rt.ends_with("/notesSlide") {
                            return Ok(Some(normalize_ppt_target("ppt/slides", &t)));
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => bail!("Malformed PPTX rels XML: {}", e),
            _ => {}
        }
        buf.clear();
    }
    Ok(None)
}

fn parse_rels(xml: &str) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                if e.local_name().as_ref() == b"Relationship" {
                    let mut id = None;
                    let mut target = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            b"Id" => id = attr.unescape_value().ok().map(|v| v.into_owned()),
                            b"Target" => target = attr.unescape_value().ok().map(|v| v.into_owned()),
                            _ => {}
                        }
                    }
                    if let (Some(i), Some(t)) = (id, target) {
                        map.insert(i, t);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => bail!("Malformed PPTX presentation.xml.rels: {}", e),
            _ => {}
        }
        buf.clear();
    }
    Ok(map)
}

fn parse_presentation_slide_rids(xml: &str) -> Result<Vec<String>> {
    let mut rids = Vec::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                if e.local_name().as_ref() == b"sldId" {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"id" && attr.key.as_ref().starts_with(b"r:") {
                            if let Ok(v) = attr.unescape_value() {
                                rids.push(v.into_owned());
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => bail!("Malformed PPTX presentation.xml: {}", e),
            _ => {}
        }
        buf.clear();
    }
    Ok(rids)
}

fn normalize_ppt_target(base_dir: &str, target: &str) -> String {
    let trimmed = target.trim_start_matches('/');
    if trimmed.starts_with("ppt/") {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("../") {
        let parent = Path::new(base_dir)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("");
        if parent.is_empty() {
            rest.to_string()
        } else {
            format!("{}/{}", parent, rest)
        }
    } else {
        format!("{}/{}", base_dir, trimmed)
    }
}

fn parse_slide_xml(xml: &str) -> Result<(Option<String>, Vec<String>)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut title: Option<String> = None;
    let mut paras: Vec<String> = Vec::new();

    let mut in_shape = false;
    let mut is_title_shape = false;
    let mut in_para = false;
    let mut in_text = false;
    let mut current_para = String::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                b"sp" => {
                    in_shape = true;
                    is_title_shape = false;
                }
                b"ph" if in_shape => {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"type" {
                            if let Ok(v) = attr.unescape_value() {
                                if v == "title" || v == "ctrTitle" {
                                    is_title_shape = true;
                                }
                            }
                        }
                    }
                }
                b"p" => {
                    in_para = true;
                    current_para.clear();
                }
                b"t" if in_para => {
                    in_text = true;
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                b"ph" if in_shape => {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"type" {
                            if let Ok(v) = attr.unescape_value() {
                                if v == "title" || v == "ctrTitle" {
                                    is_title_shape = true;
                                }
                            }
                        }
                    }
                }
                b"br" if in_para => current_para.push('\n'),
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_text && in_para => {
                let text = e.unescape().map_err(|err| anyhow::anyhow!("XML unescape error: {}", err))?;
                current_para.push_str(&text);
            }
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                b"sp" => {
                    in_shape = false;
                    is_title_shape = false;
                }
                b"t" => in_text = false,
                b"p" if in_para => {
                    in_para = false;
                    let text = current_para.trim().to_string();
                    if !text.is_empty() {
                        if is_title_shape && title.is_none() {
                            title = Some(text.clone());
                        }
                        paras.push(text);
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => bail!("Malformed PPTX slide XML: {}", e),
            _ => {}
        }
        buf.clear();
    }

    Ok((title, paras))
}
