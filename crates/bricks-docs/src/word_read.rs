use crate::detect::{read_zip_entry_limited, truncate_chars};
use crate::types::{DEFAULT_MAX_CHARS, DocError, DocFormat, DocOutput, DocResult, ReadDocOptions};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::reader::Reader;
use std::fs::File;
use std::path::Path;
use zip::ZipArchive;
use zip::result::ZipError;

/// Reads a Word OpenXML document (`.docx`) into paginated Markdown.
pub fn read_docx(path: &Path, opts: &ReadDocOptions) -> DocResult<DocOutput> {
    let bytes = read_archive_entry(path, "word/document.xml")?;
    let xml = String::from_utf8(bytes)
        .map_err(|e| DocError::Parse(format!("invalid UTF-8 in word/document.xml: {e}")))?;
    let blocks = parse_docx_xml(&xml)?;
    finalize_word_output(DocFormat::Docx, &blocks, opts)
}

/// Reads an OpenDocument Text file (`.odt`) into paginated Markdown.
pub fn read_odt(path: &Path, opts: &ReadDocOptions) -> DocResult<DocOutput> {
    let bytes = read_archive_entry(path, "content.xml")?;
    let xml = String::from_utf8(bytes)
        .map_err(|e| DocError::Parse(format!("invalid UTF-8 in content.xml: {e}")))?;
    let blocks = parse_odt_xml(&xml)?;
    finalize_word_output(DocFormat::Odt, &blocks, opts)
}

fn read_archive_entry(path: &Path, entry_name: &str) -> DocResult<Vec<u8>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file).map_err(map_zip_error)?;
    let mut entry = archive.by_name(entry_name).map_err(|err| match err {
        ZipError::FileNotFound => {
            DocError::Parse(format!("missing `{entry_name}` in document archive"))
        }
        other => map_zip_error(other),
    })?;
    read_zip_entry_limited(&mut entry, entry_name)
}

fn map_zip_error(err: ZipError) -> DocError {
    match err {
        ZipError::Io(io_err) => DocError::Io(io_err),
        other => DocError::Parse(format!("invalid ZIP document container: {other}")),
    }
}

#[derive(Debug, Clone)]
enum ParsedBlock {
    Heading { level: usize, text: String },
    Paragraph(String),
    ListItem { level: usize, text: String },
    Table(Vec<Vec<String>>),
}

#[derive(Debug, Default)]
struct DocxParaState {
    heading_level: Option<usize>,
    is_list: bool,
    list_level: usize,
    text: String,
}

fn parse_docx_xml(xml: &str) -> DocResult<Vec<ParsedBlock>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks = Vec::new();
    let mut fallback_depth = 0usize;
    let mut skip_text_depth = 0usize;
    let mut table_depth = 0usize;
    let mut in_cell = false;
    let mut cell_paragraphs: Vec<String> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_table: Vec<Vec<String>> = Vec::new();
    let mut para_stack: Vec<DocxParaState> = Vec::new();
    let mut in_w_t = false;

    loop {
        match reader
            .read_event()
            .map_err(|e| DocError::Parse(format!("failed to parse word/document.xml: {e}")))?
        {
            Event::Eof => break,
            Event::Start(ref e) => {
                let local = e.local_name();
                let local_str = local.as_ref();
                if fallback_depth > 0 {
                    if local_str == "Fallback" {
                        fallback_depth += 1;
                    }
                    continue;
                }
                match local_str {
                    "Fallback" => fallback_depth += 1,
                    "tbl" => {
                        table_depth += 1;
                        if table_depth == 1 {
                            current_table.clear();
                        }
                    }
                    "tr" if table_depth == 1 => current_row.clear(),
                    "tc" if table_depth == 1 => {
                        in_cell = true;
                        cell_paragraphs.clear();
                    }
                    "p" => para_stack.push(DocxParaState::default()),
                    "pStyle" => apply_docx_pstyle(para_stack.last_mut(), e),
                    "numPr" => {
                        if let Some(state) = para_stack.last_mut() {
                            state.is_list = true;
                        }
                    }
                    "ilvl" => apply_docx_ilvl(para_stack.last_mut(), e),
                    "t" if !para_stack.is_empty() && skip_text_depth == 0 => in_w_t = true,
                    "instrText" | "delText" => skip_text_depth += 1,
                    "tab" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_tab(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    "br" | "cr" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_line_break(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                if fallback_depth > 0 {
                    continue;
                }
                match e.local_name().as_ref() {
                    "pStyle" => apply_docx_pstyle(para_stack.last_mut(), e),
                    "numPr" => {
                        if let Some(state) = para_stack.last_mut() {
                            state.is_list = true;
                        }
                    }
                    "ilvl" => apply_docx_ilvl(para_stack.last_mut(), e),
                    "tab" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_tab(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    "br" | "cr" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_line_break(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) => {
                if fallback_depth == 0
                    && in_w_t
                    && skip_text_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    state.text.push_str(&e.xml10_content());
                }
            }
            Event::CData(ref e) => {
                if fallback_depth == 0
                    && in_w_t
                    && skip_text_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    state.text.push_str(&e.xml10_content());
                }
            }
            Event::GeneralRef(ref e) => {
                if fallback_depth == 0
                    && in_w_t
                    && skip_text_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    append_general_ref(&mut state.text, e);
                }
            }
            Event::End(ref e) => {
                let local = e.local_name();
                let local_str = local.as_ref();
                if fallback_depth > 0 {
                    if local_str == "Fallback" {
                        fallback_depth -= 1;
                    }
                    continue;
                }
                match local_str {
                    "instrText" | "delText" => {
                        skip_text_depth = skip_text_depth.saturating_sub(1);
                    }
                    "t" => in_w_t = false,
                    "p" => {
                        if let Some(state) = para_stack.pop() {
                            let text = normalize_inline_text(&state.text);
                            if !text.is_empty() {
                                if in_cell && table_depth == 1 {
                                    cell_paragraphs.push(text);
                                } else if let Some(level) = state.heading_level {
                                    blocks.push(ParsedBlock::Heading { level, text });
                                } else if state.is_list {
                                    blocks.push(ParsedBlock::ListItem {
                                        level: state.list_level,
                                        text,
                                    });
                                } else {
                                    blocks.push(ParsedBlock::Paragraph(text));
                                }
                            }
                        }
                    }
                    "tc" if table_depth == 1 => {
                        in_cell = false;
                        current_row.push(cell_paragraphs.join(" "));
                    }
                    "tr" if table_depth == 1 => {
                        if !current_row.is_empty() {
                            current_table.push(std::mem::take(&mut current_row));
                        }
                    }
                    "tbl" => {
                        if table_depth == 1 && !current_table.is_empty() {
                            blocks.push(ParsedBlock::Table(std::mem::take(&mut current_table)));
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Ok(blocks)
}

fn apply_docx_pstyle(state: Option<&mut DocxParaState>, e: &BytesStart<'_>) {
    let Some(state) = state else {
        return;
    };
    if let Some(val) = attr_value(e, "val")
        && let Some(level) = parse_heading_style(&val)
    {
        state.heading_level = Some(level);
    }
}

fn apply_docx_ilvl(state: Option<&mut DocxParaState>, e: &BytesStart<'_>) {
    let Some(state) = state else {
        return;
    };
    if let Some(val) = attr_value(e, "val")
        && let Ok(level) = val.trim().parse::<usize>()
    {
        state.list_level = level;
    }
}

fn parse_heading_style(style: &str) -> Option<usize> {
    let lower = style.trim().to_ascii_lowercase();
    if lower == "title" {
        return Some(1);
    }
    if let Some(rest) = lower.strip_prefix("heading") {
        let digits = rest.trim();
        if let Ok(level) = digits.parse::<usize>()
            && (1..=6).contains(&level)
        {
            return Some(level);
        }
    }
    None
}

#[derive(Debug, Default)]
struct OdtParaState {
    heading_level: Option<usize>,
    is_list: bool,
    list_level: usize,
    text: String,
}

fn parse_odt_xml(xml: &str) -> DocResult<Vec<ParsedBlock>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks = Vec::new();
    let mut in_body = false;
    let mut in_office_text = false;
    let mut skip_depth = 0usize;
    let mut table_depth = 0usize;
    let mut in_cell = false;
    let mut cell_paragraphs: Vec<String> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_table: Vec<Vec<String>> = Vec::new();
    let mut list_depth = 0usize;
    let mut list_item_first_para: Vec<bool> = Vec::new();
    let mut para_stack: Vec<OdtParaState> = Vec::new();

    loop {
        match reader
            .read_event()
            .map_err(|e| DocError::Parse(format!("failed to parse content.xml: {e}")))?
        {
            Event::Eof => break,
            Event::Start(ref e) => {
                let local = e.local_name();
                let local_str = local.as_ref();
                if skip_depth > 0 {
                    if matches!(
                        local_str,
                        "annotation" | "tracked-changes" | "note-citation"
                    ) {
                        skip_depth += 1;
                    }
                    continue;
                }
                match local_str {
                    "body" => in_body = true,
                    "text" if in_body => in_office_text = true,
                    "annotation" | "tracked-changes" | "note-citation" if in_office_text => {
                        skip_depth += 1;
                    }
                    "table" if in_office_text => {
                        table_depth += 1;
                        if table_depth == 1 {
                            current_table.clear();
                        }
                    }
                    "table-row" if in_office_text && table_depth == 1 => current_row.clear(),
                    "table-cell" if in_office_text && table_depth == 1 => {
                        in_cell = true;
                        cell_paragraphs.clear();
                    }
                    "list" if in_office_text => list_depth += 1,
                    "list-item" if in_office_text => list_item_first_para.push(true),
                    "h" if in_office_text => {
                        let level = attr_value(e, "outline-level")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .map(|lvl| lvl.clamp(1, 6))
                            .unwrap_or(1);
                        para_stack.push(OdtParaState {
                            heading_level: Some(level),
                            ..Default::default()
                        });
                    }
                    "p" if in_office_text => {
                        let mut is_list = false;
                        let mut list_level = 0usize;
                        if !in_cell
                            && list_depth > 0
                            && let Some(first) = list_item_first_para.last_mut()
                            && *first
                        {
                            *first = false;
                            is_list = true;
                            list_level = list_depth - 1;
                        }
                        para_stack.push(OdtParaState {
                            is_list,
                            list_level,
                            ..Default::default()
                        });
                    }
                    "s" if in_office_text => apply_odt_spaces(para_stack.last_mut(), e),
                    "tab" if in_office_text => {
                        if let Some(state) = para_stack.last_mut() {
                            push_tab(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    "line-break" if in_office_text => {
                        if let Some(state) = para_stack.last_mut() {
                            push_line_break(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(ref e) => {
                if !in_office_text || skip_depth > 0 {
                    continue;
                }
                match e.local_name().as_ref() {
                    "s" => apply_odt_spaces(para_stack.last_mut(), e),
                    "tab" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_tab(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    "line-break" => {
                        if let Some(state) = para_stack.last_mut() {
                            push_line_break(&mut state.text, in_cell && table_depth == 1);
                        }
                    }
                    "covered-table-cell" if table_depth == 1 => {
                        current_row.push(String::new());
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) => {
                if in_office_text
                    && skip_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    state.text.push_str(&e.xml10_content());
                }
            }
            Event::CData(ref e) => {
                if in_office_text
                    && skip_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    state.text.push_str(&e.xml10_content());
                }
            }
            Event::GeneralRef(ref e) => {
                if in_office_text
                    && skip_depth == 0
                    && let Some(state) = para_stack.last_mut()
                {
                    append_general_ref(&mut state.text, e);
                }
            }
            Event::End(ref e) => {
                let local = e.local_name();
                let local_str = local.as_ref();
                if skip_depth > 0 {
                    if matches!(
                        local_str,
                        "annotation" | "tracked-changes" | "note-citation"
                    ) {
                        skip_depth -= 1;
                    }
                    continue;
                }
                match local_str {
                    "text" if in_body => in_office_text = false,
                    "body" => in_body = false,
                    "h" | "p" if in_office_text => {
                        if let Some(state) = para_stack.pop() {
                            let text = normalize_inline_text(&state.text);
                            if !text.is_empty() {
                                if in_cell && table_depth == 1 {
                                    cell_paragraphs.push(text);
                                } else if let Some(level) = state.heading_level {
                                    blocks.push(ParsedBlock::Heading { level, text });
                                } else if state.is_list {
                                    blocks.push(ParsedBlock::ListItem {
                                        level: state.list_level,
                                        text,
                                    });
                                } else {
                                    blocks.push(ParsedBlock::Paragraph(text));
                                }
                            }
                        }
                    }
                    "list-item" if in_office_text => {
                        list_item_first_para.pop();
                    }
                    "list" if in_office_text => {
                        list_depth = list_depth.saturating_sub(1);
                    }
                    "table-cell" if in_office_text && table_depth == 1 => {
                        in_cell = false;
                        current_row.push(cell_paragraphs.join(" "));
                    }
                    "covered-table-cell" if in_office_text && table_depth == 1 => {
                        current_row.push(String::new());
                    }
                    "table-row" if in_office_text && table_depth == 1 => {
                        if !current_row.is_empty() {
                            current_table.push(std::mem::take(&mut current_row));
                        }
                    }
                    "table" if in_office_text => {
                        if table_depth == 1 && !current_table.is_empty() {
                            blocks.push(ParsedBlock::Table(std::mem::take(&mut current_table)));
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Ok(blocks)
}

fn apply_odt_spaces(state: Option<&mut OdtParaState>, e: &BytesStart<'_>) {
    let Some(state) = state else {
        return;
    };
    let count = attr_value(e, "c")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .min(100);
    for _ in 0..count {
        state.text.push(' ');
    }
}

fn attr_value(e: &BytesStart<'_>, target_local: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == target_local
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn append_general_ref(out: &mut String, reference: &BytesRef<'_>) {
    match reference.as_ref() {
        "amp" => out.push('&'),
        "lt" => out.push('<'),
        "gt" => out.push('>'),
        "quot" => out.push('"'),
        "apos" => out.push('\''),
        other => match reference.resolve_char_ref() {
            Ok(Some(ch)) => out.push(ch),
            _ => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        },
    }
}

fn push_tab(out: &mut String, in_cell: bool) {
    if in_cell || out.is_empty() || out.ends_with('\n') {
        if !out.is_empty() && !out.ends_with(' ') && !out.ends_with('\n') {
            out.push(' ');
        }
    } else {
        out.push('\t');
    }
}

fn push_line_break(out: &mut String, in_cell: bool) {
    if in_cell {
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    } else {
        out.push('\n');
    }
}

fn normalize_inline_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn render_blocks(blocks: &[ParsedBlock]) -> String {
    let mut out = String::new();
    let mut prev_was_list = false;

    for block in blocks {
        let (rendered, is_list) = match block {
            ParsedBlock::Heading { level, text } => (
                format!("{} {}", "#".repeat((*level).clamp(1, 6)), text),
                false,
            ),
            ParsedBlock::Paragraph(text) => (text.clone(), false),
            ParsedBlock::ListItem { level, text } => {
                (format!("{}- {}", "  ".repeat((*level).min(4)), text), true)
            }
            ParsedBlock::Table(rows) => match render_markdown_table(rows) {
                Some(tbl) => (tbl, false),
                None => continue,
            },
        };

        if !out.is_empty() {
            if is_list && prev_was_list {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        out.push_str(&rendered);
        prev_was_list = is_list;
    }

    normalize_blank_lines(&out)
}

fn render_markdown_table(rows: &[Vec<String>]) -> Option<String> {
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
    if col_count == 0 || rows.is_empty() {
        return None;
    }

    let format_row = |row: &[String]| -> String {
        let mut cells = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            let raw = row.get(idx).map(String::as_str).unwrap_or("");
            let cleaned = raw
                .replace("\r\n", " ")
                .replace(['\r', '\n'], " ")
                .trim()
                .replace('|', "\\|");
            cells.push(cleaned);
        }
        format!("| {} |", cells.join(" | "))
    };

    let mut lines = Vec::with_capacity(rows.len() + 1);
    lines.push(format_row(&rows[0]));
    lines.push(format!("| {} |", vec!["---"; col_count].join(" | ")));
    for row in &rows[1..] {
        lines.push(format_row(row));
    }
    Some(lines.join("\n"))
}

fn normalize_blank_lines(raw: &str) -> String {
    let mut out = String::new();
    let mut blank_run = 0usize;

    for line in raw.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.is_empty() {
            if !out.is_empty() {
                blank_run += 1;
            }
        } else {
            if !out.is_empty() {
                if blank_run > 0 {
                    out.push_str("\n\n");
                } else {
                    out.push('\n');
                }
            }
            out.push_str(trimmed_end);
            blank_run = 0;
        }
    }

    out.trim().to_string()
}

fn finalize_word_output(
    format: DocFormat,
    blocks: &[ParsedBlock],
    opts: &ReadDocOptions,
) -> DocResult<DocOutput> {
    let offset = opts.offset.unwrap_or(1).max(1);
    let opts_limit = opts.limit.filter(|&n| n > 0);

    let full_text = render_blocks(blocks);
    let lines: Vec<&str> = if full_text.is_empty() {
        Vec::new()
    } else {
        full_text.lines().collect()
    };
    let total_lines = lines.len();

    if total_lines == 0 {
        return Ok(DocOutput {
            format,
            summary: format!("{}: 0 line(s) (empty document)", format.label()),
            content: String::new(),
            truncated: false,
            next_hint: None,
        });
    }

    let start_idx = offset - 1;
    if start_idx >= total_lines {
        return Ok(DocOutput {
            format,
            summary: format!(
                "{}: {total_lines} line(s) (offset {offset} exceeds document length)",
                format.label()
            ),
            content: String::new(),
            truncated: false,
            next_hint: Some("Pass offset: 1 to read from the beginning.".to_string()),
        });
    }

    let end_idx = match opts_limit {
        Some(limit) => start_idx.saturating_add(limit).min(total_lines),
        None => total_lines,
    };

    let sliced = lines[start_idx..end_idx].join("\n");
    let max_chars = opts.max_chars.unwrap_or(DEFAULT_MAX_CHARS);
    let (content, char_truncated) = truncate_chars(&sliced, max_chars);

    let lines_remaining = total_lines.saturating_sub(end_idx);
    let truncated = char_truncated || lines_remaining > 0;
    let shown_lines = if content.is_empty() {
        0
    } else {
        content.lines().count()
    };

    let next_hint = if truncated {
        let advance = if char_truncated && shown_lines > 1 {
            shown_lines - 1
        } else {
            shown_lines.max(1)
        };
        let next_offset = offset + advance;
        let mut hints = Vec::new();
        if char_truncated {
            hints.push(format!("Output truncated at {max_chars} character(s)."));
        }
        hints.push(format!(
            "Showing from line {offset} of {total_lines}. Pass offset: {next_offset} to read more."
        ));
        Some(hints.join(" "))
    } else {
        None
    };

    let summary = format!(
        "{}: {} block(s), {total_lines} line(s)",
        format.label(),
        blocks.len()
    );

    Ok(DocOutput {
        format,
        summary,
        content,
        truncated,
        next_hint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MAX_ZIP_ENTRY_BYTES;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn write_zip_entries(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn reads_docx_headings_lists_and_tables() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sample.docx");
        let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Project Overview</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t xml:space="preserve">Hello &amp; </w:t></w:r>
      <w:r><w:t>welcome.</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr>
      <w:r><w:t>First bullet</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:numPr><w:ilvl w:val="1"/></w:numPr></w:pPr>
      <w:r><w:t>Nested bullet</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Col A</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Col | B</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Val 1</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Val 2</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", document_xml.as_bytes())]);

        let out = read_docx(&path, &ReadDocOptions::default()).unwrap();
        assert_eq!(out.format, DocFormat::Docx);
        assert!(out.content.contains("# Project Overview"));
        assert!(out.content.contains("Hello & welcome."));
        assert!(out.content.contains("- First bullet\n  - Nested bullet"));
        assert!(
            out.content
                .contains("| Col A | Col \\| B |\n| --- | --- |\n| Val 1 | Val 2 |")
        );
        assert!(!out.truncated);
    }

    #[test]
    fn reads_odt_and_paginates_lines() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sample.odt");
        let content_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body>
    <office:text>
      <text:h text:outline-level="2">Section<text:s text:c="1"/>One</text:h>
      <text:p>Intro &lt;text&gt;.</text:p>
      <text:list>
        <text:list-item><text:p>Item A</text:p></text:list-item>
        <text:list-item><text:p>Item B</text:p></text:list-item>
      </text:list>
      <table:table>
        <table:table-row>
          <table:table-cell><text:p>K</text:p></table:table-cell>
          <table:table-cell><text:p>V</text:p></table:table-cell>
        </table:table-row>
        <table:table-row>
          <table:table-cell><text:p>x</text:p></table:table-cell>
          <table:table-cell><text:p>y</text:p></table:table-cell>
        </table:table-row>
      </table:table>
    </office:text>
  </office:body>
</office:document-content>"#;
        write_zip_entries(&path, &[("content.xml", content_xml.as_bytes())]);

        let full = read_odt(&path, &ReadDocOptions::default()).unwrap();
        assert_eq!(full.format, DocFormat::Odt);
        assert!(full.content.contains("## Section One"));
        assert!(full.content.contains("Intro <text>."));
        assert!(full.content.contains("- Item A\n- Item B"));
        assert!(full.content.contains("| K | V |\n| --- | --- |\n| x | y |"));

        let page = read_odt(
            &path,
            &ReadDocOptions {
                offset: Some(1),
                limit: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(page.truncated);
        assert!(page.next_hint.as_deref().unwrap().contains("offset: 4"));
    }

    #[test]
    fn errors_on_missing_xml_and_zip_bomb() {
        let dir = tempdir().unwrap();
        let missing_path = dir.path().join("missing_xml.docx");
        write_zip_entries(&missing_path, &[("[Content_Types].xml", b"<Types/>")]);
        let err = read_docx(&missing_path, &ReadDocOptions::default()).unwrap_err();
        assert!(matches!(err, DocError::Parse(_)));

        let bomb_path = dir.path().join("bomb.odt");
        let oversized = vec![b'A'; MAX_ZIP_ENTRY_BYTES + 128];
        write_zip_entries(&bomb_path, &[("content.xml", &oversized)]);
        let bomb_err = read_odt(&bomb_path, &ReadDocOptions::default()).unwrap_err();
        assert!(matches!(bomb_err, DocError::Parse(_)));
    }

    #[test]
    fn skips_field_codes_deleted_text_and_truncates_utf8() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clean.docx");
        let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:instrText>HYPERLINK "https://example.com"</w:instrText></w:r>
      <w:r><w:delText>removed</w:delText></w:r>
      <w:r><w:t>Caf&#xE9; &#x2615; r&#xE9;sum&#xE9;</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", document_xml.as_bytes())]);

        let out = read_docx(
            &path,
            &ReadDocOptions {
                max_chars: Some(6),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.content, "Café ☕");
        assert!(out.truncated);
    }
}
