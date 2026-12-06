use crate::docx_write::resolve_doc_blocks;
use crate::types::{
    DocBlock, DocBuildMode, DocBuildSpec, DocBuildSummary, DocError, DocFormat, DocResult,
};
use crate::xlsx_write::write_file_atomically;
use printpdf::path::PaintMode;
use printpdf::{
    BuiltinFont, Color, Greyscale, IndirectFontRef, Line, Mm, PdfDocument, PdfDocumentReference,
    PdfLayerIndex, PdfLayerReference, PdfPageIndex, Point, Rect, Rgb,
};
use std::io::BufWriter;
use std::path::Path;

const PAGE_WIDTH_MM: f32 = 210.0;
const PAGE_HEIGHT_MM: f32 = 297.0;
const MARGIN_X_MM: f32 = 18.0;
const MARGIN_Y_MM: f32 = 20.0;
const CONTENT_WIDTH_MM: f32 = PAGE_WIDTH_MM - 2.0 * MARGIN_X_MM;
const TOP_Y_MM: f32 = PAGE_HEIGHT_MM - MARGIN_Y_MM;
const BOTTOM_Y_MM: f32 = MARGIN_Y_MM;
const PT_TO_MM: f32 = 25.4 / 72.0;

/// Creates a `.pdf` document from `spec`. In-place editing of PDFs is unsupported.
pub fn build_pdf(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    if spec.mode == DocBuildMode::Edit {
        return Err(DocError::UnsupportedFormat(
            "in-place PDF editing is not supported; use mode=\"create\" to generate a new PDF"
                .to_string(),
        ));
    }

    let blocks = resolve_doc_blocks(spec)?;
    let block_count = blocks.len();

    let doc_title = spec
        .title
        .as_deref()
        .map(sanitize_winansi)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Document".to_string());

    let (doc, page1, layer1) =
        PdfDocument::new(doc_title, Mm(PAGE_WIDTH_MM), Mm(PAGE_HEIGHT_MM), "Layer 1");

    let font_regular = doc
        .add_builtin_font(BuiltinFont::Helvetica)
        .map_err(|e| DocError::Build(format!("failed to load Helvetica font: {e}")))?;
    let font_bold = doc
        .add_builtin_font(BuiltinFont::HelveticaBold)
        .map_err(|e| DocError::Build(format!("failed to load HelveticaBold font: {e}")))?;
    let font_mono = doc
        .add_builtin_font(BuiltinFont::Courier)
        .map_err(|e| DocError::Build(format!("failed to load Courier font: {e}")))?;

    let mut cursor = PdfCursor {
        doc,
        page_idx: page1,
        layer_idx: layer1,
        y_mm: TOP_Y_MM,
        page_count: 1,
        font_regular,
        font_bold,
        font_mono,
    };
    cursor.draw_page_footer();

    for block in &blocks {
        match block {
            DocBlock::Heading { level, text } => cursor.draw_heading(*level, text),
            DocBlock::Paragraph { text } => cursor.draw_paragraph(text),
            DocBlock::BulletList { items } => cursor.draw_list(items, false),
            DocBlock::NumberedList { items } => cursor.draw_list(items, true),
            DocBlock::Table { headers, rows } => cursor.draw_table(headers, rows),
            DocBlock::PageBreak => cursor.force_page_break(),
        }
    }

    let pages = cursor.page_count;
    let doc = cursor.doc;
    let bytes_written = write_file_atomically(path, |file| {
        let mut writer = BufWriter::new(file);
        doc.save(&mut writer)
            .map_err(|err| DocError::Build(format!("failed to save PDF: {err}")))
    })?;

    Ok(DocBuildSummary {
        format: DocFormat::Pdf,
        mode: DocBuildMode::Create,
        bytes_written,
        details: format!("Created {pages}-page A4 PDF from {block_count} content block(s)"),
    })
}

struct PdfCursor {
    doc: PdfDocumentReference,
    page_idx: PdfPageIndex,
    layer_idx: PdfLayerIndex,
    y_mm: f32,
    page_count: usize,
    font_regular: IndirectFontRef,
    font_bold: IndirectFontRef,
    font_mono: IndirectFontRef,
}

impl PdfCursor {
    fn layer(&self) -> PdfLayerReference {
        self.doc.get_page(self.page_idx).get_layer(self.layer_idx)
    }

    fn add_page(&mut self) {
        let (page, layer) = self
            .doc
            .add_page(Mm(PAGE_WIDTH_MM), Mm(PAGE_HEIGHT_MM), "Layer 1");
        self.page_idx = page;
        self.layer_idx = layer;
        self.y_mm = TOP_Y_MM;
        self.page_count += 1;
        self.draw_page_footer();
    }

    fn force_page_break(&mut self) {
        if self.y_mm < TOP_Y_MM - 0.5 {
            self.add_page();
        }
    }

    fn ensure_space(&mut self, needed_mm: f32) {
        if self.y_mm - needed_mm < BOTTOM_Y_MM {
            self.add_page();
        }
    }

    fn draw_page_footer(&self) {
        let label = format!("Page {}", self.page_count);
        let width_mm = estimate_text_width_mm(&label, 8.5, false, true);
        let x = PAGE_WIDTH_MM - MARGIN_X_MM - width_mm;
        let layer = self.layer();
        layer.save_graphics_state();
        layer.set_fill_color(Color::Greyscale(Greyscale::new(0.45, None)));
        layer.use_text(label, 8.5, Mm(x), Mm(11.0), &self.font_mono);
        layer.restore_graphics_state();
    }

    fn draw_heading(&mut self, level: u8, text: &str) {
        let lvl = level.clamp(1, 6);
        let (font_pt, line_h, before_mm, after_mm) = match lvl {
            1 => (18.0, 7.2, 4.0, 3.0),
            2 => (14.5, 6.0, 3.5, 2.2),
            3 => (12.0, 5.2, 2.8, 1.8),
            4 => (11.0, 4.8, 2.2, 1.4),
            5 => (10.5, 4.6, 1.8, 1.2),
            _ => (10.0, 4.4, 1.5, 1.0),
        };

        let lines = wrap_text(text, CONTENT_WIDTH_MM, font_pt, true, false);
        if lines.is_empty() {
            return;
        }

        if self.y_mm < TOP_Y_MM - 0.5 {
            self.ensure_space(before_mm + line_h + 6.0);
            self.y_mm -= before_mm;
        } else {
            self.ensure_space(line_h + 6.0);
        }

        for line in &lines {
            self.ensure_space(line_h);
            let baseline = self.y_mm - (font_pt * PT_TO_MM * 0.85);
            self.layer().use_text(
                line,
                font_pt,
                Mm(MARGIN_X_MM),
                Mm(baseline),
                &self.font_bold,
            );
            self.y_mm -= line_h;
        }

        if lvl == 1 {
            let rule_y = self.y_mm + 0.8;
            let layer = self.layer();
            layer.save_graphics_state();
            layer.set_outline_color(Color::Rgb(Rgb::new(0.75, 0.80, 0.86, None)));
            layer.set_outline_thickness(0.6);
            layer.add_line(Line {
                points: vec![
                    (Point::new(Mm(MARGIN_X_MM), Mm(rule_y)), false),
                    (
                        Point::new(Mm(MARGIN_X_MM + CONTENT_WIDTH_MM), Mm(rule_y)),
                        false,
                    ),
                ],
                is_closed: false,
            });
            layer.restore_graphics_state();
        }

        self.y_mm -= after_mm;
    }

    fn draw_paragraph(&mut self, text: &str) {
        let font_pt = 10.5;
        let line_h = 4.7;
        let lines = wrap_text(text, CONTENT_WIDTH_MM, font_pt, false, false);
        if lines.is_empty() {
            return;
        }

        for line in &lines {
            self.ensure_space(line_h);
            if !line.is_empty() {
                let baseline = self.y_mm - (font_pt * PT_TO_MM * 0.85);
                self.layer().use_text(
                    line,
                    font_pt,
                    Mm(MARGIN_X_MM),
                    Mm(baseline),
                    &self.font_regular,
                );
            }
            self.y_mm -= line_h;
        }
        self.y_mm -= 2.2;
    }

    fn draw_list(&mut self, items: &[String], numbered: bool) {
        if items.is_empty() {
            return;
        }
        let font_pt = 10.5;
        let line_h = 4.6;
        let marker_x = MARGIN_X_MM + 4.5;
        let text_x = MARGIN_X_MM + if numbered { 11.5 } else { 9.5 };
        let wrap_w = PAGE_WIDTH_MM - MARGIN_X_MM - text_x;

        for (idx, item) in items.iter().enumerate() {
            let marker = if numbered {
                format!("{}.", idx + 1)
            } else {
                "-".to_string()
            };
            let lines = wrap_text(item, wrap_w, font_pt, false, false);
            if lines.is_empty() {
                self.ensure_space(line_h);
                let baseline = self.y_mm - (font_pt * PT_TO_MM * 0.85);
                self.layer().use_text(
                    &marker,
                    font_pt,
                    Mm(marker_x),
                    Mm(baseline),
                    &self.font_bold,
                );
                self.y_mm -= line_h + 0.8;
                continue;
            }

            for (line_idx, line) in lines.iter().enumerate() {
                self.ensure_space(line_h);
                let baseline = self.y_mm - (font_pt * PT_TO_MM * 0.85);
                if line_idx == 0 {
                    self.layer().use_text(
                        &marker,
                        font_pt,
                        Mm(marker_x),
                        Mm(baseline),
                        &self.font_bold,
                    );
                }
                self.layer()
                    .use_text(line, font_pt, Mm(text_x), Mm(baseline), &self.font_regular);
                self.y_mm -= line_h;
            }
            self.y_mm -= 0.9;
        }
        self.y_mm -= 1.6;
    }

    fn draw_table(&mut self, headers: &[String], rows: &[Vec<String>]) {
        let num_cols = headers
            .len()
            .max(rows.iter().map(Vec::len).max().unwrap_or(0));
        if num_cols == 0 {
            return;
        }

        let col_widths = compute_table_column_widths(headers, rows, num_cols);
        let font_pt = 9.0;
        let line_h = 3.9;
        let pad_x = 1.8;
        let pad_y = 1.5;

        if !headers.is_empty() {
            let header_h =
                measure_row_height(headers, &col_widths, font_pt, line_h, pad_x, pad_y, true);
            self.ensure_space(header_h);
            self.render_table_row(
                headers,
                &col_widths,
                header_h,
                font_pt,
                line_h,
                pad_x,
                pad_y,
                true,
            );
        }

        for row in rows {
            let row_h = measure_row_height(row, &col_widths, font_pt, line_h, pad_x, pad_y, false);
            if self.y_mm - row_h < BOTTOM_Y_MM {
                self.add_page();
                if !headers.is_empty() {
                    let header_h = measure_row_height(
                        headers,
                        &col_widths,
                        font_pt,
                        line_h,
                        pad_x,
                        pad_y,
                        true,
                    );
                    self.render_table_row(
                        headers,
                        &col_widths,
                        header_h,
                        font_pt,
                        line_h,
                        pad_x,
                        pad_y,
                        true,
                    );
                }
            }
            self.render_table_row(
                row,
                &col_widths,
                row_h,
                font_pt,
                line_h,
                pad_x,
                pad_y,
                false,
            );
        }

        self.y_mm -= 3.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn render_table_row(
        &mut self,
        cells: &[String],
        col_widths: &[f32],
        row_h: f32,
        font_pt: f32,
        line_h: f32,
        pad_x: f32,
        pad_y: f32,
        is_header: bool,
    ) {
        let top_y = self.y_mm;
        let bottom_y = top_y - row_h;
        let layer = self.layer();

        layer.save_graphics_state();
        if is_header {
            layer.set_fill_color(Color::Rgb(Rgb::new(0.91, 0.93, 0.96, None)));
            layer.add_rect(
                Rect::new(
                    Mm(MARGIN_X_MM),
                    Mm(bottom_y),
                    Mm(MARGIN_X_MM + CONTENT_WIDTH_MM),
                    Mm(top_y),
                )
                .with_mode(PaintMode::Fill),
            );
        }

        layer.set_outline_color(Color::Rgb(Rgb::new(0.75, 0.80, 0.86, None)));
        layer.set_outline_thickness(0.45);
        let mut x = MARGIN_X_MM;
        for &w in col_widths {
            layer.add_rect(
                Rect::new(Mm(x), Mm(bottom_y), Mm(x + w), Mm(top_y)).with_mode(PaintMode::Stroke),
            );
            x += w;
        }
        layer.restore_graphics_state();

        let font = if is_header {
            &self.font_bold
        } else {
            &self.font_regular
        };
        let mut col_x = MARGIN_X_MM;
        for (col_idx, &w) in col_widths.iter().enumerate() {
            let text = cells.get(col_idx).map(String::as_str).unwrap_or("");
            let avail_w = (w - 2.0 * pad_x).max(4.0);
            let lines = wrap_text(text, avail_w, font_pt, is_header, false);
            let mut text_y = top_y - pad_y - (font_pt * PT_TO_MM * 0.85);
            for line in lines {
                if text_y < bottom_y + 0.5 {
                    break;
                }
                if !line.is_empty() {
                    layer.use_text(line, font_pt, Mm(col_x + pad_x), Mm(text_y), font);
                }
                text_y -= line_h;
            }
            col_x += w;
        }

        self.y_mm = bottom_y;
    }
}

fn compute_table_column_widths(
    headers: &[String],
    rows: &[Vec<String>],
    num_cols: usize,
) -> Vec<f32> {
    let mut weights = vec![4.0f32; num_cols];
    for (idx, h) in headers.iter().enumerate() {
        weights[idx] = weights[idx].max(h.chars().count().min(32) as f32);
    }
    for row in rows {
        for (idx, cell) in row.iter().enumerate().take(num_cols) {
            weights[idx] = weights[idx].max(cell.chars().count().min(32) as f32);
        }
    }

    let min_w = (CONTENT_WIDTH_MM / num_cols as f32).min(20.0);
    let total_weight: f32 = weights.iter().sum();
    let remaining = (CONTENT_WIDTH_MM - min_w * num_cols as f32).max(0.0);

    weights
        .into_iter()
        .map(|w| min_w + remaining * (w / total_weight.max(1.0)))
        .collect()
}

fn measure_row_height(
    cells: &[String],
    col_widths: &[f32],
    font_pt: f32,
    line_h: f32,
    pad_x: f32,
    pad_y: f32,
    is_bold: bool,
) -> f32 {
    let mut max_lines = 1usize;
    for (idx, &w) in col_widths.iter().enumerate() {
        let text = cells.get(idx).map(String::as_str).unwrap_or("");
        if !text.is_empty() {
            let avail_w = (w - 2.0 * pad_x).max(4.0);
            let lines = wrap_text(text, avail_w, font_pt, is_bold, false);
            max_lines = max_lines.max(lines.len());
        }
    }
    let max_allowed = ((TOP_Y_MM - BOTTOM_Y_MM) - 2.0 * pad_y) / line_h;
    let clamped_lines = (max_lines as f32).min(max_allowed.floor().max(1.0));
    2.0 * pad_y + clamped_lines * line_h
}

fn compose_nfd_pair(base: char, mark: char) -> Option<char> {
    match (base, mark) {
        ('a', '\u{0300}') => Some('à'),
        ('a', '\u{0302}') => Some('â'),
        ('a', '\u{0308}') => Some('ä'),
        ('A', '\u{0300}') => Some('À'),
        ('A', '\u{0302}') => Some('Â'),
        ('A', '\u{0308}') => Some('Ä'),
        ('e', '\u{0300}') => Some('è'),
        ('e', '\u{0301}') => Some('é'),
        ('e', '\u{0302}') => Some('ê'),
        ('e', '\u{0308}') => Some('ë'),
        ('E', '\u{0300}') => Some('È'),
        ('E', '\u{0301}') => Some('É'),
        ('E', '\u{0302}') => Some('Ê'),
        ('E', '\u{0308}') => Some('Ë'),
        ('i', '\u{0302}') => Some('î'),
        ('i', '\u{0308}') => Some('ï'),
        ('I', '\u{0302}') => Some('Î'),
        ('I', '\u{0308}') => Some('Ï'),
        ('o', '\u{0302}') => Some('ô'),
        ('o', '\u{0308}') => Some('ö'),
        ('O', '\u{0302}') => Some('Ô'),
        ('O', '\u{0308}') => Some('Ö'),
        ('u', '\u{0300}') => Some('ù'),
        ('u', '\u{0302}') => Some('û'),
        ('u', '\u{0308}') => Some('ü'),
        ('U', '\u{0300}') => Some('Ù'),
        ('U', '\u{0302}') => Some('Û'),
        ('U', '\u{0308}') => Some('Ü'),
        ('c', '\u{0327}') => Some('ç'),
        ('C', '\u{0327}') => Some('Ç'),
        ('n', '\u{0303}') => Some('ñ'),
        ('N', '\u{0303}') => Some('Ñ'),
        _ => None,
    }
}

/// Converts arbitrary UTF-8 text into a string whose characters are all representable in WinAnsi (CP1252).
pub(crate) fn sanitize_winansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(mut ch) = chars.next() {
        while let Some(&next) = chars.peek() {
            if let Some(composed) = compose_nfd_pair(ch, next) {
                ch = composed;
                chars.next();
            } else {
                break;
            }
        }
        if is_safe_winansi_char(ch) {
            out.push(ch);
            continue;
        }
        match ch {
            '\n' => out.push('\n'),
            '\r' | '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{FEFF}' => {}
            '\u{0300}'..='\u{036F}' => {}
            '\t' => out.push_str("    "),
            '\u{00A0}' => out.push(' '),
            '\u{2010}'..='\u{2012}' | '\u{2212}' => out.push('-'),
            '•' | '◦' | '▪' | '▫' | '●' | '○' => out.push('-'),
            '→' | '⇒' | '➜' => out.push_str("->"),
            '←' | '⇐' => out.push_str("<-"),
            '↔' => out.push_str("<->"),
            '≤' => out.push_str("<="),
            '≥' => out.push_str(">="),
            '≠' => out.push_str("!="),
            '≈' => out.push_str("~="),
            '✓' | '✔' => out.push_str("[x]"),
            '✗' | '✘' => out.push_str("[ ]"),
            '─' | '━' | '═' => out.push('-'),
            '│' | '┃' | '║' => out.push('|'),
            '\u{2500}'..='\u{257F}' => out.push('+'),
            _ => {
                if let Some(ascii) = transliterate_latin_extended(ch) {
                    out.push(ascii);
                } else {
                    out.push('?');
                }
            }
        }
    }
    out
}

fn is_safe_winansi_char(ch: char) -> bool {
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        return true;
    }
    // Preserve Latin-1 Supplement (excluding soft hyphen 0xAD and NBSP 0xA0 handled separately).
    if (0xA1..=0xFF).contains(&code) && code != 0xAD {
        return true;
    }
    // Note: U+2022 ('•') is excluded because lopdf-0.31 maps it to 0x7F instead of 0x95.
    matches!(
        ch,
        '€' | '‚'
            | 'ƒ'
            | '„'
            | '…'
            | '†'
            | '‡'
            | 'ˆ'
            | '‰'
            | 'Š'
            | '‹'
            | 'Œ'
            | 'Ž'
            | '‘'
            | '’'
            | '“'
            | '”'
            | '–'
            | '—'
            | '˜'
            | '™'
            | 'š'
            | '›'
            | 'œ'
            | 'ž'
            | 'Ÿ'
    )
}

fn transliterate_latin_extended(ch: char) -> Option<char> {
    match ch {
        'Ā' | 'Ă' | 'Ą' => Some('A'),
        'ā' | 'ă' | 'ą' => Some('a'),
        'Ć' | 'Ĉ' | 'Ċ' | 'Č' => Some('C'),
        'ć' | 'ĉ' | 'ċ' | 'č' => Some('c'),
        'Ď' | 'Đ' => Some('D'),
        'ď' | 'đ' => Some('d'),
        'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => Some('E'),
        'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => Some('e'),
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => Some('G'),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => Some('g'),
        'Ĥ' | 'Ħ' => Some('H'),
        'ĥ' | 'ħ' => Some('h'),
        'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => Some('I'),
        'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => Some('i'),
        'Ĵ' => Some('J'),
        'ĵ' => Some('j'),
        'Ķ' => Some('K'),
        'ķ' => Some('k'),
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => Some('L'),
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => Some('l'),
        'Ń' | 'Ņ' | 'Ň' | 'Ŋ' => Some('N'),
        'ń' | 'ņ' | 'ň' | 'ŋ' => Some('n'),
        'Ō' | 'Ŏ' | 'Ő' => Some('O'),
        'ō' | 'ŏ' | 'ő' => Some('o'),
        'Ŕ' | 'Ŗ' | 'Ř' => Some('R'),
        'ŕ' | 'ŗ' | 'ř' => Some('r'),
        'Ś' | 'Ŝ' | 'Ş' => Some('S'),
        'ś' | 'ŝ' | 'ş' => Some('s'),
        'Ţ' | 'Ť' | 'Ŧ' => Some('T'),
        'ţ' | 'ť' | 'ŧ' => Some('t'),
        'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => Some('U'),
        'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => Some('u'),
        'Ŵ' => Some('W'),
        'ŵ' => Some('w'),
        'Ŷ' => Some('Y'),
        'ŷ' => Some('y'),
        'Ź' | 'Ż' => Some('Z'),
        'ź' | 'ż' => Some('z'),
        _ => None,
    }
}

fn estimate_text_width_mm(text: &str, font_size_pt: f32, is_bold: bool, is_mono: bool) -> f32 {
    let scale = font_size_pt * PT_TO_MM * 1.04;
    if is_mono {
        return text.chars().count() as f32 * 0.60 * scale;
    }

    let mut units = 0.0f32;
    for ch in text.chars() {
        let w = match ch {
            'i' | 'l' | 'I' | 'j' | 'f' | 't' | 'r' | '!' | '.' | ',' | ':' | ';' | '\'' | '|'
            | '(' | ')' | '[' | ']' | '/' | '-' | ' ' => {
                if is_bold {
                    0.33
                } else {
                    0.30
                }
            }
            'W' | 'M' | 'm' | 'w' | '@' | '%' | '&' | 'O' | 'Q' | 'G' | 'D' | 'H' | 'N' | 'U'
            | 'Æ' | 'Œ' | '€' | '—' => {
                if is_bold {
                    0.84
                } else {
                    0.78
                }
            }
            c if c.is_ascii_uppercase() || c.is_ascii_digit() => {
                if is_bold {
                    0.67
                } else {
                    0.62
                }
            }
            _ => {
                if is_bold {
                    0.55
                } else {
                    0.50
                }
            }
        };
        units += w;
    }
    units * scale
}

fn wrap_text(
    text: &str,
    max_width_mm: f32,
    font_size_pt: f32,
    is_bold: bool,
    is_mono: bool,
) -> Vec<String> {
    let clean = sanitize_winansi(text);
    if clean.trim().is_empty() {
        return Vec::new();
    }

    let mut result = Vec::new();
    for raw_line in clean.split('\n') {
        let trimmed = raw_line.trim_end();
        if trimmed.is_empty() {
            result.push(String::new());
            continue;
        }

        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };

            if estimate_text_width_mm(&candidate, font_size_pt, is_bold, is_mono) <= max_width_mm {
                current = candidate;
                continue;
            }

            if !current.is_empty() {
                result.push(std::mem::take(&mut current));
            }

            if estimate_text_width_mm(word, font_size_pt, is_bold, is_mono) <= max_width_mm {
                current = word.to_string();
            } else {
                // Hard-break oversized single tokens (e.g. long URLs) at character boundaries.
                let mut chunk = String::new();
                for ch in word.chars() {
                    chunk.push(ch);
                    if estimate_text_width_mm(&chunk, font_size_pt, is_bold, is_mono) > max_width_mm
                        && chunk.chars().count() > 1
                    {
                        chunk.pop();
                        result.push(std::mem::take(&mut chunk));
                        chunk.push(ch);
                    }
                }
                current = chunk;
            }
        }
        if !current.is_empty() {
            result.push(current);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use tempfile::tempdir;

    #[test]
    fn rejects_pdf_edit_mode() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("readonly.pdf");
        let spec = DocBuildSpec {
            mode: DocBuildMode::Edit,
            ..Default::default()
        };
        assert!(matches!(
            build_pdf(&path, &spec),
            Err(DocError::UnsupportedFormat(_))
        ));
    }

    #[test]
    fn sanitizes_winansi_preserves_french_and_maps_unsupported_symbols() {
        let input = "Résumé € ’ «oui» – — œ æ ✓ → 🚀 │";
        let sanitized = sanitize_winansi(input);
        assert!(sanitized.contains("Résumé € ’ «oui» – — œ æ"));
        assert!(sanitized.contains("[x] -> ? |"));
    }

    #[test]
    fn creates_multi_page_pdf_with_french_accents_lists_table_and_page_break() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("report.pdf");

        let long_para = "Ceci est un rapport détaillé en français avec des accents (éèêëàâçùûüîïôöœæ), des guillemets « propres », des tirets – —, des apostrophes courbes l’été et un montant de 1 250 € afin de vérifier l’encodage WinAnsi et le retour à la ligne automatique. ".repeat(14);

        let mut many_rows = Vec::new();
        for idx in 1..=35 {
            many_rows.push(vec![
                format!("Ligne {idx}"),
                format!("Vérification de l’élément numéro {idx} avec texte suffisamment long pour tester le passage multi-pages"),
                format!("{} €", idx * 10),
            ]);
        }

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Rapport Financier — Édition 2026".to_string()),
            blocks: vec![
                DocBlock::Heading {
                    level: 2,
                    text: "Synthèse générale".to_string(),
                },
                DocBlock::Paragraph { text: long_para },
                DocBlock::BulletList {
                    items: vec![
                        "Premier point clé : croissance maîtrisée".to_string(),
                        "Deuxième point clé : trésorerie à 450 000 €".to_string(),
                    ],
                },
                DocBlock::NumberedList {
                    items: vec![
                        "Valider les comptes".to_string(),
                        "Publier le bilan".to_string(),
                    ],
                },
                DocBlock::PageBreak,
                DocBlock::Heading {
                    level: 2,
                    text: "Annexe chiffrée".to_string(),
                },
                DocBlock::Table {
                    headers: vec![
                        "ID".to_string(),
                        "Description".to_string(),
                        "Montant".to_string(),
                    ],
                    rows: many_rows,
                },
            ],
            ..Default::default()
        };

        let summary = build_pdf(&path, &spec).unwrap();
        assert_eq!(summary.format, DocFormat::Pdf);
        assert_eq!(summary.mode, DocBuildMode::Create);
        assert!(summary.bytes_written > 0);

        let mut head = [0u8; 5];
        let mut f = std::fs::File::open(&path).unwrap();
        f.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"%PDF-");

        let loaded = lopdf::Document::load(&path).unwrap();
        assert!(loaded.get_pages().len() >= 3);

        let extracted = pdf_extract::extract_text(&path).unwrap();
        assert!(extracted.contains("Rapport Financier"));
        assert!(extracted.contains("Synthèse générale"));
        assert!(extracted.contains("Annexe chiffrée"));
    }

    #[test]
    fn creates_pdf_from_markdown_and_wraps_long_tokens() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("markdown.pdf");

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("API Spec".to_string()),
            markdown: Some(
                "### Endpoint\n\nhttps://example.com/very/long/segment/without/spaces/abcdefghijklmnopqrstuvwxyz0123456789/abcdefghijklmnopqrstuvwxyz0123456789\n\n| Col | Note |\n| --- | --- |\n| A | OK |\n".to_string(),
            ),
            ..Default::default()
        };

        let summary = build_pdf(&path, &spec).unwrap();
        assert!(summary.bytes_written > 0);
        let loaded = lopdf::Document::load(&path).unwrap();
        assert_eq!(loaded.get_pages().len(), 1);
    }

    #[test]
    fn sanitizes_nfd_french_diacritics_to_precomposed_winansi() {
        assert_eq!(
            sanitize_winansi("e\u{0301}te\u{0301} c\u{0327}a va a\u{0300} Paris"),
            "été ça va à Paris"
        );
    }
}
