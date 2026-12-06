//! Pure-Rust document reading and building for Bricks (`PDF`, `DOCX`, `ODT`, `XLSX`, `XLS`, `XLSB`, `ODS`, `PPTX`).

pub mod detect;
pub mod docx_write;
pub mod pdf_read;
pub mod pdf_write;
pub mod pptx_read;
pub mod pptx_write;
pub mod spreadsheet_read;
pub mod types;
pub mod word_read;
pub mod xlsx_write;

pub use detect::{
    detect_format, detect_format_from_bytes, detect_format_from_path, is_document_file,
    parse_range_spec, read_zip_entry_limited,
};
pub use types::{
    CellEdit, DEFAULT_MAX_CHARS, DocBlock, DocBuildMode, DocBuildSpec, DocBuildSummary, DocError,
    DocFormat, DocOutput, DocResult, MAX_ZIP_ENTRY_BYTES, ReadDocOptions, SheetSpec, SlideSpec,
    TextReplacement,
};

use std::path::Path;

/// Reads a supported document from disk using optional pagination/slicing parameters.
pub fn read_document(path: &Path, opts: &ReadDocOptions) -> DocResult<DocOutput> {
    let format = detect_format(path)
        .ok_or_else(|| DocError::UnsupportedFormat(path.display().to_string()))?;
    match format {
        DocFormat::Pdf => pdf_read::read_pdf(path, opts),
        DocFormat::Xlsx | DocFormat::Xls | DocFormat::Xlsb | DocFormat::Ods => {
            spreadsheet_read::read_spreadsheet(path, format, opts)
        }
        DocFormat::Docx => word_read::read_docx(path, opts),
        DocFormat::Odt => word_read::read_odt(path, opts),
        DocFormat::Pptx => pptx_read::read_pptx(path, opts),
    }
}

/// Builds or edits a document on disk according to `spec`.
pub fn build_document(
    path: &Path,
    format: Option<DocFormat>,
    spec: &DocBuildSpec,
) -> DocResult<DocBuildSummary> {
    let resolved = format
        .or_else(|| detect_format_from_path(path))
        .ok_or_else(|| {
            DocError::UnsupportedFormat(format!(
                "cannot infer document format from `{}` (supported: xlsx, docx, pptx, pdf)",
                path.display()
            ))
        })?;
    if !resolved.can_build() {
        return Err(DocError::UnsupportedFormat(format!(
            "{} is read-only; DocBuild supports xlsx, docx, pptx, and pdf",
            resolved.label()
        )));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    match resolved {
        DocFormat::Xlsx => xlsx_write::build_xlsx(path, spec),
        DocFormat::Docx => docx_write::build_docx(path, spec),
        DocFormat::Pptx => pptx_write::build_pptx(path, spec),
        DocFormat::Pdf => pdf_write::build_pdf(path, spec),
        _ => unreachable!(),
    }
}

/// Produces a concise human-readable preview description for an approval prompt before writing.
pub fn describe_build_spec(path: &Path, format: DocFormat, spec: &DocBuildSpec) -> String {
    let action = match spec.mode {
        DocBuildMode::Create => "Create",
        DocBuildMode::Edit => "Edit",
    };
    let mut parts = Vec::new();
    if let Some(title) = &spec.title {
        parts.push(format!("title=\"{title}\""));
    }
    if !spec.sheets.is_empty() {
        let rows: usize = spec.sheets.iter().map(|s| s.rows.len()).sum();
        parts.push(format!(
            "{} sheet(s), {} data row(s)",
            spec.sheets.len(),
            rows
        ));
    }
    if !spec.cell_edits.is_empty() {
        parts.push(format!("{} cell edit(s)", spec.cell_edits.len()));
    }
    if !spec.blocks.is_empty() {
        parts.push(format!("{} block(s)", spec.blocks.len()));
    }
    if let Some(md) = &spec.markdown {
        parts.push(format!("{} markdown chars", md.len()));
    }
    if !spec.slides.is_empty() {
        parts.push(format!("{} slide(s)", spec.slides.len()));
    }
    if !spec.replacements.is_empty() {
        parts.push(format!("{} replacement(s)", spec.replacements.len()));
    }
    let detail = if parts.is_empty() {
        "empty specification".to_string()
    } else {
        parts.join(", ")
    };
    format!(
        "{action} {} `{}` ({detail})",
        format.label(),
        path.display()
    )
}
