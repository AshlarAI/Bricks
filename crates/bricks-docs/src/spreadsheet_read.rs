use crate::detect::truncate_chars;
use crate::types::{DEFAULT_MAX_CHARS, DocError, DocFormat, DocOutput, DocResult, ReadDocOptions};
use calamine::{Data, DataType, ExcelDateTime, Range, Reader, open_workbook_auto};
use std::path::Path;

/// Reads a spreadsheet workbook (`XLSX`, `XLS`, `XLSB`, `ODS`) into Markdown tables with pagination.
pub fn read_spreadsheet(
    path: &Path,
    format: DocFormat,
    opts: &ReadDocOptions,
) -> DocResult<DocOutput> {
    let mut workbook = open_workbook_auto(path).map_err(map_calamine_error)?;
    let sheet_names = workbook.sheet_names();

    if sheet_names.is_empty() {
        return Ok(DocOutput {
            format,
            summary: format!("{}: 0 sheet(s)", format.label()),
            content: "Workbook contains no sheets.".to_string(),
            truncated: false,
            next_hint: None,
        });
    }

    let target_name = resolve_sheet_name(&sheet_names, opts.sheet.as_deref())?;
    let parsed_range = match opts.range.as_deref() {
        Some(spec) => Some(parse_a1_range(spec)?),
        None => None,
    };

    let offset = opts.offset.unwrap_or(1).max(1);
    let limit = match opts.limit {
        Some(0) | None => 100,
        Some(n) => n,
    };

    let mut target_range: Option<Range<Data>> = None;
    let mut sheet_summaries = Vec::with_capacity(sheet_names.len());
    for name in &sheet_names {
        match workbook.worksheet_range(name) {
            Ok(range) => {
                let (rows, cols) = range.get_size();
                sheet_summaries.push(format!("{name} ({rows}x{cols})"));
                if name == &target_name {
                    target_range = Some(range);
                }
            }
            Err(err) => {
                if name == &target_name {
                    return Err(map_calamine_error(err));
                }
                sheet_summaries.push(format!("{name} (unreadable)"));
            }
        }
    }

    let summary = format!(
        "{}: {} sheet(s) — {}",
        format.label(),
        sheet_names.len(),
        sheet_summaries.join(", ")
    );
    let range = target_range
        .ok_or_else(|| DocError::Parse(format!("failed to load worksheet `{target_name}`")))?;

    let other_sheets: Vec<&str> = sheet_names
        .iter()
        .filter(|name| name.as_str() != target_name)
        .map(String::as_str)
        .collect();

    let Some((sheet_start, sheet_end)) = range.start().zip(range.end()) else {
        let has_others = !other_sheets.is_empty();
        return Ok(DocOutput {
            format,
            summary,
            content: format!("## Sheet: {target_name}\n\n(empty sheet)"),
            truncated: has_others,
            next_hint: build_next_hint(0, 1, 0, false, 0, &other_sheets),
        });
    };

    let (base_r0, base_c0, base_r1, base_c1) = match parsed_range {
        Some((r0, c0, r1, c1)) => {
            if r0 > sheet_end.0 || c0 > sheet_end.1 {
                let has_others = !other_sheets.is_empty();
                return Ok(DocOutput {
                    format,
                    summary,
                    content: format!(
                        "## Sheet: {target_name}\n\n(requested range contains no populated cells)"
                    ),
                    truncated: has_others,
                    next_hint: build_next_hint(0, 1, 0, false, 0, &other_sheets),
                });
            }
            (r0, c0, r1.min(sheet_end.0), c1.min(sheet_end.1))
        }
        None => (sheet_start.0, sheet_start.1, sheet_end.0, sheet_end.1),
    };

    let total_rows = (base_r1 - base_r0 + 1) as usize;
    let start_rel = offset - 1;
    if start_rel >= total_rows {
        let has_others = !other_sheets.is_empty();
        return Ok(DocOutput {
            format,
            summary,
            content: format!(
                "## Sheet: {target_name}\n\n(row offset {offset} exceeds {total_rows} row(s))"
            ),
            truncated: has_others,
            next_hint: build_next_hint(0, 1, 0, false, 0, &other_sheets),
        });
    }

    let slice_r0 = base_r0 + start_rel as u32;
    let slice_r1 = (slice_r0 + (limit as u32).saturating_sub(1)).min(base_r1);
    let displayed_rows = (slice_r1 - slice_r0 + 1) as usize;
    let remaining_rows = (base_r1 - slice_r1) as usize;

    let formula_range = workbook.worksheet_formula(&target_name).ok();
    let mut formulas: Vec<(String, String)> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::with_capacity(displayed_rows);

    for r in slice_r0..=slice_r1 {
        let mut row_cells = Vec::with_capacity((base_c1 - base_c0 + 1) as usize);
        for c in base_c0..=base_c1 {
            let value = range.get_value((r, c)).unwrap_or(&Data::Empty);
            let formula = formula_range
                .as_ref()
                .and_then(|fr| fr.get_value((r, c)))
                .map(|s| s.trim())
                .filter(|f| !f.is_empty())
                .map(normalize_formula);

            if let Some(ref f) = formula {
                formulas.push((format_a1_coord(r, c), f.clone()));
            }

            let raw_text = if value.is_empty() {
                formula.unwrap_or_default()
            } else {
                format_cell_data(value)
            };
            row_cells.push(escape_md_cell(&raw_text));
        }
        table_rows.push(row_cells);
    }

    let table_md = render_spreadsheet_table(base_c0, base_c1, offset == 1, &table_rows);
    let mut body = format!("## Sheet: {target_name}\n\n{table_md}");
    if !formulas.is_empty() {
        body.push_str("\n\n### Formulas\n");
        for (coord, formula) in &formulas {
            body.push_str(&format!("\n- `{coord}`: `{formula}`"));
        }
    }

    let max_chars = opts.max_chars.unwrap_or(DEFAULT_MAX_CHARS);
    let (content, char_truncated) = truncate_chars(&body, max_chars);
    let truncated = remaining_rows > 0 || char_truncated || !other_sheets.is_empty();
    let next_hint = build_next_hint(
        remaining_rows,
        offset,
        displayed_rows,
        char_truncated,
        max_chars,
        &other_sheets,
    );

    Ok(DocOutput {
        format,
        summary,
        content,
        truncated,
        next_hint,
    })
}

fn map_calamine_error(err: calamine::Error) -> DocError {
    match err {
        calamine::Error::Io(io_err) => DocError::Io(io_err),
        other => DocError::Parse(format!("failed to parse spreadsheet: {other}")),
    }
}

fn resolve_sheet_name(sheet_names: &[String], spec: Option<&str>) -> DocResult<String> {
    let Some(raw) = spec else {
        return Ok(sheet_names[0].clone());
    };
    let trimmed = raw.trim();
    if let Some(exact) = sheet_names.iter().find(|name| name.as_str() == trimmed) {
        return Ok(exact.clone());
    }
    if let Some(ci) = sheet_names
        .iter()
        .find(|name| name.eq_ignore_ascii_case(trimmed))
    {
        return Ok(ci.clone());
    }
    if let Ok(idx) = trimmed.parse::<usize>()
        && idx >= 1
        && idx <= sheet_names.len()
    {
        return Ok(sheet_names[idx - 1].clone());
    }

    Err(DocError::InvalidInput(format!(
        "sheet `{trimmed}` not found; available sheets: {}",
        sheet_names.join(", ")
    )))
}

fn parse_a1_range(spec: &str) -> DocResult<(u32, u32, u32, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(DocError::InvalidInput(
            "range specification cannot be empty".to_string(),
        ));
    }
    let (r0, c0, r1, c1) = if let Some((start_s, end_s)) = trimmed.split_once(':') {
        let (sr, sc) = parse_a1_cell(start_s)?;
        let (er, ec) = parse_a1_cell(end_s)?;
        (sr, sc, er, ec)
    } else {
        let (r, c) = parse_a1_cell(trimmed)?;
        (r, c, r, c)
    };

    if r0 > r1 || c0 > c1 {
        return Err(DocError::InvalidInput(format!(
            "invalid range `{trimmed}`: start cell must precede end cell"
        )));
    }
    Ok((r0, c0, r1, c1))
}

fn parse_a1_cell(token: &str) -> DocResult<(u32, u32)> {
    let clean = token.trim().replace('$', "");
    let split_idx = clean
        .find(|c: char| c.is_ascii_digit())
        .ok_or_else(|| DocError::InvalidInput(format!("invalid cell reference `{token}`")))?;

    let (col_part, row_part) = clean.split_at(split_idx);
    if col_part.is_empty() || !col_part.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(DocError::InvalidInput(format!(
            "invalid column in cell reference `{token}`"
        )));
    }
    if row_part.is_empty() || !row_part.chars().all(|c| c.is_ascii_digit()) {
        return Err(DocError::InvalidInput(format!(
            "invalid row in cell reference `{token}`"
        )));
    }

    let mut col_1based: u32 = 0;
    for ch in col_part.bytes() {
        let digit = (ch.to_ascii_uppercase() - b'A') as u32 + 1;
        col_1based = col_1based
            .checked_mul(26)
            .and_then(|v| v.checked_add(digit))
            .ok_or_else(|| DocError::InvalidInput(format!("column out of range in `{token}`")))?;
    }

    let row_1based: u32 = row_part
        .parse()
        .map_err(|_| DocError::InvalidInput(format!("row out of range in `{token}`")))?;
    if row_1based == 0 {
        return Err(DocError::InvalidInput(format!(
            "cell rows are 1-based in `{token}`"
        )));
    }

    Ok((row_1based - 1, col_1based - 1))
}

fn format_a1_coord(row: u32, col: u32) -> String {
    format!("{}{}", col_index_to_letters(col), row + 1)
}

fn col_index_to_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = (col % 26) as u8;
        chars.push((b'A' + rem) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn format_cell_data(data: &Data) -> String {
    match data {
        Data::Int(v) => v.to_string(),
        Data::Float(v) => {
            if *v == 0.0 {
                "0".to_string()
            } else {
                v.to_string()
            }
        }
        Data::String(s) => s.clone(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => format_excel_datetime(dt),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => e.to_string(),
        Data::Empty => String::new(),
    }
}

fn format_excel_datetime(dt: &ExcelDateTime) -> String {
    if dt.is_duration() {
        let total_secs = (dt.as_f64() * 86_400.0).round() as i64;
        let sign = if total_secs < 0 { "-" } else { "" };
        let abs = total_secs.unsigned_abs();
        let hours = abs / 3600;
        let mins = (abs % 3600) / 60;
        let secs = abs % 60;
        return format!("{sign}{hours:02}:{mins:02}:{secs:02}");
    }
    let (y, m, d, hh, mm, ss, _ms) = dt.to_ymd_hms_milli();
    if hh == 0 && mm == 0 && ss == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
    }
}

fn normalize_formula(formula: &str) -> String {
    if formula.starts_with('=') {
        formula.to_string()
    } else {
        format!("={formula}")
    }
}

fn escape_md_cell(raw: &str) -> String {
    let no_crlf = raw.replace("\r\n", " ").replace(['\r', '\n'], " ");
    no_crlf.trim().replace('|', "\\|")
}

fn render_spreadsheet_table(
    base_c0: u32,
    base_c1: u32,
    first_row_is_header: bool,
    rows: &[Vec<String>],
) -> String {
    let col_count = (base_c1 - base_c0 + 1) as usize;
    let separator = format!("| {} |", vec!["---"; col_count].join(" | "));
    let mut lines = Vec::with_capacity(rows.len() + 2);

    if first_row_is_header {
        lines.push(format!("| {} |", rows[0].join(" | ")));
        lines.push(separator);
        for row in &rows[1..] {
            lines.push(format!("| {} |", row.join(" | ")));
        }
    } else {
        let headers: Vec<String> = (base_c0..=base_c1).map(col_index_to_letters).collect();
        lines.push(format!("| {} |", headers.join(" | ")));
        lines.push(separator);
        for row in rows {
            lines.push(format!("| {} |", row.join(" | ")));
        }
    }

    lines.join("\n")
}

fn build_next_hint(
    remaining_rows: usize,
    offset: usize,
    displayed_rows: usize,
    char_truncated: bool,
    max_chars: usize,
    other_sheets: &[&str],
) -> Option<String> {
    let mut hints = Vec::new();
    if remaining_rows > 0 {
        let next_offset = offset + displayed_rows;
        hints.push(format!(
            "{remaining_rows} more row(s) remain. Pass offset: {next_offset} to read more."
        ));
    }
    if char_truncated {
        hints.push(format!(
            "Output truncated at {max_chars} character(s). Pass a smaller `range` or `limit`."
        ));
    }
    if !other_sheets.is_empty() {
        hints.push(format!(
            "Other sheet(s) available: {}. Pass sheet: \"<name>\" to switch.",
            other_sheets.join(", ")
        ));
    }
    if hints.is_empty() {
        None
    } else {
        Some(hints.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn create_test_xlsx(path: &Path) {
        let mut book = umya_spreadsheet::new_file();
        book.get_sheet_mut(&0).unwrap().set_name("Revenue");

        {
            let rev = book.get_sheet_by_name_mut("Revenue").unwrap();
            rev.get_cell_mut("A1").set_value("Product");
            rev.get_cell_mut("B1").set_value("Notes | Info");
            rev.get_cell_mut("C1").set_value("Amount");
            rev.get_cell_mut("D1").set_value("Active");

            rev.get_cell_mut("A2").set_value("Widget | Pro");
            rev.get_cell_mut("B2").set_value("Line 1\nLine 2");
            rev.get_cell_mut("C2").set_value_number(100);
            rev.get_cell_mut("D2").set_value_bool(true);

            rev.get_cell_mut("A3").set_value("Total");
            rev.get_cell_mut("B3").set_value("Summed");
            rev.get_cell_mut("C3")
                .set_formula("SUM(C2:C2)")
                .set_formula_result_default("100");
            rev.get_cell_mut("D3").set_value_bool(false);

            rev.get_cell_mut("A4").set_value("Extra Row");
            rev.get_cell_mut("B4").set_value("Details");
            rev.get_cell_mut("C4").set_value_number(42.5);
            rev.get_cell_mut("D4").set_value_bool(true);
        }

        book.new_sheet("Costs").unwrap();
        {
            let costs = book.get_sheet_by_name_mut("Costs").unwrap();
            costs.get_cell_mut("A1").set_value("Category");
            costs.get_cell_mut("B1").set_value("Cost");
            costs.get_cell_mut("A2").set_value("Hosting");
            costs.get_cell_mut("B2").set_value_number(250);
        }

        umya_spreadsheet::writer::xlsx::write(&book, path).unwrap();
    }

    #[test]
    fn reads_multi_sheet_metadata_escaping_and_formulas() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("workbook.xlsx");
        create_test_xlsx(&path);

        let out = read_spreadsheet(&path, DocFormat::Xlsx, &ReadDocOptions::default()).unwrap();
        assert_eq!(out.format, DocFormat::Xlsx);
        assert!(out.summary.contains("2 sheet(s)"));
        assert!(out.summary.contains("Revenue (4x4)"));
        assert!(out.summary.contains("Costs (2x2)"));
        assert!(
            out.content
                .contains("| Product | Notes \\| Info | Amount | Active |")
        );
        assert!(out.content.contains("| --- | --- | --- | --- |"));
        assert!(
            out.content
                .contains("| Widget \\| Pro | Line 1 Line 2 | 100 | true |")
        );
        assert!(out.content.contains("`C3`: `=SUM(C2:C2)`"));
        assert!(out.truncated);
        assert!(out.next_hint.as_deref().unwrap().contains("Costs"));
    }

    #[test]
    fn selects_sheet_case_insensitive_and_by_index() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("workbook.xlsx");
        create_test_xlsx(&path);

        let by_ci = read_spreadsheet(
            &path,
            DocFormat::Xlsx,
            &ReadDocOptions {
                sheet: Some("costs".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(by_ci.content.contains("## Sheet: Costs"));
        assert!(by_ci.content.contains("| Hosting | 250 |"));

        let by_idx = read_spreadsheet(
            &path,
            DocFormat::Xlsx,
            &ReadDocOptions {
                sheet: Some("2".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(by_idx.content.contains("## Sheet: Costs"));

        let missing = read_spreadsheet(
            &path,
            DocFormat::Xlsx,
            &ReadDocOptions {
                sheet: Some("Unknown".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(missing, DocError::InvalidInput(_)));
    }

    #[test]
    fn slices_a1_range_and_paginates_rows() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("workbook.xlsx");
        create_test_xlsx(&path);

        let page1 = read_spreadsheet(
            &path,
            DocFormat::Xlsx,
            &ReadDocOptions {
                range: Some("A1:C4".to_string()),
                offset: Some(1),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            page1
                .content
                .contains("| Product | Notes \\| Info | Amount |")
        );
        assert!(
            page1
                .content
                .contains("| Widget \\| Pro | Line 1 Line 2 | 100 |")
        );
        assert!(!page1.content.contains("Extra Row"));
        assert!(page1.truncated);
        assert!(page1.next_hint.as_deref().unwrap().contains("offset: 3"));

        let page2 = read_spreadsheet(
            &path,
            DocFormat::Xlsx,
            &ReadDocOptions {
                range: Some("A1:C4".to_string()),
                offset: Some(3),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(page2.content.contains("| A | B | C |"));
        assert!(page2.content.contains("| Extra Row | Details | 42.5 |"));
        assert!(!page2.content.contains("Widget"));
    }

    #[test]
    fn formats_all_data_variants_and_a1_coords() {
        use calamine::{CellErrorType, ExcelDateTimeType};

        assert_eq!(parse_a1_range("$B$2:$AA$10").unwrap(), (1, 1, 9, 26));
        assert_eq!(parse_a1_range("C3").unwrap(), (2, 2, 2, 2));
        assert!(parse_a1_range("B5:A1").is_err());
        assert!(parse_a1_range("A0").is_err());
        assert_eq!(format_a1_coord(0, 0), "A1");
        assert_eq!(format_a1_coord(9, 26), "AA10");
        assert_eq!(col_index_to_letters(701), "ZZ");
        assert_eq!(col_index_to_letters(702), "AAA");

        let dt = ExcelDateTime::new(45943.5, ExcelDateTimeType::DateTime, false);
        assert_eq!(format_cell_data(&Data::DateTime(dt)), "2025-10-13 12:00:00");
        let dur = ExcelDateTime::new(0.5, ExcelDateTimeType::TimeDelta, false);
        assert_eq!(format_cell_data(&Data::DateTime(dur)), "12:00:00");
        assert_eq!(
            format_cell_data(&Data::Error(CellErrorType::Div0)),
            "#DIV/0!"
        );
        assert_eq!(format_cell_data(&Data::Empty), "");
    }
}
