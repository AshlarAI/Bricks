use bricks_agent::control::attach::{AttachLimits, convert};
use bricks_agent::control::protocol::{Prompt, PromptBlock};
use bricks_docs::{DocBuildMode, DocBuildSpec, SheetSpec, build_document};
use bricks_types::ContentBlock;
use serde_json::json;

#[test]
fn converts_attached_xlsx_and_docx_via_bricks_docs() {
    let dir = tempfile::tempdir().unwrap();
    let xlsx = dir.path().join("budget.xlsx");
    build_document(
        &xlsx,
        None,
        &DocBuildSpec {
            mode: DocBuildMode::Create,
            sheets: vec![SheetSpec {
                name: "Q1".into(),
                headers: vec!["Item".into(), "Cost".into()],
                rows: vec![vec![json!("Server"), json!(420)]],
                column_widths: vec![],
            }],
            ..Default::default()
        },
    )
    .unwrap();

    let docx = dir.path().join("brief.docx");
    build_document(
        &docx,
        None,
        &DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Project Brief".into()),
            markdown: Some("Deliver pure-Rust document support.".into()),
            ..Default::default()
        },
    )
    .unwrap();

    let prompt = Prompt {
        ask_timer: None,
        blocks: vec![
            PromptBlock::Text {
                text: "Summarize both attachments.".into(),
            },
            PromptBlock::File {
                path: "budget.xlsx".into(),
            },
            PromptBlock::File {
                path: "brief.docx".into(),
            },
        ],
        skills: Vec::new(),
    };

    let converted = convert(&prompt, dir.path(), AttachLimits::default()).unwrap();
    assert_eq!(converted.attachments.len(), 2);
    assert_eq!(converted.attachments[0].kind, "document");
    assert_eq!(converted.attachments[1].kind, "document");

    let ContentBlock::Text { text: xlsx_text } = &converted.input.attachments[0] else {
        panic!("expected text block for xlsx");
    };
    assert!(xlsx_text.contains("<attached_document "));
    assert!(xlsx_text.contains("format=\"xlsx\""));
    assert!(xlsx_text.contains("Server"));
    assert!(xlsx_text.contains("420"));

    let ContentBlock::Text { text: docx_text } = &converted.input.attachments[1] else {
        panic!("expected text block for docx");
    };
    assert!(docx_text.contains("<attached_document "));
    assert!(docx_text.contains("format=\"docx\""));
    assert!(docx_text.contains("Project Brief"));
}

#[test]
fn rejects_corrupt_document_and_non_utf8_binary_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("broken.pdf"),
        b"%PDF-1.7\nnot valid pdf body",
    )
    .unwrap();
    std::fs::write(dir.path().join("raw.bin"), b"\x00\x01\x02\xFF").unwrap();

    let corrupt_pdf = Prompt {
        ask_timer: None,
        blocks: vec![PromptBlock::File {
            path: "broken.pdf".into(),
        }],
        skills: Vec::new(),
    };
    let pdf_err = convert(&corrupt_pdf, dir.path(), AttachLimits::default()).unwrap_err();
    assert!(pdf_err.contains("cannot read document"), "{pdf_err}");

    let raw_bin = Prompt {
        ask_timer: None,
        blocks: vec![PromptBlock::File {
            path: "raw.bin".into(),
        }],
        skills: Vec::new(),
    };
    let bin_err = convert(&raw_bin, dir.path(), AttachLimits::default()).unwrap_err();
    assert!(bin_err.contains("is not UTF-8 text"), "{bin_err}");
}
