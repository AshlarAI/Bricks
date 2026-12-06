//! Document format detection and safe bounded ZIP entry reading.

use crate::types::{DocError, DocFormat, DocResult, MAX_ZIP_ENTRY_BYTES};
use std::io::Read;
use std::path::Path;

/// Detects a supported document format from the file extension (case-insensitive).
pub fn detect_format_from_path(path: &Path) -> Option<DocFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some(DocFormat::Pdf),
        "docx" | "dotx" => Some(DocFormat::Docx),
        "odt" => Some(DocFormat::Odt),
        "xlsx" | "xlsm" => Some(DocFormat::Xlsx),
        "xls" => Some(DocFormat::Xls),
        "xlsb" => Some(DocFormat::Xlsb),
        "ods" => Some(DocFormat::Ods),
        "pptx" | "potx" => Some(DocFormat::Pptx),
        _ => None,
    }
}

/// Detects a supported document format using leading bytes and file name/extension.
pub fn detect_format_from_bytes(head: &[u8], path: &Path) -> Option<DocFormat> {
    if head.starts_with(b"%PDF-") {
        return Some(DocFormat::Pdf);
    }
    if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return match detect_format_from_path(path) {
            Some(DocFormat::Xls) => Some(DocFormat::Xls),
            _ => None,
        };
    }
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return match detect_format_from_path(path) {
            Some(
                fmt @ (DocFormat::Docx
                | DocFormat::Odt
                | DocFormat::Xlsx
                | DocFormat::Xlsb
                | DocFormat::Ods
                | DocFormat::Pptx),
            ) => Some(fmt),
            _ => None,
        };
    }
    None
}

/// Detects a supported document format on disk by inspecting both header bytes and extension.
pub fn detect_format(path: &Path) -> Option<DocFormat> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 16];
    let n = file.read(&mut head).ok()?;
    detect_format_from_bytes(&head[..n], path)
}

/// True when `path` appears to be a supported document format on disk.
pub fn is_document_file(path: &Path) -> bool {
    detect_format(path).is_some()
}

/// Reads a single ZIP entry into memory while enforcing `MAX_ZIP_ENTRY_BYTES` to guard against zip bombs.
pub fn read_zip_entry_limited<R: Read>(entry: &mut R, name: &str) -> DocResult<Vec<u8>> {
    let mut buf = Vec::new();
    let mut limited = entry.take((MAX_ZIP_ENTRY_BYTES as u64) + 1);
    limited.read_to_end(&mut buf)?;
    if buf.len() > MAX_ZIP_ENTRY_BYTES {
        return Err(DocError::Parse(format!(
            "archive entry `{name}` exceeds the {} MB safety limit",
            MAX_ZIP_ENTRY_BYTES / (1024 * 1024)
        )));
    }
    Ok(buf)
}

/// Parses a 1-based range specification like `"1-5"` or `"1,3,5-7"` into sorted unique 1-based indices
/// clamped to `1..=max_item`.
pub fn parse_range_spec(spec: &str, max_item: usize) -> DocResult<Vec<usize>> {
    if max_item == 0 {
        return Ok(Vec::new());
    }
    let mut selected = Vec::new();
    for part in spec.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = token.split_once('-') {
            let start: usize = start_s
                .trim()
                .parse()
                .map_err(|_| DocError::InvalidInput(format!("invalid range start in `{spec}`")))?;
            let end: usize = end_s
                .trim()
                .parse()
                .map_err(|_| DocError::InvalidInput(format!("invalid range end in `{spec}`")))?;
            if start == 0 || end == 0 || start > end {
                return Err(DocError::InvalidInput(format!(
                    "invalid 1-based range `{token}`"
                )));
            }
            for idx in start..=end.min(max_item) {
                selected.push(idx);
            }
        } else {
            let idx: usize = token
                .parse()
                .map_err(|_| DocError::InvalidInput(format!("invalid index `{token}`")))?;
            if idx == 0 {
                return Err(DocError::InvalidInput(
                    "indices are 1-based (cannot be 0)".to_string(),
                ));
            }
            if idx <= max_item {
                selected.push(idx);
            }
        }
    }
    selected.sort_unstable();
    selected.dedup();
    Ok(selected)
}

/// Truncates `text` to at most `max_chars` Unicode scalar values, trimming trailing whitespace on truncation.
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    if max_chars == 0 {
        return (String::new(), !text.is_empty());
    }
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => (text[..byte_idx].trim_end().to_string(), true),
        None => (text.to_string(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_formats_from_header_and_extension() {
        assert_eq!(
            detect_format_from_bytes(b"%PDF-1.7\n", Path::new("report.pdf")),
            Some(DocFormat::Pdf)
        );
        assert_eq!(
            detect_format_from_bytes(b"PK\x03\x04rest", Path::new("budget.xlsx")),
            Some(DocFormat::Xlsx)
        );
        assert_eq!(
            detect_format_from_bytes(b"PK\x03\x04rest", Path::new("deck.pptx")),
            Some(DocFormat::Pptx)
        );
        assert_eq!(
            detect_format_from_bytes(b"PK\x03\x04rest", Path::new("archive.zip")),
            None
        );
    }

    #[test]
    fn parses_ranges_safely() {
        assert_eq!(parse_range_spec("1-3, 5, 2", 10).unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(parse_range_spec("1-100", 4).unwrap(), vec![1, 2, 3, 4]);
        assert!(parse_range_spec("0-2", 5).is_err());
        assert!(parse_range_spec("4-2", 5).is_err());
    }
}
