use bricks_docs::{
    CellEdit, DocBlock, DocBuildMode, DocBuildSpec, DocFormat, ReadDocOptions, SheetSpec,
    SlideSpec, TextReplacement, build_document, describe_build_spec, read_document,
};
use serde_json::json;
use tempfile::tempdir;

#[test]
fn xlsx_create_edit_and_read_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("budget.xlsx");

    let create_spec = DocBuildSpec {
        mode: DocBuildMode::Create,
        sheets: vec![SheetSpec {
            name: "Summary".to_string(),
            headers: vec!["Item".to_string(), "Amount".to_string()],
            rows: vec![
                vec![json!("Hosting"), json!(120)],
                vec![json!("Storage"), json!(30)],
                vec![json!("Total"), json!("=SUM(B2:B3)")],
            ],
            column_widths: vec![20.0, 14.0],
        }],
        ..Default::default()
    };
    let preview = describe_build_spec(&path, DocFormat::Xlsx, &create_spec);
    assert!(preview.contains("Create Excel (XLSX)"));

    let built = build_document(&path, None, &create_spec).unwrap();
    assert_eq!(built.format, DocFormat::Xlsx);
    assert!(built.bytes_written > 0);

    let read_back = read_document(&path, &ReadDocOptions::default()).unwrap();
    assert!(read_back.content.contains("Hosting"));
    assert!(read_back.content.contains("=SUM(B2:B3)"));

    let edit_spec = DocBuildSpec {
        mode: DocBuildMode::Edit,
        cell_edits: vec![CellEdit {
            sheet: "Summary".to_string(),
            cell: "B2".to_string(),
            value: json!(200),
        }],
        ..Default::default()
    };
    build_document(&path, Some(DocFormat::Xlsx), &edit_spec).unwrap();
    let updated = read_document(&path, &ReadDocOptions::default()).unwrap();
    assert!(updated.content.contains("200"));
}

#[test]
fn docx_create_edit_and_read_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report.docx");

    let create_spec = DocBuildSpec {
        mode: DocBuildMode::Create,
        title: Some("Quarterly Report".to_string()),
        markdown: Some(
            "## Highlights\n\nPrepared for {{CLIENT}}.\n\n- Latency reduced\n- Zero downtime\n\n| Metric | Value |\n| --- | --- |\n| Uptime | 99.9% |\n".to_string(),
        ),
        ..Default::default()
    };
    build_document(&path, None, &create_spec).unwrap();

    let edit_spec = DocBuildSpec {
        mode: DocBuildMode::Edit,
        replacements: vec![TextReplacement {
            find: "{{CLIENT}}".to_string(),
            replace: "Alice & Bob".to_string(),
        }],
        ..Default::default()
    };
    build_document(&path, None, &edit_spec).unwrap();

    let out = read_document(&path, &ReadDocOptions::default()).unwrap();
    assert_eq!(out.format, DocFormat::Docx);
    assert!(out.content.contains("Quarterly Report"));
    assert!(out.content.contains("Highlights"));
    assert!(out.content.contains("Alice & Bob"));
    assert!(out.content.contains("99.9%"));
}

#[test]
fn pptx_create_edit_and_read_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("deck.pptx");

    let create_spec = DocBuildSpec {
        mode: DocBuildMode::Create,
        title: Some("Bricks Deck".to_string()),
        slides: vec![
            SlideSpec {
                title: "Architecture".to_string(),
                subtitle: Some("Prepared by {{AUTHOR}}".to_string()),
                bullets: vec!["Pure Rust".to_string(), "Zero external runtime".to_string()],
                body: None,
                notes: Some("Mention binary size impact.".to_string()),
            },
            SlideSpec {
                title: "Next Steps".to_string(),
                subtitle: None,
                bullets: vec![],
                body: Some("Ship Lot 1, 2, and 3.".to_string()),
                notes: None,
            },
        ],
        ..Default::default()
    };
    build_document(&path, None, &create_spec).unwrap();

    let edit_spec = DocBuildSpec {
        mode: DocBuildMode::Edit,
        replacements: vec![TextReplacement {
            find: "{{AUTHOR}}".to_string(),
            replace: "Maxime <max@bricks>".to_string(),
        }],
        ..Default::default()
    };
    build_document(&path, None, &edit_spec).unwrap();

    let out = read_document(&path, &ReadDocOptions::default()).unwrap();
    assert_eq!(out.format, DocFormat::Pptx);
    assert!(out.content.contains("Architecture"));
    assert!(out.content.contains("Maxime <max@bricks>"));
    assert!(out.content.contains("Mention binary size impact."));
    assert!(out.content.contains("Ship Lot 1, 2, and 3."));
}

#[test]
fn pdf_create_and_read_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("memo.pdf");

    let spec = DocBuildSpec {
        mode: DocBuildMode::Create,
        title: Some("Note technique".to_string()),
        blocks: vec![
            DocBlock::Paragraph {
                text: "Résumé en français : vérification des accents éèêàç.".to_string(),
            },
            DocBlock::BulletList {
                items: vec!["Point un".to_string(), "Point deux".to_string()],
            },
        ],
        ..Default::default()
    };
    build_document(&path, None, &spec).unwrap();

    let out = read_document(&path, &ReadDocOptions::default()).unwrap();
    assert_eq!(out.format, DocFormat::Pdf);
    assert!(out.content.contains("Note technique"));
    assert!(out.content.contains("Point un"));

    let edit_err = build_document(
        &path,
        None,
        &DocBuildSpec {
            mode: DocBuildMode::Edit,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(edit_err.to_string().contains("not supported"));
}
