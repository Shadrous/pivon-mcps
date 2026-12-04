use crate::tools::OfficeHandler;
use lopdf::{dictionary, content::Content, content::Operation, Document, Object, Stream};
use mcp_kit::path_policy::PathPolicy;
use mcp_kit::server::ToolHandler;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn write_zip_entries(path: &Path, entries: &[(&str, &[u8])]) {
    let file = File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn create_sample_docx(path: &Path) {
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Executive Summary</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Pivon runs local AI models privately.</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading2"/></w:pPr>
      <w:r><w:t>Quarterly Metrics</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Metric</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Latency</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>42ms</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

    write_zip_entries(path, &[("word/document.xml", doc_xml.as_bytes())]);
}

fn create_sample_pptx(path: &Path) {
    // Deliberately order slide2 before slide1 in presentation.xml to verify presentation order.
    let pres_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId2"/>
    <p:sldId id="257" r:id="rId1"/>
  </p:sldIdLst>
</p:presentation>"#;

    let pres_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
</Relationships>"#;

    let slide1_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:sp>
      <p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
      <p:txBody><a:p><a:r><a:t>Architecture Deep Dive</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp>
      <p:txBody><a:p><a:r><a:t>Zero network dependencies.</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;

    let slide2_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:sp>
      <p:nvSpPr><p:nvPr><p:ph type="ctrTitle"/></p:nvPr></p:nvSpPr>
      <p:txBody><a:p><a:r><a:t>Welcome to Pivon</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;

    let slide1_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
</Relationships>"#;

    let notes1_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
         xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody>
    <a:p><a:r><a:t>Remember to mention offline safety.</a:t></a:r></a:p>
  </p:txBody></p:sp></p:spTree></p:cSld>
</p:notes>"#;

    write_zip_entries(
        path,
        &[
            ("ppt/presentation.xml", pres_xml.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
            ("ppt/slides/slide1.xml", slide1_xml.as_bytes()),
            ("ppt/slides/slide2.xml", slide2_xml.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels.as_bytes()),
            ("ppt/notesSlides/notesSlide1.xml", notes1_xml.as_bytes()),
        ],
    );
}

fn create_sample_xlsx(path: &Path) {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Sales" sheetId="1" r:id="rId1"/>
    <sheet name="Summary" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;

    let workbook_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#;

    let sheet1_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Region</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Revenue</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>EMEA</t></is></c>
      <c r="B2"><v>125000</v></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>APAC</t></is></c>
      <c r="B3"><v>98000</v></c>
    </row>
  </sheetData>
</worksheet>"#;

    let sheet2_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Total</t></is></c>
      <c r="B1"><v>223000</v></c>
    </row>
  </sheetData>
</worksheet>"#;

    write_zip_entries(
        path,
        &[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", workbook_xml.as_bytes()),
            ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet1_xml.as_bytes()),
            ("xl/worksheets/sheet2.xml", sheet2_xml.as_bytes()),
        ],
    );
}

fn create_sample_pdf(path: &Path, page_texts: &[&str]) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut kids = Vec::new();
    for text in page_texts {
        let mut ops = Vec::new();
        if !text.is_empty() {
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new("Tf", vec!["F1".into(), 12.into()]));
            ops.push(Operation::new("Td", vec![50.into(), 700.into()]));
            ops.push(Operation::new("Tj", vec![Object::string_literal(*text)]));
            ops.push(Operation::new("ET", vec![]));
        }
        let content = Content { operations: ops };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        kids.push(page_id.into());
    }

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => kids,
        "Count" => page_texts.len() as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

fn call_text(handler: &OfficeHandler, tool: &str, args: Value) -> (String, bool) {
    let res = handler.call(tool, args).unwrap();
    let text = match &res.content[0] {
        mcp_kit::protocol::McpContentItem::Text { text } => text.clone(),
    };
    (text, res.is_error)
}

#[test]
fn docx_inspect_read_and_search() {
    let dir = TempDir::new().unwrap();
    let docx_path = dir.path().join("brief.docx");
    create_sample_docx(&docx_path);

    let handler = OfficeHandler::new(PathPolicy::new(dir.path().to_path_buf(), true));

    let (inspect, err) = call_text(&handler, "inspect_document", json!({ "path": "brief.docx" }));
    assert!(!err, "{}", inspect);
    assert!(inspect.contains("Format: DOCX"));
    assert!(inspect.contains("Count: 2 sections"));
    assert!(inspect.contains("section:0: Executive Summary"));
    assert!(inspect.contains("section:1: Quarterly Metrics"));

    let (slice0, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "brief.docx", "selector": "section:0" }),
    );
    assert!(!err);
    assert!(slice0.contains("# Executive Summary"));
    assert!(slice0.contains("Pivon runs local AI models privately."));
    assert!(slice0.contains("next: section:1"));

    let (slice1, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "brief.docx", "selector": "section:1" }),
    );
    assert!(!err);
    assert!(slice1.contains("| Metric | Value |"));
    assert!(slice1.contains("| Latency | 42ms |"));
    assert!(slice1.contains("end of document"));

    let (search, err) = call_text(
        &handler,
        "search_document",
        json!({ "path": "brief.docx", "query": "42MS" }),
    );
    assert!(!err);
    assert!(search.contains("Section 1 ('Quarterly Metrics')"));
    assert!(search.contains("42ms"));
}

#[test]
fn pptx_preserves_presentation_order_and_speaker_notes() {
    let dir = TempDir::new().unwrap();
    let pptx_path = dir.path().join("deck.pptx");
    create_sample_pptx(&pptx_path);

    let handler = OfficeHandler::new(PathPolicy::new(dir.path().to_path_buf(), true));

    let (inspect, err) = call_text(&handler, "inspect_document", json!({ "path": "deck.pptx" }));
    assert!(!err, "{}", inspect);
    assert!(inspect.contains("Format: PPTX"));
    assert!(inspect.contains("Count: 2 slides"));
    assert!(inspect.contains("Slide 1: Welcome to Pivon"));
    assert!(inspect.contains("Slide 2: Architecture Deep Dive"));

    let (slice, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "deck.pptx", "selector": "slides:2-2" }),
    );
    assert!(!err);
    assert!(slice.contains("Zero network dependencies."));
    assert!(slice.contains("Speaker Notes"));
    assert!(slice.contains("Remember to mention offline safety."));

    let (search, err) = call_text(
        &handler,
        "search_document",
        json!({ "path": "deck.pptx", "query": "offline safety" }),
    );
    assert!(!err);
    assert!(search.contains("Slide 2 ('Architecture Deep Dive')"));
}

#[test]
fn xlsx_inspect_slice_and_search() {
    let dir = TempDir::new().unwrap();
    let xlsx_path = dir.path().join("financials.xlsx");
    create_sample_xlsx(&xlsx_path);

    let handler = OfficeHandler::new(PathPolicy::new(dir.path().to_path_buf(), true));

    let (inspect, err) = call_text(
        &handler,
        "inspect_document",
        json!({ "path": "financials.xlsx" }),
    );
    assert!(!err, "{}", inspect);
    assert!(inspect.contains("Format: XLSX"));
    assert!(inspect.contains("Count: 2 sheets"));
    assert!(inspect.contains("sheet:Sales (3 rows x 2 cols)"));
    assert!(inspect.contains("sheet:Summary (1 rows x 2 cols)"));

    let (slice, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "financials.xlsx", "selector": "sheet:Sales,rows:1-2" }),
    );
    assert!(!err);
    assert!(slice.contains("1: | Region | Revenue |"));
    assert!(slice.contains("2: | EMEA | 125000 |"));
    assert!(slice.contains("next: sheet:Sales,rows:3-3"));

    let (search, err) = call_text(
        &handler,
        "search_document",
        json!({ "path": "financials.xlsx", "query": "apac" }),
    );
    assert!(!err);
    assert!(search.contains("Sheet 'Sales', Row 3"));
    assert!(search.contains("98000"));
}

#[test]
fn pdf_text_and_scanned_detection() {
    let dir = TempDir::new().unwrap();
    let pdf_path = dir.path().join("report.pdf");
    create_sample_pdf(
        &pdf_path,
        &["Page One Quarterly Overview", "Page Two Risk Assessment"],
    );

    let scanned_path = dir.path().join("scanned.pdf");
    create_sample_pdf(&scanned_path, &[""]);

    let handler = OfficeHandler::new(PathPolicy::new(dir.path().to_path_buf(), true));

    let (inspect, err) = call_text(&handler, "inspect_document", json!({ "path": "report.pdf" }));
    assert!(!err, "{}", inspect);
    assert!(inspect.contains("Format: PDF"));
    assert!(inspect.contains("Count: 2 pages"));

    let (slice, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "report.pdf", "selector": "pages:1-1" }),
    );
    assert!(!err);
    assert!(slice.contains("Page One Quarterly Overview"));
    assert!(slice.contains("next: pages:2"));

    let (search, err) = call_text(
        &handler,
        "search_document",
        json!({ "path": "report.pdf", "query": "risk assessment" }),
    );
    assert!(!err);
    assert!(search.contains("Page 2"));

    let (scanned_inspect, err) =
        call_text(&handler, "inspect_document", json!({ "path": "scanned.pdf" }));
    assert!(!err);
    assert!(scanned_inspect.contains("scanned or image-only"));

    let (scanned_read, err) = call_text(
        &handler,
        "read_document_slice",
        json!({ "path": "scanned.pdf" }),
    );
    assert!(!err);
    assert!(scanned_read.contains("scanned or image-only"));
}

#[test]
fn blocks_traversal_secrets_and_zip_bomb() {
    let dir = TempDir::new().unwrap();
    let env_file = dir.path().join(".env");
    fs::write(&env_file, "API_KEY=secret").unwrap();

    // Create a zip bomb: 55 MiB of zeroes compressed into a tiny .docx.
    let bomb_path = dir.path().join("bomb.docx");
    let big_payload = vec![b'A'; 55 * 1024 * 1024];
    write_zip_entries(&bomb_path, &[("word/document.xml", &big_payload)]);

    let handler = OfficeHandler::new(PathPolicy::new(dir.path().to_path_buf(), true));

    let (err_trav, is_err) = call_text(
        &handler,
        "inspect_document",
        json!({ "path": "../outside.pdf" }),
    );
    assert!(is_err);
    assert!(err_trav.contains("outside the allowed root"));

    let (err_secret, is_err) = call_text(&handler, "inspect_document", json!({ "path": ".env" }));
    assert!(is_err);
    assert!(err_secret.contains("protected secret file"));

    let (err_bomb, is_err) =
        call_text(&handler, "inspect_document", json!({ "path": "bomb.docx" }));
    assert!(is_err);
    assert!(err_bomb.contains("zip bomb"));

    let xlsx_bomb_path = dir.path().join("bomb.xlsx");
    write_zip_entries(&xlsx_bomb_path, &[("xl/worksheets/sheet1.xml", &big_payload)]);
    let (err_xlsx_bomb, is_err) =
        call_text(&handler, "inspect_document", json!({ "path": "bomb.xlsx" }));
    assert!(is_err);
    assert!(err_xlsx_bomb.contains("zip bomb"));
}
