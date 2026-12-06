use crate::detect::{parse_range_spec, read_zip_entry_limited, truncate_chars};
use crate::types::{DEFAULT_MAX_CHARS, DocError, DocFormat, DocOutput, DocResult, ReadDocOptions};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::reader::Reader;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use zip::ZipArchive;
use zip::result::ZipError;

/// Reads a PowerPoint OpenXML presentation (`.pptx`) into slide-grouped Markdown.
pub fn read_pptx(path: &Path, opts: &ReadDocOptions) -> DocResult<DocOutput> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file).map_err(map_zip_error)?;

    let mut slide_entries: Vec<(usize, String)> = archive
        .file_names()
        .filter_map(|name| parse_slide_number(name).map(|num| (num, name.to_string())))
        .collect();
    slide_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let total_slides = slide_entries.len();
    if total_slides == 0 {
        return Ok(DocOutput {
            format: DocFormat::Pptx,
            summary: "PowerPoint (PPTX): 0 slide(s)".to_string(),
            content: "Presentation contains no slides.".to_string(),
            truncated: false,
            next_hint: None,
        });
    }

    let selected = match opts.slides.as_deref() {
        Some(spec) => {
            let indices = parse_range_spec(spec, total_slides)?;
            if indices.is_empty() {
                return Err(DocError::InvalidInput(format!(
                    "slide range `{spec}` matched no slides (presentation has {total_slides} slide(s))"
                )));
            }
            indices
        }
        None => (1..=total_slides.min(15)).collect(),
    };

    let mut slide_sections = Vec::with_capacity(selected.len());
    for &slide_idx in &selected {
        let (file_num, ref slide_path) = slide_entries[slide_idx - 1];
        let slide_xml = read_zip_utf8(&mut archive, slide_path)?;
        let slide_content = parse_slide_xml(&slide_xml, false)?;

        let notes_path = resolve_notes_path(&mut archive, slide_path, file_num)?;
        let notes_text = match notes_path {
            Some(ref path_in_zip) => {
                if let Some(notes_xml) = try_read_zip_utf8(&mut archive, path_in_zip)? {
                    let parsed_notes = parse_slide_xml(&notes_xml, true)?;
                    format_notes_blocks(&parsed_notes)
                } else {
                    String::new()
                }
            }
            None => String::new(),
        };

        slide_sections.push(format_slide_section(slide_idx, &slide_content, &notes_text));
    }

    let full_text = slide_sections.join("\n\n");
    let max_chars = opts.max_chars.unwrap_or(DEFAULT_MAX_CHARS);
    let (content, char_truncated) = truncate_chars(&full_text, max_chars);

    let last_selected = *selected.last().unwrap_or(&0);
    let slides_remaining = last_selected < total_slides;
    let truncated = char_truncated || slides_remaining;
    let next_hint = build_next_hint(
        char_truncated,
        slides_remaining,
        last_selected,
        total_slides,
        max_chars,
    );

    let summary = format!(
        "PowerPoint (PPTX): {total_slides} slide(s), showing {} slide(s)",
        selected.len()
    );

    Ok(DocOutput {
        format: DocFormat::Pptx,
        summary,
        content,
        truncated,
        next_hint,
    })
}

fn map_zip_error(err: ZipError) -> DocError {
    match err {
        ZipError::Io(io_err) => DocError::Io(io_err),
        other => DocError::Parse(format!("invalid ZIP presentation container: {other}")),
    }
}

fn parse_slide_number(name: &str) -> Option<usize> {
    let rest = name
        .strip_prefix("ppt/slides/slide")?
        .strip_suffix(".xml")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<usize>().ok()
}

fn read_zip_utf8<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> DocResult<String> {
    let mut entry = archive.by_name(name).map_err(|err| match err {
        ZipError::FileNotFound => DocError::Parse(format!("missing `{name}` in PPTX archive")),
        other => map_zip_error(other),
    })?;
    let bytes = read_zip_entry_limited(&mut entry, name)?;
    String::from_utf8(bytes).map_err(|e| DocError::Parse(format!("invalid UTF-8 in `{name}`: {e}")))
}

fn try_read_zip_utf8<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
) -> DocResult<Option<String>> {
    match archive.by_name(name) {
        Ok(mut entry) => {
            let bytes = read_zip_entry_limited(&mut entry, name)?;
            let text = String::from_utf8(bytes)
                .map_err(|e| DocError::Parse(format!("invalid UTF-8 in `{name}`: {e}")))?;
            Ok(Some(text))
        }
        Err(ZipError::FileNotFound) => Ok(None),
        Err(other) => Err(map_zip_error(other)),
    }
}

fn resolve_notes_path<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    slide_path: &str,
    file_num: usize,
) -> DocResult<Option<String>> {
    let file_name = slide_path.rsplit('/').next().unwrap_or(slide_path);
    let rels_path = format!("ppt/slides/_rels/{file_name}.rels");

    if let Some(rels_xml) = try_read_zip_utf8(archive, &rels_path)?
        && let Some(target) = parse_notes_rel_target(&rels_xml)?
    {
        return Ok(Some(resolve_zip_target("ppt/slides", &target)));
    }

    let fallback = format!("ppt/notesSlides/notesSlide{file_num}.xml");
    Ok(Some(fallback))
}

fn parse_notes_rel_target(xml: &str) -> DocResult<Option<String>> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader
            .read_event()
            .map_err(|e| DocError::Parse(format!("failed to parse slide rels XML: {e}")))?
        {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e)
                if e.local_name().as_ref() == "Relationship" =>
            {
                let rel_type = attr_value(e, "Type").unwrap_or_default();
                if rel_type.ends_with("/notesSlide")
                    && let Some(target) = attr_value(e, "Target")
                {
                    return Ok(Some(target));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

fn resolve_zip_target(base_dir: &str, target: &str) -> String {
    if let Some(rooted) = target.strip_prefix('/') {
        return normalize_zip_segments(rooted);
    }
    normalize_zip_segments(&format!("{base_dir}/{target}"))
}

fn normalize_zip_segments(raw: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            part => stack.push(part),
        }
    }
    stack.join("/")
}

#[derive(Debug, Default)]
struct ParsedSlide {
    title: Option<String>,
    blocks: Vec<SlideBlock>,
}

#[derive(Debug, Clone)]
enum SlideBlock {
    Paragraph(String),
    ListItem { level: usize, text: String },
    Table(Vec<Vec<String>>),
}

#[derive(Debug, Default)]
struct ShapePara {
    is_list: bool,
    list_level: usize,
    text: String,
}

#[derive(Debug, Default)]
struct ShapeState {
    ph_type: Option<String>,
    paragraphs: Vec<ShapePara>,
}

fn parse_slide_xml(xml: &str, is_notes: bool) -> DocResult<ParsedSlide> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut slide = ParsedSlide::default();
    let mut fallback_depth = 0usize;
    let mut shape_stack: Vec<ShapeState> = Vec::new();
    let mut current_para: Option<ShapePara> = None;
    let mut in_a_t = false;

    let mut table_depth = 0usize;
    let mut in_cell = false;
    let mut cell_paragraphs: Vec<String> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_table: Vec<Vec<String>> = Vec::new();

    loop {
        match reader
            .read_event()
            .map_err(|e| DocError::Parse(format!("failed to parse slide XML: {e}")))?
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
                    "sp" => shape_stack.push(ShapeState::default()),
                    "ph" => {
                        if let Some(shape) = shape_stack.last_mut()
                            && let Some(ty) = attr_value(e, "type")
                        {
                            shape.ph_type = Some(ty);
                        }
                    }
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
                    "p" if table_depth > 0 || !shape_stack.is_empty() => {
                        current_para = Some(ShapePara::default());
                    }
                    "pPr" => apply_para_props(current_para.as_mut(), e),
                    "buChar" | "buAutoNum" => {
                        if let Some(para) = current_para.as_mut() {
                            para.is_list = true;
                        }
                    }
                    "buNone" => {
                        if let Some(para) = current_para.as_mut() {
                            para.is_list = false;
                        }
                    }
                    "t" if current_para.is_some() => in_a_t = true,
                    "tab" => {
                        if let Some(para) = current_para.as_mut()
                            && !para.text.is_empty()
                            && !para.text.ends_with(' ')
                        {
                            para.text.push(' ');
                        }
                    }
                    "br" => {
                        if let Some(para) = current_para.as_mut() {
                            if in_cell && table_depth == 1 {
                                if !para.text.is_empty() && !para.text.ends_with(' ') {
                                    para.text.push(' ');
                                }
                            } else {
                                para.text.push('\n');
                            }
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
                    "ph" => {
                        if let Some(shape) = shape_stack.last_mut()
                            && let Some(ty) = attr_value(e, "type")
                        {
                            shape.ph_type = Some(ty);
                        }
                    }
                    "pPr" => apply_para_props(current_para.as_mut(), e),
                    "buChar" | "buAutoNum" => {
                        if let Some(para) = current_para.as_mut() {
                            para.is_list = true;
                        }
                    }
                    "buNone" => {
                        if let Some(para) = current_para.as_mut() {
                            para.is_list = false;
                        }
                    }
                    "tab" => {
                        if let Some(para) = current_para.as_mut()
                            && !para.text.is_empty()
                            && !para.text.ends_with(' ')
                        {
                            para.text.push(' ');
                        }
                    }
                    "br" => {
                        if let Some(para) = current_para.as_mut() {
                            if in_cell && table_depth == 1 {
                                if !para.text.is_empty() && !para.text.ends_with(' ') {
                                    para.text.push(' ');
                                }
                            } else {
                                para.text.push('\n');
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref e) => {
                if fallback_depth == 0
                    && in_a_t
                    && let Some(para) = current_para.as_mut()
                {
                    para.text.push_str(&e.xml10_content());
                }
            }
            Event::CData(ref e) => {
                if fallback_depth == 0
                    && in_a_t
                    && let Some(para) = current_para.as_mut()
                {
                    para.text.push_str(&e.xml10_content());
                }
            }
            Event::GeneralRef(ref e) => {
                if fallback_depth == 0
                    && in_a_t
                    && let Some(para) = current_para.as_mut()
                {
                    append_general_ref(&mut para.text, e);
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
                    "t" => in_a_t = false,
                    "p" => {
                        if let Some(mut para) = current_para.take() {
                            para.text = normalize_inline_text(&para.text);
                            if !para.text.is_empty() {
                                if in_cell && table_depth == 1 {
                                    cell_paragraphs.push(para.text);
                                } else if let Some(shape) = shape_stack.last_mut() {
                                    shape.paragraphs.push(para);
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
                            slide
                                .blocks
                                .push(SlideBlock::Table(std::mem::take(&mut current_table)));
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    "sp" => {
                        if let Some(shape) = shape_stack.pop() {
                            commit_shape(&mut slide, shape, is_notes);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Ok(slide)
}

fn apply_para_props(para: Option<&mut ShapePara>, e: &BytesStart<'_>) {
    let Some(para) = para else {
        return;
    };
    if let Some(lvl) = attr_value(e, "lvl")
        && let Ok(parsed) = lvl.trim().parse::<usize>()
    {
        para.list_level = parsed;
    }
}

fn commit_shape(slide: &mut ParsedSlide, shape: ShapeState, is_notes: bool) {
    if shape.paragraphs.is_empty() {
        return;
    }
    let ph = shape.ph_type.as_deref();
    if ph == Some("sldNum") || (is_notes && ph == Some("sldImg")) {
        return;
    }

    if !is_notes && slide.title.is_none() && matches!(ph, Some("title") | Some("ctrTitle")) {
        let title_text = shape
            .paragraphs
            .into_iter()
            .map(|p| p.text)
            .collect::<Vec<_>>()
            .join(" ");
        let trimmed = title_text.trim();
        if !trimmed.is_empty() {
            slide.title = Some(trimmed.to_string());
        }
        return;
    }

    for para in shape.paragraphs {
        if para.is_list {
            slide.blocks.push(SlideBlock::ListItem {
                level: para.list_level,
                text: para.text,
            });
        } else {
            slide.blocks.push(SlideBlock::Paragraph(para.text));
        }
    }
}

fn format_slide_section(slide_idx: usize, slide: &ParsedSlide, notes_text: &str) -> String {
    let mut out = match &slide.title {
        Some(title) => format!("## Slide {slide_idx}: {title}"),
        None => format!("## Slide {slide_idx}"),
    };

    let body = render_slide_blocks(&slide.blocks);
    if !body.is_empty() {
        out.push_str("\n\n");
        out.push_str(&body);
    }
    if !notes_text.is_empty() {
        out.push_str("\n\n### Notes\n");
        out.push_str(notes_text);
    }
    if body.is_empty() && notes_text.is_empty() && slide.title.is_none() {
        out.push_str("\n\n(empty slide)");
    }
    out
}

fn format_notes_blocks(notes: &ParsedSlide) -> String {
    render_slide_blocks(&notes.blocks)
}

fn render_slide_blocks(blocks: &[SlideBlock]) -> String {
    let mut out = String::new();
    let mut prev_was_list = false;

    for block in blocks {
        let (rendered, is_list) = match block {
            SlideBlock::Paragraph(text) => (text.clone(), false),
            SlideBlock::ListItem { level, text } => {
                (format!("{}- {}", "  ".repeat((*level).min(4)), text), true)
            }
            SlideBlock::Table(rows) => match render_markdown_table(rows) {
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

    out.trim().to_string()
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

fn build_next_hint(
    char_truncated: bool,
    slides_remaining: bool,
    last_selected: usize,
    total_slides: usize,
    max_chars: usize,
) -> Option<String> {
    if !char_truncated && !slides_remaining {
        return None;
    }

    let mut hints = Vec::new();
    if char_truncated {
        hints.push(format!(
            "Output truncated at {max_chars} character(s). Request fewer slides or raise `max_chars`."
        ));
    }
    if slides_remaining {
        let next_start = last_selected + 1;
        let next_end = total_slides.min(next_start + 14);
        let range_spec = if next_start == next_end {
            next_start.to_string()
        } else {
            format!("{next_start}-{next_end}")
        };
        hints.push(format!(
            "Pass slides: \"{range_spec}\" to read more slides."
        ));
    }
    Some(hints.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn write_pptx_entries(path: &Path, entries: &[(&str, &[u8])]) {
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
    fn reads_slides_tables_and_speaker_notes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("deck.pptx");

        let slide1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:nvPr><p:ph type="ctrTitle"/></p:nvPr></p:nvSpPr>
        <p:txBody><a:p><a:r><a:t>Welcome Deck</a:t></a:r></a:p></p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Body"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
        <p:txBody>
          <a:p><a:pPr lvl="0"><a:buChar char="-"/></a:pPr><a:r><a:t>Key point A</a:t></a:r></a:p>
          <a:p><a:pPr lvl="1"><a:buChar char="-"/></a:pPr><a:r><a:t>Subpoint B</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="4" name="SlideNum"/><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr>
        <p:txBody><a:p><a:r><a:t>1</a:t></a:r></a:p></p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        let slide1_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
</Relationships>"#;

        let notes1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
         xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="SlideImg"/><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Notes"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
        <p:txBody><a:p><a:r><a:t>Remember to mention Q4 &amp; roadmap.</a:t></a:r></a:p></p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:notes>"#;

        let slide2 = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
        <p:txBody><a:p><a:r><a:t>Metrics</a:t></a:r></a:p></p:txBody>
      </p:sp>
      <p:graphicFrame>
        <a:graphic><a:graphicData><a:tbl>
          <a:tr>
            <a:tc><a:txBody><a:p><a:r><a:t>Metric</a:t></a:r></a:p></a:txBody></a:tc>
            <a:tc><a:txBody><a:p><a:r><a:t>Value</a:t></a:r></a:p></a:txBody></a:tc>
          </a:tr>
          <a:tr>
            <a:tc><a:txBody><a:p><a:r><a:t>ARR</a:t></a:r></a:p></a:txBody></a:tc>
            <a:tc><a:txBody><a:p><a:r><a:t>$2M</a:t></a:r></a:p></a:txBody></a:tc>
          </a:tr>
        </a:tbl></a:graphicData></a:graphic>
      </p:graphicFrame>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        write_pptx_entries(
            &path,
            &[
                ("ppt/slides/slide2.xml", slide2.as_bytes()),
                ("ppt/slides/slide1.xml", slide1.as_bytes()),
                ("ppt/slides/_rels/slide1.xml.rels", slide1_rels.as_bytes()),
                ("ppt/notesSlides/notesSlide1.xml", notes1.as_bytes()),
            ],
        );

        let out = read_pptx(&path, &ReadDocOptions::default()).unwrap();
        assert_eq!(out.format, DocFormat::Pptx);
        assert!(out.summary.contains("2 slide(s)"));
        assert!(out.content.contains("## Slide 1: Welcome Deck"));
        assert!(out.content.contains("- Key point A\n  - Subpoint B"));
        assert!(
            out.content
                .contains("### Notes\nRemember to mention Q4 & roadmap.")
        );
        assert!(out.content.contains("## Slide 2: Metrics"));
        assert!(
            out.content
                .contains("| Metric | Value |\n| --- | --- |\n| ARR | $2M |")
        );
        assert!(!out.truncated);

        let only_two = read_pptx(
            &path,
            &ReadDocOptions {
                slides: Some("2".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!only_two.content.contains("Welcome Deck"));
        assert!(only_two.content.contains("## Slide 2: Metrics"));
    }

    #[test]
    fn enforces_default_15_slide_limit_and_numeric_sort() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("many.pptx");

        let mut owned_entries: Vec<(String, Vec<u8>)> = Vec::new();
        for n in 1..=17 {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp>
    <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
    <p:txBody><a:p><a:r><a:t>Topic {n}</a:t></a:r></a:p></p:txBody>
  </p:sp></p:spTree></p:cSld>
</p:sld>"#
            );
            owned_entries.push((format!("ppt/slides/slide{n}.xml"), xml.into_bytes()));
        }
        let borrowed: Vec<(&str, &[u8])> = owned_entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        write_pptx_entries(&path, &borrowed);

        let out = read_pptx(&path, &ReadDocOptions::default()).unwrap();
        assert!(out.content.contains("## Slide 2: Topic 2"));
        assert!(out.content.contains("## Slide 10: Topic 10"));
        let pos2 = out.content.find("## Slide 2:").unwrap();
        let pos10 = out.content.find("## Slide 10:").unwrap();
        assert!(pos2 < pos10);
        assert!(out.content.contains("## Slide 15: Topic 15"));
        assert!(!out.content.contains("## Slide 16"));
        assert!(out.truncated);
        assert_eq!(
            out.next_hint.as_deref(),
            Some("Pass slides: \"16-17\" to read more slides.")
        );

        let capped = read_pptx(
            &path,
            &ReadDocOptions {
                slides: Some("1-3".to_string()),
                max_chars: Some(25),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(capped.truncated);
        assert!(capped.content.chars().count() <= 25);
    }
}
