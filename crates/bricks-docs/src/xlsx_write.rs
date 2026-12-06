use crate::types::{
    CellEdit, DocBuildMode, DocBuildSpec, DocBuildSummary, DocError, DocFormat, DocResult,
    SheetSpec,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use umya_spreadsheet::{Cell, SheetView, SheetViews, Spreadsheet, Worksheet, XlsxError};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Removes a temporary staging file if dropped before rename succeeds.
struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Writes a document to `path` via a sibling temporary file and atomic rename.
pub(crate) fn write_file_atomically<F>(path: &Path, write_fn: F) -> DocResult<usize>
where
    F: FnOnce(&mut File) -> DocResult<()>,
{
    if path.as_os_str().is_empty() {
        return Err(DocError::InvalidInput(
            "output path cannot be empty".to_string(),
        ));
    }

    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            fs::create_dir_all(dir)?;
            dir
        }
        _ => Path::new("."),
    };

    let tmp_path = loop {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".bricks_doc_{}_{seq}.tmp", std::process::id()));
        if !candidate.exists() {
            break candidate;
        }
    };

    let mut guard = TempFileGuard::new(tmp_path.clone());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;

    write_fn(&mut file)?;
    file.flush()?;
    drop(file);

    let bytes_written = fs::metadata(&tmp_path)?.len() as usize;
    fs::rename(&tmp_path, path)?;
    guard.disarm();
    Ok(bytes_written)
}

/// Creates or edits an `.xlsx` workbook according to `spec`.
pub fn build_xlsx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    let (book, details) = match spec.mode {
        DocBuildMode::Create => build_new_workbook(spec)?,
        DocBuildMode::Edit => edit_existing_workbook(path, spec)?,
    };

    let bytes_written = write_file_atomically(path, |file| {
        umya_spreadsheet::writer::xlsx::write_writer(&book, file)
            .map_err(|err| DocError::Build(format!("failed to write xlsx workbook: {err}")))
    })?;

    Ok(DocBuildSummary {
        format: DocFormat::Xlsx,
        mode: spec.mode,
        bytes_written,
        details,
    })
}

fn build_new_workbook(spec: &DocBuildSpec) -> DocResult<(Spreadsheet, String)> {
    if spec.sheets.is_empty() {
        return Err(DocError::InvalidInput(if spec.cell_edits.is_empty() {
            "XLSX create mode requires at least one sheet in `sheets`".to_string()
        } else {
            "XLSX create mode requires `sheets`; use mode=\"edit\" to apply `cell_edits` to an existing workbook".to_string()
        }));
    }

    let mut seen_names = HashSet::new();
    for sheet in &spec.sheets {
        validate_sheet_name(&sheet.name)?;
        if !seen_names.insert(sheet.name.as_str()) {
            return Err(DocError::InvalidInput(format!(
                "duplicate sheet name `{}`",
                sheet.name
            )));
        }
    }

    let mut book = umya_spreadsheet::new_file();
    if let Some(title) = spec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        book.get_properties_mut().set_title(title);
    }

    // Remove the default "Sheet1" cleanly so requested sheets preserve their exact order.
    let _ = book.remove_sheet_by_name("Sheet1");

    let mut total_rows = 0usize;
    for sheet_spec in &spec.sheets {
        let worksheet = book.new_sheet(&sheet_spec.name).map_err(|err| {
            DocError::InvalidInput(format!("cannot create sheet `{}`: {err}", sheet_spec.name))
        })?;
        init_sheet_view(worksheet);
        populate_worksheet(worksheet, sheet_spec)?;
        total_rows += sheet_spec.rows.len();
    }
    book.set_active_sheet(0);

    if !spec.cell_edits.is_empty() {
        apply_cell_edits(&mut book, &spec.cell_edits)?;
    }

    let details = format!(
        "Created workbook with {} sheet(s) and {} data row(s)",
        spec.sheets.len(),
        total_rows
    );
    Ok((book, details))
}

fn edit_existing_workbook(path: &Path, spec: &DocBuildSpec) -> DocResult<(Spreadsheet, String)> {
    if spec.sheets.is_empty() && spec.cell_edits.is_empty() {
        return Err(DocError::InvalidInput(
            "XLSX edit mode requires at least one entry in `sheets` or `cell_edits`".to_string(),
        ));
    }

    let mut book = umya_spreadsheet::reader::xlsx::read(path).map_err(|err| match err {
        XlsxError::Io(io_err) => DocError::Io(io_err),
        other => DocError::Parse(format!(
            "failed to read existing xlsx `{}`: {other}",
            path.display()
        )),
    })?;

    if let Some(title) = spec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        book.get_properties_mut().set_title(title);
    }

    let mut updated_sheets = 0usize;
    let mut created_sheets = 0usize;
    for sheet_spec in &spec.sheets {
        validate_sheet_name(&sheet_spec.name)?;
        if let Some(worksheet) = book.get_sheet_by_name_mut(&sheet_spec.name) {
            populate_worksheet(worksheet, sheet_spec)?;
            updated_sheets += 1;
        } else {
            let worksheet = book.new_sheet(&sheet_spec.name).map_err(|err| {
                DocError::InvalidInput(format!("cannot create sheet `{}`: {err}", sheet_spec.name))
            })?;
            init_sheet_view(worksheet);
            populate_worksheet(worksheet, sheet_spec)?;
            created_sheets += 1;
        }
    }

    apply_cell_edits(&mut book, &spec.cell_edits)?;

    let details = format!(
        "Edited workbook ({} sheet(s) updated, {} created, {} cell edit(s))",
        updated_sheets,
        created_sheets,
        spec.cell_edits.len()
    );
    Ok((book, details))
}

fn init_sheet_view(worksheet: &mut Worksheet) {
    worksheet.set_active_cell("A1");
    let mut sheet_view = SheetView::default();
    sheet_view.set_workbook_view_id(0);
    let mut sheet_views = SheetViews::default();
    sheet_views.add_sheet_view_list_mut(sheet_view);
    worksheet.set_sheets_views(sheet_views);
}

fn populate_worksheet(worksheet: &mut Worksheet, spec: &SheetSpec) -> DocResult<()> {
    if !spec.headers.is_empty() {
        for (col_idx, header) in spec.headers.iter().enumerate() {
            let col_num = (col_idx + 1) as u32;
            let cell = worksheet.get_cell_mut((col_num, 1));
            cell.set_value_string(header);
            cell.get_style_mut().get_font_mut().set_bold(true);
        }
    }

    let start_row: u32 = if spec.headers.is_empty() { 1 } else { 2 };
    for (row_offset, row) in spec.rows.iter().enumerate() {
        let row_num = start_row + row_offset as u32;
        for (col_idx, value) in row.iter().enumerate() {
            if value.is_null() {
                continue;
            }
            let col_num = (col_idx + 1) as u32;
            let cell = worksheet.get_cell_mut((col_num, row_num));
            apply_cell_value(cell, value, false)?;
        }
    }

    for (col_idx, &width) in spec.column_widths.iter().enumerate() {
        if !width.is_finite() || width < 0.0 {
            return Err(DocError::InvalidInput(format!(
                "invalid column width {width} at index {col_idx} in sheet `{}`",
                spec.name
            )));
        }
        if width > 0.0 {
            let col_num = (col_idx + 1) as u32;
            worksheet
                .get_column_dimension_by_number_mut(&col_num)
                .set_width(width);
        }
    }

    Ok(())
}

fn apply_cell_edits(book: &mut Spreadsheet, edits: &[CellEdit]) -> DocResult<()> {
    for edit in edits {
        let (col, row) = parse_a1_coordinate(&edit.cell)?;
        let worksheet = book.get_sheet_by_name_mut(&edit.sheet).ok_or_else(|| {
            DocError::InvalidInput(format!(
                "target sheet `{}` not found for cell edit `{}`",
                edit.sheet, edit.cell
            ))
        })?;
        let cell = worksheet.get_cell_mut((col, row));
        apply_cell_value(cell, &edit.value, true)?;
    }
    Ok(())
}

fn apply_cell_value(cell: &mut Cell, value: &Value, clear_on_null: bool) -> DocResult<()> {
    match value {
        Value::String(s) if s.starts_with('=') => {
            let formula = &s[1..];
            if formula.trim().is_empty() {
                return Err(DocError::InvalidInput(
                    "formula cannot be empty after `=`".to_string(),
                ));
            }
            // Clear any cached value so Excel recalculates the formula cleanly.
            cell.set_blank();
            cell.set_formula(formula);
        }
        Value::String(s) => {
            cell.set_value_string(s);
        }
        Value::Number(n) => {
            let num = n.as_f64().ok_or_else(|| {
                DocError::InvalidInput(format!("non-finite numeric cell value `{n}`"))
            })?;
            cell.set_value_number(num);
        }
        Value::Bool(b) => {
            cell.set_value_bool(*b);
        }
        Value::Null => {
            if clear_on_null {
                cell.set_blank();
            }
        }
        Value::Array(_) | Value::Object(_) => {
            let serialized = serde_json::to_string(value)
                .map_err(|err| DocError::InvalidInput(format!("invalid JSON cell value: {err}")))?;
            cell.set_value_string(serialized);
        }
    }
    Ok(())
}

fn validate_sheet_name(name: &str) -> DocResult<()> {
    if name.trim().is_empty() {
        return Err(DocError::InvalidInput(
            "worksheet name cannot be empty".to_string(),
        ));
    }
    if name.encode_utf16().count() > 31 {
        return Err(DocError::InvalidInput(format!(
            "worksheet name `{name}` exceeds Excel's 31-character limit"
        )));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(DocError::InvalidInput(format!(
            "worksheet name `{name}` cannot start or end with an apostrophe"
        )));
    }
    const INVALID_CHARS: [char; 7] = [':', '\\', '/', '?', '*', '[', ']'];
    if name.chars().any(|ch| INVALID_CHARS.contains(&ch)) {
        return Err(DocError::InvalidInput(format!(
            "worksheet name `{name}` contains forbidden characters (: \\ / ? * [ ])"
        )));
    }
    Ok(())
}

/// Parses an A1 coordinate (e.g. `"B4"` or `"$B$4"`) into 1-based `(col, row)`.
fn parse_a1_coordinate(coord: &str) -> DocResult<(u32, u32)> {
    let trimmed = coord.trim();
    if trimmed.is_empty() {
        return Err(DocError::InvalidInput(
            "cell coordinate cannot be empty".to_string(),
        ));
    }

    let bytes = trimmed.as_bytes();
    let mut idx = 0;
    if bytes.get(idx) == Some(&b'$') {
        idx += 1;
    }

    let col_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
        idx += 1;
    }
    let col_str = &trimmed[col_start..idx];
    if col_str.is_empty() || col_str.len() > 3 {
        return Err(DocError::InvalidInput(format!(
            "invalid cell coordinate `{coord}`"
        )));
    }

    if bytes.get(idx) == Some(&b'$') {
        idx += 1;
    }
    let row_str = &trimmed[idx..];
    if row_str.is_empty() || !row_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DocError::InvalidInput(format!(
            "invalid cell coordinate `{coord}`"
        )));
    }

    let mut col: u32 = 0;
    for b in col_str.bytes() {
        let digit = (b.to_ascii_uppercase() - b'A') as u32 + 1;
        col = col * 26 + digit;
    }
    let row: u32 = row_str
        .parse()
        .map_err(|_| DocError::InvalidInput(format!("invalid row in cell coordinate `{coord}`")))?;

    if col == 0 || col > 16_384 || row == 0 || row > 1_048_576 {
        return Err(DocError::InvalidInput(format!(
            "cell coordinate `{coord}` is outside Excel bounds"
        )));
    }

    Ok((col, row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn creates_multi_sheet_xlsx_with_types_formulas_and_widths() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("report.xlsx");

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Q4 Report".to_string()),
            sheets: vec![
                SheetSpec {
                    name: "Revenue".to_string(),
                    headers: vec![
                        "Item".to_string(),
                        "Qty".to_string(),
                        "Price".to_string(),
                        "Total".to_string(),
                    ],
                    rows: vec![
                        vec![json!("Widget"), json!(3), json!(12.5), json!("=B2*C2")],
                        vec![json!("Gadget"), json!(2), json!(8.0), json!("=B3*C3")],
                        vec![
                            json!("Grand Total"),
                            Value::Null,
                            json!(true),
                            json!("=SUM(D2:D3)"),
                        ],
                    ],
                    column_widths: vec![22.0, 10.0, 12.0, 14.0],
                },
                SheetSpec {
                    name: "Metadata".to_string(),
                    headers: vec![],
                    rows: vec![vec![json!("tags"), json!(["alpha", "beta"])]],
                    column_widths: vec![],
                },
            ],
            ..Default::default()
        };

        let summary = build_xlsx(&path, &spec).unwrap();
        assert_eq!(summary.format, DocFormat::Xlsx);
        assert_eq!(summary.mode, DocBuildMode::Create);
        assert!(summary.bytes_written > 0);

        let book = umya_spreadsheet::reader::xlsx::read(&path).unwrap();
        assert_eq!(book.get_sheet_count(), 2);
        assert!(book.get_sheet_by_name("Sheet1").is_none());

        let rev = book.get_sheet_by_name("Revenue").unwrap();
        assert_eq!(rev.get_value("A1"), "Item");
        assert!(rev.get_style("A1").get_font().unwrap().get_bold());
        assert_eq!(rev.get_value("A2"), "Widget");
        assert_eq!(rev.get_cell("B2").unwrap().get_value_number(), Some(3.0));
        assert_eq!(rev.get_cell("C2").unwrap().get_value_number(), Some(12.5));
        assert_eq!(rev.get_cell("D2").unwrap().get_formula(), "B2*C2");
        assert_eq!(rev.get_cell("D4").unwrap().get_formula(), "SUM(D2:D3)");
        assert!(rev.get_cell("B4").is_none());
        assert_eq!(rev.get_value("C4"), "TRUE");
        assert_eq!(
            *rev.get_column_dimension_by_number(&1).unwrap().get_width(),
            22.0
        );

        let meta = book.get_sheet_by_name("Metadata").unwrap();
        assert_eq!(meta.get_value("A1"), "tags");
        assert_eq!(meta.get_value("B1"), r#"["alpha","beta"]"#);
    }

    #[test]
    fn edits_existing_xlsx_cells_and_adds_sheets() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("budget.xlsx");

        let create_spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            sheets: vec![SheetSpec {
                name: "Sheet1".to_string(),
                headers: vec!["Label".to_string(), "Amount".to_string()],
                rows: vec![
                    vec![json!("Rent"), json!(1000)],
                    vec![json!("Utilities"), json!(150)],
                ],
                column_widths: vec![],
            }],
            ..Default::default()
        };
        build_xlsx(&path, &create_spec).unwrap();

        let edit_spec = DocBuildSpec {
            mode: DocBuildMode::Edit,
            cell_edits: vec![
                CellEdit {
                    sheet: "Sheet1".to_string(),
                    cell: "B2".to_string(),
                    value: json!(1250),
                },
                CellEdit {
                    sheet: "Sheet1".to_string(),
                    cell: "B4".to_string(),
                    value: json!("=SUM(B2:B3)"),
                },
            ],
            sheets: vec![SheetSpec {
                name: "Notes".to_string(),
                headers: vec!["Note".to_string()],
                rows: vec![vec![json!("Updated")]],
                column_widths: vec![30.0],
            }],
            ..Default::default()
        };
        let summary = build_xlsx(&path, &edit_spec).unwrap();
        assert_eq!(summary.mode, DocBuildMode::Edit);

        let book = umya_spreadsheet::reader::xlsx::read(&path).unwrap();
        let s1 = book.get_sheet_by_name("Sheet1").unwrap();
        assert_eq!(s1.get_cell("B2").unwrap().get_value_number(), Some(1250.0));
        assert_eq!(s1.get_cell("B4").unwrap().get_formula(), "SUM(B2:B3)");
        assert_eq!(
            book.get_sheet_by_name("Notes").unwrap().get_value("A2"),
            "Updated"
        );
    }

    #[test]
    fn rejects_invalid_xlsx_inputs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad.xlsx");

        let empty_create = DocBuildSpec::default();
        assert!(matches!(
            build_xlsx(&path, &empty_create),
            Err(DocError::InvalidInput(_))
        ));

        // Create a valid workbook then try editing a missing sheet.
        build_xlsx(
            &path,
            &DocBuildSpec {
                sheets: vec![SheetSpec {
                    name: "Data".to_string(),
                    headers: vec![],
                    rows: vec![vec![json!(1)]],
                    column_widths: vec![],
                }],
                ..Default::default()
            },
        )
        .unwrap();

        let missing_sheet = DocBuildSpec {
            mode: DocBuildMode::Edit,
            cell_edits: vec![CellEdit {
                sheet: "NoSuchSheet".to_string(),
                cell: "A1".to_string(),
                value: json!(42),
            }],
            ..Default::default()
        };
        assert!(matches!(
            build_xlsx(&path, &missing_sheet),
            Err(DocError::InvalidInput(_))
        ));
    }
}
