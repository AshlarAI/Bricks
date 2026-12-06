use crate::detect::read_zip_entry_limited;
use crate::types::{
    DocBlock, DocBuildMode, DocBuildSpec, DocBuildSummary, DocError, DocFormat, DocResult,
    TextReplacement,
};
use crate::xlsx_write::write_file_atomically;
use docx_rs::{
    AbstractNumbering, BorderType, BreakType, Docx, IndentLevel, Level, LevelJc, LevelText,
    LineSpacing, NumberFormat, Numbering, NumberingId, Paragraph, Run, Shading, SpecialIndentType,
    Start, Style, StyleType, Table, TableBorder, TableBorderPosition, TableBorders, TableCell,
    TableCellMargins, TableRow, WidthType,
};
use quick_xml::events::{BytesText, Event};
use quick_xml::reader::Reader;
use quick_xml::writer::Writer;
use std::borrow::Cow;
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// Resolves document blocks from `spec.blocks`, `spec.markdown`, and optional `spec.title`.
pub(crate) fn resolve_doc_blocks(spec: &DocBuildSpec) -> DocResult<Vec<DocBlock>> {
    let mut blocks = spec.blocks.clone();

    if let Some(md) = spec.markdown.as_deref() {
        blocks.extend(parse_markdown_blocks(md));
    }

    if let Some(title) = spec
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let starts_with_h1 = matches!(blocks.first(), Some(DocBlock::Heading { level: 1, .. }));
        if !starts_with_h1 {
            blocks.insert(
                0,
                DocBlock::Heading {
                    level: 1,
                    text: title.to_string(),
                },
            );
        }
    }

    if blocks.is_empty() {
        return Err(DocError::InvalidInput(
            "document requires non-empty `blocks`, `markdown`, or `title`".to_string(),
        ));
    }

    Ok(blocks)
}

/// Parses a lightweight subset of Markdown into structured [`DocBlock`] items.
pub(crate) fn parse_markdown_blocks(md: &str) -> Vec<DocBlock> {
    let lines: Vec<&str> = md.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code blocks: keep inner lines together as a paragraph.
        if trimmed.starts_with("```") {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let text = code_lines.join("\n");
            if !text.trim().is_empty() {
                blocks.push(DocBlock::Paragraph { text });
            }
            continue;
        }

        // ATX headings (# .. ######).
        if let Some((level, text)) = parse_heading_line(trimmed) {
            blocks.push(DocBlock::Heading { level, text });
            i += 1;
            continue;
        }

        // Pipe tables (| col1 | col2 |).
        if is_pipe_table_line(trimmed) {
            let mut raw_rows = Vec::new();
            while i < lines.len() && is_pipe_table_line(lines[i].trim()) {
                raw_rows.push(parse_pipe_row(lines[i].trim()));
                i += 1;
            }
            if raw_rows.len() >= 2 && is_separator_row(&raw_rows[1]) {
                let headers = raw_rows.remove(0);
                raw_rows.remove(0);
                blocks.push(DocBlock::Table {
                    headers,
                    rows: raw_rows,
                });
            } else {
                blocks.push(DocBlock::Table {
                    headers: Vec::new(),
                    rows: raw_rows,
                });
            }
            continue;
        }

        // Bullet list (- item or * item).
        if parse_bullet_line(lines[i]).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = parse_bullet_line(lines[i]) {
                    items.push(item);
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(DocBlock::BulletList { items });
            continue;
        }

        // Numbered list (1. item).
        if parse_numbered_line(lines[i]).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = parse_numbered_line(lines[i]) {
                    items.push(item);
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(DocBlock::NumberedList { items });
            continue;
        }

        // Paragraph: collect contiguous plain text lines until a blank line or block opener.
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let cur = lines[i].trim();
            if cur.is_empty()
                || cur.starts_with("```")
                || parse_heading_line(cur).is_some()
                || is_pipe_table_line(cur)
                || parse_bullet_line(lines[i]).is_some()
                || parse_numbered_line(lines[i]).is_some()
            {
                break;
            }
            para_lines.push(cur);
            i += 1;
        }
        if !para_lines.is_empty() {
            blocks.push(DocBlock::Paragraph {
                text: para_lines.join(" "),
            });
        }
    }

    blocks
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    if text.is_empty() {
        return None;
    }
    Some((hashes as u8, text.to_string()))
}

fn parse_bullet_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))?;
    Some(rest.trim().to_string())
}

fn parse_numbered_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let after_digits = &trimmed[digits..];
    let rest = after_digits.strip_prefix(". ")?;
    Some(rest.trim().to_string())
}

fn is_pipe_table_line(trimmed: &str) -> bool {
    trimmed.starts_with('|') && trimmed[1..].contains('|')
}

fn parse_pipe_row(trimmed: &str) -> Vec<String> {
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let c = cell.trim();
            !c.is_empty() && c.contains('-') && c.bytes().all(|b| matches!(b, b'-' | b':' | b' '))
        })
}

/// Validates and applies XML-safe text replacements across selected entries of an OOXML ZIP archive.
pub(crate) fn edit_zip_xml_entries<P>(
    path: &Path,
    should_edit: P,
    replacements: &[TextReplacement],
) -> DocResult<(usize, usize, usize)>
where
    P: Fn(&str) -> bool,
{
    if replacements.is_empty() {
        return Err(DocError::InvalidInput(
            "edit mode requires at least one entry in `replacements`".to_string(),
        ));
    }
    for r in replacements {
        if r.find.is_empty() {
            return Err(DocError::InvalidInput(
                "replacement `find` text cannot be empty".to_string(),
            ));
        }
    }

    let file = File::open(path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|err| DocError::Parse(format!("invalid archive `{}`: {err}", path.display())))?;

    let mut modified_parts = 0usize;
    let mut total_replacements = 0usize;

    let bytes_written = write_file_atomically(path, |out_file| {
        let mut writer = ZipWriter::new(out_file);

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|err| DocError::Parse(format!("failed to read archive entry: {err}")))?;
            let name = entry.name().to_string();

            let mut options = SimpleFileOptions::default().compression_method(entry.compression());
            if let Some(mode) = entry.unix_mode() {
                options = options.unix_permissions(mode);
            }
            if let Some(mtime) = entry.last_modified() {
                options = options.last_modified_time(mtime);
            }

            if entry.is_dir() {
                writer.add_directory(&name, options).map_err(|err| {
                    DocError::Build(format!("failed to write zip directory: {err}"))
                })?;
                continue;
            }

            let raw_bytes = read_zip_entry_limited(&mut entry, &name)?;
            let out_bytes = if should_edit(&name) {
                let xml_str = String::from_utf8(raw_bytes).map_err(|err| {
                    DocError::Parse(format!("non-UTF-8 XML in archive entry `{name}`: {err}"))
                })?;
                let (updated, count) = replace_xml_text_nodes(&xml_str, replacements, &name)?;
                if count > 0 {
                    modified_parts += 1;
                    total_replacements += count;
                }
                updated
            } else {
                raw_bytes
            };

            writer.start_file(&name, options).map_err(|err| {
                DocError::Build(format!("failed to start zip entry `{name}`: {err}"))
            })?;
            writer.write_all(&out_bytes)?;
        }

        writer
            .finish()
            .map_err(|err| DocError::Build(format!("failed to finalize zip archive: {err}")))?;
        Ok(())
    })?;

    Ok((bytes_written, modified_parts, total_replacements))
}

/// Replaces text inside XML text segments while keeping tags, attributes, and entities valid.
pub(crate) fn replace_xml_text_nodes(
    xml: &str,
    replacements: &[TextReplacement],
    entry_name: &str,
) -> DocResult<(Vec<u8>, usize)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Vec::with_capacity(xml.len()));

    let mut pending_text = String::new();
    let mut pending_raw: Vec<Event<'static>> = Vec::new();
    let mut total_matches = 0usize;

    loop {
        let event = reader
            .read_event()
            .map_err(|err| DocError::Parse(format!("malformed XML in `{entry_name}`: {err}")))?;

        match event {
            Event::Text(text) => {
                pending_text.push_str(text.xml10_content().as_ref());
                pending_raw.push(Event::Text(text.into_owned()));
            }
            Event::GeneralRef(entity) => {
                if let Some(resolved) = resolve_general_ref(&entity)? {
                    pending_text.push_str(&resolved);
                    pending_raw.push(Event::GeneralRef(entity.into_owned()));
                } else {
                    flush_pending_text(
                        &mut writer,
                        &mut pending_text,
                        &mut pending_raw,
                        replacements,
                        &mut total_matches,
                    )?;
                    writer
                        .write_event(Event::GeneralRef(entity))
                        .map_err(xml_write_err)?;
                }
            }
            Event::Eof => {
                flush_pending_text(
                    &mut writer,
                    &mut pending_text,
                    &mut pending_raw,
                    replacements,
                    &mut total_matches,
                )?;
                break;
            }
            other => {
                flush_pending_text(
                    &mut writer,
                    &mut pending_text,
                    &mut pending_raw,
                    replacements,
                    &mut total_matches,
                )?;
                writer.write_event(other).map_err(xml_write_err)?;
            }
        }
    }

    Ok((writer.into_inner(), total_matches))
}

fn flush_pending_text(
    writer: &mut Writer<Vec<u8>>,
    pending_text: &mut String,
    pending_raw: &mut Vec<Event<'static>>,
    replacements: &[TextReplacement],
    total_matches: &mut usize,
) -> DocResult<()> {
    if pending_raw.is_empty() {
        return Ok(());
    }

    let has_match = replacements.iter().any(|r| pending_text.contains(&r.find));
    if !has_match {
        for event in pending_raw.drain(..) {
            writer.write_event(event).map_err(xml_write_err)?;
        }
        pending_text.clear();
        return Ok(());
    }

    let mut current = std::mem::take(pending_text);
    pending_raw.clear();

    for r in replacements {
        let count = current.matches(&r.find).count();
        if count > 0 {
            *total_matches += count;
            current = current.replace(&r.find, &r.replace);
        }
    }

    let escaped = quick_xml::escape::escape(&current);
    writer
        .write_event(Event::Text(BytesText::from_escaped(escaped.as_ref())))
        .map_err(xml_write_err)?;
    Ok(())
}

fn resolve_general_ref(
    entity: &quick_xml::events::BytesRef<'_>,
) -> DocResult<Option<Cow<'static, str>>> {
    if entity.is_char_ref() {
        let ch = entity
            .resolve_char_ref()
            .map_err(|err| DocError::Parse(format!("invalid XML char ref: {err}")))?;
        return Ok(ch.map(|c| Cow::Owned(c.to_string())));
    }
    let resolved = match entity.as_ref() {
        "lt" => Some(Cow::Borrowed("<")),
        "gt" => Some(Cow::Borrowed(">")),
        "amp" => Some(Cow::Borrowed("&")),
        "apos" => Some(Cow::Borrowed("'")),
        "quot" => Some(Cow::Borrowed("\"")),
        _ => None,
    };
    Ok(resolved)
}

fn xml_write_err(err: std::io::Error) -> DocError {
    DocError::Build(format!("failed to serialize XML: {err}"))
}

/// Creates or edits a `.docx` Word document according to `spec`.
pub fn build_docx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    match spec.mode {
        DocBuildMode::Create => create_docx(path, spec),
        DocBuildMode::Edit => edit_docx(path, spec),
    }
}

fn create_docx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    let blocks = resolve_doc_blocks(spec)?;
    let block_count = blocks.len();

    let mut docx = Docx::new()
        .default_size(22)
        .default_line_spacing(LineSpacing::new().line(276).after(120));

    for level in 1..=6u8 {
        let (half_pts, before, after) = heading_metrics(level);
        let style = Style::new(format!("Heading{level}"), StyleType::Paragraph)
            .name(format!("Heading {level}"))
            .size(half_pts)
            .bold()
            .color("1E293B")
            .outline_lvl((level - 1) as usize)
            .line_spacing(LineSpacing::new().before(before).after(after));
        docx = docx.add_style(style);
    }

    let has_bullets = blocks
        .iter()
        .any(|b| matches!(b, DocBlock::BulletList { items } if !items.is_empty()));
    if has_bullets {
        docx = docx
            .add_abstract_numbering(
                AbstractNumbering::new(1).add_level(
                    Level::new(
                        0,
                        Start::new(1),
                        NumberFormat::new("bullet"),
                        LevelText::new("•"),
                        LevelJc::new("left"),
                    )
                    .indent(
                        Some(720),
                        Some(SpecialIndentType::Hanging(360)),
                        None,
                        None,
                    ),
                ),
            )
            .add_numbering(Numbering::new(1, 1));
    }

    let mut next_num_id: usize = 2;
    let mut prev_was_table = false;

    for block in blocks {
        let is_table = matches!(block, DocBlock::Table { .. });
        if prev_was_table && is_table {
            // Separate adjacent tables with an empty paragraph so Word does not merge them.
            docx = docx.add_paragraph(Paragraph::new());
        }

        match block {
            DocBlock::Heading { level, text } => {
                let lvl = level.clamp(1, 6);
                let (half_pts, before, after) = heading_metrics(lvl);
                let style_id = format!("Heading{lvl}");
                let mut para = Paragraph::new()
                    .style(&style_id)
                    .outline_lvl((lvl - 1) as usize)
                    .line_spacing(LineSpacing::new().before(before).after(after));
                para = para.add_run(
                    run_with_newlines(&text)
                        .bold()
                        .size(half_pts)
                        .color("1E293B"),
                );
                docx = docx.add_paragraph(para);
            }
            DocBlock::Paragraph { text } => {
                let para = Paragraph::new()
                    .line_spacing(LineSpacing::new().line(276).after(140))
                    .add_run(run_with_newlines(&text).size(22));
                docx = docx.add_paragraph(para);
            }
            DocBlock::BulletList { items } => {
                for item in items {
                    let para = Paragraph::new()
                        .numbering(NumberingId::new(1), IndentLevel::new(0))
                        .line_spacing(LineSpacing::new().line(260).after(60))
                        .add_run(run_with_newlines(&item).size(22));
                    docx = docx.add_paragraph(para);
                }
            }
            DocBlock::NumberedList { items } => {
                if !items.is_empty() {
                    let num_id = next_num_id;
                    next_num_id += 1;
                    docx = docx
                        .add_abstract_numbering(
                            AbstractNumbering::new(num_id).add_level(
                                Level::new(
                                    0,
                                    Start::new(1),
                                    NumberFormat::new("decimal"),
                                    LevelText::new("%1."),
                                    LevelJc::new("left"),
                                )
                                .indent(
                                    Some(720),
                                    Some(SpecialIndentType::Hanging(360)),
                                    None,
                                    None,
                                ),
                            ),
                        )
                        .add_numbering(Numbering::new(num_id, num_id));

                    for item in items {
                        let para = Paragraph::new()
                            .numbering(NumberingId::new(num_id), IndentLevel::new(0))
                            .line_spacing(LineSpacing::new().line(260).after(60))
                            .add_run(run_with_newlines(&item).size(22));
                        docx = docx.add_paragraph(para);
                    }
                }
            }
            DocBlock::Table { headers, rows } => {
                if let Some(table) = build_docx_table(&headers, &rows) {
                    docx = docx.add_table(table);
                }
            }
            DocBlock::PageBreak => {
                docx = docx
                    .add_paragraph(Paragraph::new().add_run(Run::new().add_break(BreakType::Page)));
            }
        }

        prev_was_table = is_table;
    }

    let bytes_written = write_file_atomically(path, |file| {
        docx.build()
            .pack(file)
            .map_err(|err| DocError::Build(format!("failed to pack docx archive: {err}")))
    })?;

    Ok(DocBuildSummary {
        format: DocFormat::Docx,
        mode: DocBuildMode::Create,
        bytes_written,
        details: format!("Created DOCX with {block_count} content block(s)"),
    })
}

fn edit_docx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    if !spec.blocks.is_empty()
        || spec.markdown.is_some()
        || !spec.sheets.is_empty()
        || !spec.cell_edits.is_empty()
        || !spec.slides.is_empty()
    {
        return Err(DocError::InvalidInput(
            "DOCX edit mode only supports `replacements`; `blocks`, `markdown`, `sheets`, `cell_edits`, and `slides` are not allowed in edit mode".to_string(),
        ));
    }

    let (bytes_written, modified_parts, total_replacements) =
        edit_zip_xml_entries(path, is_docx_editable_xml, &spec.replacements)?;

    Ok(DocBuildSummary {
        format: DocFormat::Docx,
        mode: DocBuildMode::Edit,
        bytes_written,
        details: format!(
            "Edited DOCX ({total_replacements} replacement(s) applied across {modified_parts} XML part(s))"
        ),
    })
}

fn is_docx_editable_xml(name: &str) -> bool {
    name == "word/document.xml"
        || (name.starts_with("word/header") && name.ends_with(".xml"))
        || (name.starts_with("word/footer") && name.ends_with(".xml"))
}

fn heading_metrics(level: u8) -> (usize, u32, u32) {
    match level {
        1 => (40, 240, 120),
        2 => (32, 200, 100),
        3 => (26, 160, 80),
        4 => (24, 140, 60),
        5 => (22, 120, 60),
        _ => (20, 100, 40),
    }
}

fn run_with_newlines(text: &str) -> Run {
    let mut run = Run::new();
    let mut lines = text.split('\n');
    if let Some(first) = lines.next() {
        run = run.add_text(first);
    }
    for line in lines {
        run = run.add_break(BreakType::TextWrapping).add_text(line);
    }
    run
}

fn build_docx_table(headers: &[String], rows: &[Vec<String>]) -> Option<Table> {
    let num_cols = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if num_cols == 0 {
        return None;
    }

    const TABLE_WIDTH_DXA: usize = 9000;
    let col_width = (TABLE_WIDTH_DXA / num_cols).max(600);
    let grid = vec![col_width; num_cols];

    let mut table_rows = Vec::new();
    if !headers.is_empty() {
        let cells = (0..num_cols)
            .map(|c| {
                let text = headers.get(c).map(String::as_str).unwrap_or("");
                TableCell::new()
                    .width(col_width, WidthType::Dxa)
                    .shading(Shading::new().fill("E2E8F0"))
                    .add_paragraph(
                        Paragraph::new()
                            .line_spacing(LineSpacing::new().before(40).after(40))
                            .add_run(run_with_newlines(text).bold().size(20)),
                    )
            })
            .collect();
        table_rows.push(TableRow::new(cells));
    }

    for row in rows {
        let cells = (0..num_cols)
            .map(|c| {
                let text = row.get(c).map(String::as_str).unwrap_or("");
                TableCell::new()
                    .width(col_width, WidthType::Dxa)
                    .add_paragraph(
                        Paragraph::new()
                            .line_spacing(LineSpacing::new().before(40).after(40))
                            .add_run(run_with_newlines(text).size(20)),
                    )
            })
            .collect();
        table_rows.push(TableRow::new(cells));
    }

    let border_positions = [
        TableBorderPosition::Top,
        TableBorderPosition::Left,
        TableBorderPosition::Bottom,
        TableBorderPosition::Right,
        TableBorderPosition::InsideH,
        TableBorderPosition::InsideV,
    ];
    let mut borders = TableBorders::new();
    for pos in border_positions {
        borders = borders.set(
            TableBorder::new(pos)
                .border_type(BorderType::Single)
                .size(4)
                .color("CBD5E1"),
        );
    }

    let table = Table::new(table_rows)
        .set_grid(grid)
        .width(col_width * num_cols, WidthType::Dxa)
        .set_borders(borders)
        .margins(TableCellMargins::new().margin(80, 120, 80, 120));

    Some(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use tempfile::tempdir;

    fn read_zip_text(path: &Path, entry_name: &str) -> String {
        let file = File::open(path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        let mut entry = archive.by_name(entry_name).unwrap();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        text
    }

    fn assert_all_xml_entries_well_formed(path: &Path) {
        let file = File::open(path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().to_string();
            if name.ends_with(".xml") || name.ends_with(".rels") {
                let bytes = read_zip_entry_limited(&mut entry, &name).unwrap();
                let xml = String::from_utf8(bytes).unwrap();
                let mut reader = Reader::from_str(&xml);
                while reader.read_event().unwrap() != Event::Eof {}
            }
        }
    }

    #[test]
    fn creates_docx_from_markdown_with_title_lists_and_table() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("from_md.docx");

        let md = "\
## Summary

Project milestones are on track.

- Design approved
- Implementation complete

1. Run tests
2. Ship release

| Metric | Value |
| --- | --- |
| Coverage | 95% |
| Status | Green |
";

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Release Readiness".to_string()),
            markdown: Some(md.to_string()),
            ..Default::default()
        };

        let summary = build_docx(&path, &spec).unwrap();
        assert_eq!(summary.format, DocFormat::Docx);
        assert_eq!(summary.mode, DocBuildMode::Create);
        assert!(summary.bytes_written > 0);

        assert_all_xml_entries_well_formed(&path);

        let doc_xml = read_zip_text(&path, "word/document.xml");
        assert!(doc_xml.contains("Release Readiness"));
        assert!(doc_xml.contains("Heading1"));
        assert!(doc_xml.contains("Design approved"));
        assert!(doc_xml.contains("Run tests"));
        assert!(doc_xml.contains("Coverage"));
        assert!(doc_xml.contains("95%"));

        let parsed = docx_rs::read_docx(&std::fs::read(&path).unwrap()).unwrap();
        assert!(!parsed.document.children.is_empty());
    }

    #[test]
    fn creates_docx_from_structured_blocks_including_page_break() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("from_blocks.docx");

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Ignored Duplicate".to_string()),
            blocks: vec![
                DocBlock::Heading {
                    level: 1,
                    text: "Existing H1".to_string(),
                },
                DocBlock::Paragraph {
                    text: "Hello {{CLIENT}} & team".to_string(),
                },
                DocBlock::PageBreak,
                DocBlock::Table {
                    headers: vec!["Key".to_string(), "Val".to_string()],
                    rows: vec![vec!["Owner".to_string(), "{{OWNER}}".to_string()]],
                },
            ],
            ..Default::default()
        };

        build_docx(&path, &spec).unwrap();
        assert_all_xml_entries_well_formed(&path);
        let doc_xml = read_zip_text(&path, "word/document.xml");
        assert!(doc_xml.contains("Existing H1"));
        assert!(!doc_xml.contains("Ignored Duplicate"));
        assert!(doc_xml.contains("{{CLIENT}}"));
        assert!(doc_xml.contains("<w:br w:type=\"page\""));
    }

    #[test]
    fn edits_docx_safely_with_xml_special_characters() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("template.docx");

        build_docx(
            &path,
            &DocBuildSpec {
                blocks: vec![
                    DocBlock::Heading {
                        level: 1,
                        text: "Contract for {{NAME}}".to_string(),
                    },
                    DocBlock::Paragraph {
                        text: "Terms: A & B for {{NAME}}".to_string(),
                    },
                ],
                ..Default::default()
            },
        )
        .unwrap();

        let edit_spec = DocBuildSpec {
            mode: DocBuildMode::Edit,
            replacements: vec![
                TextReplacement {
                    find: "{{NAME}}".to_string(),
                    replace: "Acme <R&D> & Sons".to_string(),
                },
                TextReplacement {
                    find: "A & B".to_string(),
                    replace: "X < Y > Z".to_string(),
                },
            ],
            ..Default::default()
        };

        let summary = build_docx(&path, &edit_spec).unwrap();
        assert_eq!(summary.mode, DocBuildMode::Edit);
        assert_all_xml_entries_well_formed(&path);

        let doc_xml = read_zip_text(&path, "word/document.xml");
        assert!(doc_xml.contains("Acme &lt;R&amp;D&gt; &amp; Sons"));
        assert!(doc_xml.contains("X &lt; Y &gt; Z"));
        assert!(!doc_xml.contains("{{NAME}}"));

        // Ensure docx-rs still parses the edited file cleanly.
        let parsed = docx_rs::read_docx(&std::fs::read(&path).unwrap()).unwrap();
        assert!(!parsed.document.children.is_empty());
    }

    #[test]
    fn rejects_invalid_docx_edit_inputs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("err.docx");

        let bad_edit_with_blocks = DocBuildSpec {
            mode: DocBuildMode::Edit,
            blocks: vec![DocBlock::Paragraph {
                text: "nope".to_string(),
            }],
            replacements: vec![TextReplacement {
                find: "a".to_string(),
                replace: "b".to_string(),
            }],
            ..Default::default()
        };
        assert!(matches!(
            build_docx(&path, &bad_edit_with_blocks),
            Err(DocError::InvalidInput(_))
        ));

        let empty_replacements = DocBuildSpec {
            mode: DocBuildMode::Edit,
            ..Default::default()
        };
        assert!(matches!(
            build_docx(&path, &empty_replacements),
            Err(DocError::InvalidInput(_))
        ));
    }

    #[test]
    fn edits_docx_headers_and_footers_preserving_xml() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("header_footer.docx");

        let header = docx_rs::Header::new()
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("CONFIDENTIAL — {{ORG}}")));
        let footer = docx_rs::Footer::new()
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("© {{ORG}} & Partners")));
        let file = File::create(&path).unwrap();
        Docx::new()
            .header(header)
            .footer(footer)
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Body for {{ORG}}")))
            .build()
            .pack(file)
            .unwrap();

        build_docx(
            &path,
            &DocBuildSpec {
                mode: DocBuildMode::Edit,
                replacements: vec![TextReplacement {
                    find: "{{ORG}} & Partners".to_string(),
                    replace: "Bricks <Labs> & Co".to_string(),
                }],
                ..Default::default()
            },
        )
        .unwrap();

        build_docx(
            &path,
            &DocBuildSpec {
                mode: DocBuildMode::Edit,
                replacements: vec![TextReplacement {
                    find: "{{ORG}}".to_string(),
                    replace: "Bricks <Labs>".to_string(),
                }],
                ..Default::default()
            },
        )
        .unwrap();

        assert_all_xml_entries_well_formed(&path);
        assert!(read_zip_text(&path, "word/header1.xml").contains("Bricks &lt;Labs&gt;"));
        assert!(read_zip_text(&path, "word/footer1.xml").contains("Bricks &lt;Labs&gt; &amp; Co"));
        assert!(read_zip_text(&path, "word/document.xml").contains("Bricks &lt;Labs&gt;"));
    }
}
