use crate::docx_write::edit_zip_xml_entries;
use crate::types::{
    DocBuildMode, DocBuildSpec, DocBuildSummary, DocError, DocFormat, DocResult, SlideSpec,
};
use crate::xlsx_write::write_file_atomically;
use quick_xml::escape::escape;
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Creates or edits a `.pptx` PowerPoint presentation according to `spec`.
pub fn build_pptx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    match spec.mode {
        DocBuildMode::Create => create_pptx(path, spec),
        DocBuildMode::Edit => edit_pptx(path, spec),
    }
}

fn create_pptx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    if spec.slides.is_empty() {
        return Err(DocError::InvalidInput(
            "PPTX create mode requires at least one slide in `slides`".to_string(),
        ));
    }

    let slide_count = spec.slides.len();
    let has_any_notes = spec.slides.iter().any(|s| s.notes.is_some());
    let bytes_written = write_file_atomically(path, |file| {
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        write_zip_entry(
            &mut zip,
            "[Content_Types].xml",
            &build_content_types_xml(&spec.slides),
            opts,
        )?;
        write_zip_entry(&mut zip, "_rels/.rels", ROOT_RELS_XML, opts)?;
        write_zip_entry(
            &mut zip,
            "docProps/core.xml",
            &build_core_props_xml(spec.title.as_deref()),
            opts,
        )?;
        write_zip_entry(
            &mut zip,
            "ppt/presentation.xml",
            &build_presentation_xml(slide_count, has_any_notes),
            opts,
        )?;
        write_zip_entry(
            &mut zip,
            "ppt/_rels/presentation.xml.rels",
            &build_presentation_rels_xml(slide_count, has_any_notes),
            opts,
        )?;
        write_zip_entry(&mut zip, "ppt/theme/theme1.xml", THEME_XML, opts)?;
        write_zip_entry(
            &mut zip,
            "ppt/slideMasters/slideMaster1.xml",
            SLIDE_MASTER_XML,
            opts,
        )?;
        write_zip_entry(
            &mut zip,
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            SLIDE_MASTER_RELS_XML,
            opts,
        )?;
        write_zip_entry(
            &mut zip,
            "ppt/slideLayouts/slideLayout1.xml",
            SLIDE_LAYOUT_XML,
            opts,
        )?;
        write_zip_entry(
            &mut zip,
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            SLIDE_LAYOUT_RELS_XML,
            opts,
        )?;
        if has_any_notes {
            write_zip_entry(
                &mut zip,
                "ppt/notesMasters/notesMaster1.xml",
                NOTES_MASTER_XML,
                opts,
            )?;
            write_zip_entry(
                &mut zip,
                "ppt/notesMasters/_rels/notesMaster1.xml.rels",
                NOTES_MASTER_RELS_XML,
                opts,
            )?;
        }

        for (idx, slide) in spec.slides.iter().enumerate() {
            let n = idx + 1;
            let has_notes = slide.notes.is_some();
            write_zip_entry(
                &mut zip,
                &format!("ppt/slides/slide{n}.xml"),
                &build_slide_xml(slide),
                opts,
            )?;
            write_zip_entry(
                &mut zip,
                &format!("ppt/slides/_rels/slide{n}.xml.rels"),
                &build_slide_rels_xml(n, has_notes),
                opts,
            )?;

            if let Some(notes) = &slide.notes {
                write_zip_entry(
                    &mut zip,
                    &format!("ppt/notesSlides/notesSlide{n}.xml"),
                    &build_notes_slide_xml(notes),
                    opts,
                )?;
                write_zip_entry(
                    &mut zip,
                    &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
                    &build_notes_slide_rels_xml(n),
                    opts,
                )?;
            }
        }

        zip.finish()
            .map_err(|err| DocError::Build(format!("failed to finalize pptx archive: {err}")))?;
        Ok(())
    })?;

    Ok(DocBuildSummary {
        format: DocFormat::Pptx,
        mode: DocBuildMode::Create,
        bytes_written,
        details: format!("Created PPTX presentation with {slide_count} slide(s)"),
    })
}

fn edit_pptx(path: &Path, spec: &DocBuildSpec) -> DocResult<DocBuildSummary> {
    if !spec.slides.is_empty()
        || !spec.blocks.is_empty()
        || spec.markdown.is_some()
        || !spec.sheets.is_empty()
        || !spec.cell_edits.is_empty()
    {
        return Err(DocError::InvalidInput(
            "PPTX edit mode only supports `replacements`; `slides`, `blocks`, `markdown`, `sheets`, and `cell_edits` are not allowed in edit mode".to_string(),
        ));
    }

    let (bytes_written, modified_parts, total_replacements) =
        edit_zip_xml_entries(path, is_pptx_editable_xml, &spec.replacements)?;

    Ok(DocBuildSummary {
        format: DocFormat::Pptx,
        mode: DocBuildMode::Edit,
        bytes_written,
        details: format!(
            "Edited PPTX ({total_replacements} replacement(s) applied across {modified_parts} XML part(s))"
        ),
    })
}

fn is_pptx_editable_xml(name: &str) -> bool {
    (name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
        || (name.starts_with("ppt/notesSlides/notesSlide") && name.ends_with(".xml"))
}

fn write_zip_entry<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    content: &str,
    opts: SimpleFileOptions,
) -> DocResult<()> {
    zip.start_file(name, opts)
        .map_err(|err| DocError::Build(format!("failed to create pptx entry `{name}`: {err}")))?;
    zip.write_all(content.as_bytes())?;
    Ok(())
}

fn build_content_types_xml(slides: &[SlideSpec]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
"#,
    );

    for (idx, slide) in slides.iter().enumerate() {
        let n = idx + 1;
        let _ = writeln!(
            xml,
            r#"  <Override PartName="/ppt/slides/slide{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
        );
        if slide.notes.is_some() {
            let _ = writeln!(
                xml,
                r#"  <Override PartName="/ppt/notesSlides/notesSlide{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/>"#
            );
        }
    }
    if slides.iter().any(|s| s.notes.is_some()) {
        xml.push_str(
            "  <Override PartName=\"/ppt/notesMasters/notesMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml\"/>\n",
        );
    }

    xml.push_str("</Types>\n");
    xml
}

fn build_core_props_xml(title: Option<&str>) -> String {
    let title_elem = match title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => format!("  <dc:title>{}</dc:title>\n", escape(t)),
        None => String::new(),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
{title_elem}  <dc:creator>Bricks</dc:creator>
  <cp:lastModifiedBy>Bricks</cp:lastModifiedBy>
  <cp:revision>1</cp:revision>
</cp:coreProperties>
"#
    )
}

fn build_presentation_xml(slide_count: usize, has_any_notes: bool) -> String {
    let mut sld_ids = String::new();
    for i in 1..=slide_count {
        let id = 255 + i;
        let rel_id = i + 1;
        let _ = writeln!(sld_ids, r#"    <p:sldId id="{id}" r:id="rId{rel_id}"/>"#);
    }

    let notes_master_lst = if has_any_notes {
        let notes_master_rel_id = slide_count + 3;
        format!(
            "  <p:notesMasterIdLst>\n    <p:notesMasterId r:id=\"rId{notes_master_rel_id}\"/>\n  </p:notesMasterIdLst>\n"
        )
    } else {
        String::new()
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" saveSubsetFonts="1">
  <p:sldMasterIdLst>
    <p:sldMasterId id="2147483648" r:id="rId1"/>
  </p:sldMasterIdLst>
{notes_master_lst}  <p:sldIdLst>
{sld_ids}  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
  <p:notesSz cx="6858000" cy="9144000"/>
  <p:defaultTextStyle/>
</p:presentation>
"#
    )
}

fn build_presentation_rels_xml(slide_count: usize, has_any_notes: bool) -> String {
    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
"#,
    );

    for i in 1..=slide_count {
        let rel_id = i + 1;
        let _ = writeln!(
            rels,
            r#"  <Relationship Id="rId{rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#
        );
    }
    let theme_rel_id = slide_count + 2;
    let _ = writeln!(
        rels,
        r#"  <Relationship Id="rId{theme_rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#
    );
    if has_any_notes {
        let notes_master_rel_id = slide_count + 3;
        let _ = writeln!(
            rels,
            r#"  <Relationship Id="rId{notes_master_rel_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="notesMasters/notesMaster1.xml"/>"#
        );
    }
    rels.push_str("</Relationships>\n");
    rels
}

fn build_slide_rels_xml(slide_num: usize, has_notes: bool) -> String {
    let notes_rel = if has_notes {
        format!(
            "  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide\" Target=\"../notesSlides/notesSlide{slide_num}.xml\"/>\n"
        )
    } else {
        String::new()
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
{notes_rel}</Relationships>
"#
    )
}

fn build_notes_slide_rels_xml(slide_num: usize) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="../notesMasters/notesMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide{slide_num}.xml"/>
</Relationships>
"#
    )
}

fn build_slide_xml(slide: &SlideSpec) -> String {
    let mut shapes = String::new();
    let mut next_shape_id = 2u32;

    // Title placeholder shape.
    let title_paras = format_plain_paragraphs(&slide.title, 3200, true, None);
    let _ = writeln!(
        shapes,
        r#"      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="{next_shape_id}" name="Title"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="title"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="457200"/><a:ext cx="10820400" cy="1143000"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        </p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
{title_paras}        </p:txBody>
      </p:sp>"#
    );
    next_shape_id += 1;

    // Optional subtitle shape placed cleanly below the title.
    let subtitle = slide
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(sub) = subtitle {
        let sub_paras = format_plain_paragraphs(sub, 1800, false, Some("475569"));
        let _ = writeln!(
            shapes,
            r#"      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="{next_shape_id}" name="Subtitle"/>
          <p:cNvSpPr/>
          <p:nvPr/>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="1600200"/><a:ext cx="10820400" cy="548640"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        </p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
{sub_paras}        </p:txBody>
      </p:sp>"#
        );
        next_shape_id += 1;
    }

    // Content shape holding body paragraphs and/or bullet points.
    let (content_y, content_cy) = if subtitle.is_some() {
        (2286000u32, 4023360u32)
    } else {
        (1752600u32, 4556760u32)
    };

    let mut content_paras = String::new();
    if let Some(body) = slide
        .body
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        content_paras.push_str(&format_plain_paragraphs(body, 1800, false, None));
    }
    for bullet in &slide.bullets {
        let escaped = escape(bullet);
        let _ = writeln!(
            content_paras,
            r#"          <a:p><a:pPr marL="342900" indent="-228600"><a:buFont typeface="Arial"/><a:buChar char="•"/></a:pPr><a:r><a:rPr lang="en-US" sz="1800" dirty="0"/><a:t>{escaped}</a:t></a:r></a:p>"#
        );
    }
    if content_paras.is_empty() {
        content_paras.push_str("          <a:p><a:endParaRPr lang=\"en-US\"/></a:p>\n");
    }

    let _ = writeln!(
        shapes,
        r#"      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="{next_shape_id}" name="Content"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="body" idx="1"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="{content_y}"/><a:ext cx="10820400" cy="{content_cy}"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        </p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
{content_paras}        </p:txBody>
      </p:sp>"#
    );

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr>
        <p:cNvPr id="1" name=""/>
        <p:cNvGrpSpPr/>
        <p:nvPr/>
      </p:nvGrpSpPr>
      <p:grpSpPr>
        <a:xfrm>
          <a:off x="0" y="0"/>
          <a:ext cx="0" cy="0"/>
          <a:chOff x="0" y="0"/>
          <a:chExt cx="0" cy="0"/>
        </a:xfrm>
      </p:grpSpPr>
{shapes}    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>
"#
    )
}

fn build_notes_slide_xml(notes: &str) -> String {
    let notes_paras = format_plain_paragraphs(notes, 1200, false, None);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr>
        <p:cNvPr id="1" name=""/>
        <p:cNvGrpSpPr/>
        <p:nvPr/>
      </p:nvGrpSpPr>
      <p:grpSpPr>
        <a:xfrm>
          <a:off x="0" y="0"/>
          <a:ext cx="0" cy="0"/>
          <a:chOff x="0" y="0"/>
          <a:chExt cx="0" cy="0"/>
        </a:xfrm>
      </p:grpSpPr>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="2" name="Slide Image Placeholder 1"/>
          <p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="sldImg"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="457200"/><a:ext cx="5486400" cy="3086100"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        </p:spPr>
      </p:sp>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="3" name="Notes Placeholder 2"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="body" idx="1"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="3886200"/><a:ext cx="5486400" cy="4572000"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        </p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
{notes_paras}        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:notes>
"#
    )
}

fn format_plain_paragraphs(
    text: &str,
    size_hundredths_pt: u32,
    bold: bool,
    color_hex: Option<&str>,
) -> String {
    if text.is_empty() {
        return "          <a:p><a:endParaRPr lang=\"en-US\"/></a:p>\n".to_string();
    }

    let bold_attr = if bold { " b=\"1\"" } else { "" };
    let color_elem = color_hex
        .map(|hex| format!("<a:solidFill><a:srgbClr val=\"{hex}\"/></a:solidFill>"))
        .unwrap_or_default();

    let mut out = String::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            out.push_str("          <a:p><a:endParaRPr lang=\"en-US\"/></a:p>\n");
        } else {
            let escaped = escape(line);
            let _ = writeln!(
                out,
                r#"          <a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang="en-US" sz="{size_hundredths_pt}"{bold_attr} dirty="0">{color_elem}</a:rPr><a:t>{escaped}</a:t></a:r></a:p>"#
            );
        }
    }
    out
}

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>
"#;

const SLIDE_MASTER_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>
"#;

const SLIDE_LAYOUT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>
"#;

const NOTES_MASTER_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>
"#;

const NOTES_MASTER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notesMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg>
      <p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef>
    </p:bg>
    <p:spTree>
      <p:nvGrpSpPr>
        <p:cNvPr id="1" name=""/>
        <p:cNvGrpSpPr/>
        <p:nvPr/>
      </p:nvGrpSpPr>
      <p:grpSpPr>
        <a:xfrm>
          <a:off x="0" y="0"/>
          <a:ext cx="0" cy="0"/>
          <a:chOff x="0" y="0"/>
          <a:chExt cx="0" cy="0"/>
        </a:xfrm>
      </p:grpSpPr>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="2" name="Slide Image Placeholder 1"/>
          <p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="sldImg"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="685800"/><a:ext cx="5486400" cy="4114800"/></a:xfrm>
        </p:spPr>
      </p:sp>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="3" name="Notes Placeholder 2"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="body" idx="1"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="5143500"/><a:ext cx="5486400" cy="3429000"/></a:xfrm>
        </p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:notesStyle>
    <a:lvl1pPr marL="0">
      <a:defRPr sz="1200">
        <a:solidFill><a:schemeClr val="tx1"/></a:solidFill>
      </a:defRPr>
    </a:lvl1pPr>
  </p:notesStyle>
</p:notesMaster>
"#;

const SLIDE_MASTER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg>
      <p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef>
    </p:bg>
    <p:spTree>
      <p:nvGrpSpPr>
        <p:cNvPr id="1" name=""/>
        <p:cNvGrpSpPr/>
        <p:nvPr/>
      </p:nvGrpSpPr>
      <p:grpSpPr>
        <a:xfrm>
          <a:off x="0" y="0"/>
          <a:ext cx="0" cy="0"/>
          <a:chOff x="0" y="0"/>
          <a:chExt cx="0" cy="0"/>
        </a:xfrm>
      </p:grpSpPr>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst>
    <p:sldLayoutId id="2147483649" r:id="rId1"/>
  </p:sldLayoutIdLst>
  <p:txStyles>
    <p:titleStyle>
      <a:lvl1pPr algn="l"><a:defRPr sz="3200" b="1"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr>
    </p:titleStyle>
    <p:bodyStyle>
      <a:lvl1pPr marL="342900" indent="-228600"><a:defRPr sz="1800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr>
    </p:bodyStyle>
    <p:otherStyle>
      <a:defPPr><a:defRPr lang="en-US"/></a:defPPr>
    </p:otherStyle>
  </p:txStyles>
</p:sldMaster>
"#;

const SLIDE_LAYOUT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="obj" preserve="1">
  <p:cSld name="Title and Content">
    <p:spTree>
      <p:nvGrpSpPr>
        <p:cNvPr id="1" name=""/>
        <p:cNvGrpSpPr/>
        <p:nvPr/>
      </p:nvGrpSpPr>
      <p:grpSpPr>
        <a:xfrm>
          <a:off x="0" y="0"/>
          <a:ext cx="0" cy="0"/>
          <a:chOff x="0" y="0"/>
          <a:chExt cx="0" cy="0"/>
        </a:xfrm>
      </p:grpSpPr>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="2" name="Title 1"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="title"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="457200"/><a:ext cx="10820400" cy="1143000"/></a:xfrm>
        </p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr>
          <p:cNvPr id="3" name="Content Placeholder 2"/>
          <p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>
          <p:nvPr><p:ph type="body" idx="1"/></p:nvPr>
        </p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="1752600"/><a:ext cx="10820400" cy="4556760"/></a:xfrm>
        </p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>
"#;

const THEME_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office Theme">
  <a:themeElements>
    <a:clrScheme name="Office">
      <a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>
      <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1F2937"/></a:dk2>
      <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="2563EB"/></a:accent1>
      <a:accent2><a:srgbClr val="0F766E"/></a:accent2>
      <a:accent3><a:srgbClr val="D97706"/></a:accent3>
      <a:accent4><a:srgbClr val="7C3AED"/></a:accent4>
      <a:accent5><a:srgbClr val="0284C7"/></a:accent5>
      <a:accent6><a:srgbClr val="059669"/></a:accent6>
      <a:hlink><a:srgbClr val="2563EB"/></a:hlink>
      <a:folHlink><a:srgbClr val="6D28D9"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="Office">
      <a:majorFont>
        <a:latin typeface="Calibri"/>
        <a:ea typeface=""/>
        <a:cs typeface=""/>
      </a:majorFont>
      <a:minorFont>
        <a:latin typeface="Calibri"/>
        <a:ea typeface=""/>
        <a:cs typeface=""/>
      </a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="Office">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
      </a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::read_zip_entry_limited;
    use crate::types::TextReplacement;
    use quick_xml::events::Event;
    use quick_xml::reader::Reader;
    use std::fs::File;
    use std::io::Read;
    use tempfile::tempdir;
    use zip::ZipArchive;

    fn read_entry(path: &Path, name: &str) -> String {
        let file = File::open(path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        let mut entry = archive.by_name(name).unwrap();
        let mut out = String::new();
        entry.read_to_string(&mut out).unwrap();
        out
    }

    fn verify_zip_xml_well_formed(path: &Path) -> Vec<String> {
        let file = File::open(path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().to_string();
            names.push(name.clone());
            if name.ends_with(".xml") || name.ends_with(".rels") {
                let bytes = read_zip_entry_limited(&mut entry, &name).unwrap();
                let xml = String::from_utf8(bytes).unwrap();
                let mut reader = Reader::from_str(&xml);
                while reader.read_event().unwrap() != Event::Eof {}
            }
        }
        names
    }

    #[test]
    fn creates_valid_pptx_with_notes_and_xml_escaping() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("deck.pptx");

        let spec = DocBuildSpec {
            mode: DocBuildMode::Create,
            title: Some("Q4 Review <2026> & Outlook".to_string()),
            slides: vec![
                SlideSpec {
                    title: "Revenue & Growth <YoY>".to_string(),
                    subtitle: Some("FY26 Summary".to_string()),
                    bullets: vec![
                        "ARR grew > 40%".to_string(),
                        "Retention @ 98% & climbing".to_string(),
                    ],
                    body: Some("Highlights for {{TEAM}}".to_string()),
                    notes: Some("Mention R&D <investment> explicitly".to_string()),
                },
                SlideSpec {
                    title: "Roadmap".to_string(),
                    subtitle: None,
                    bullets: vec!["Ship v2".to_string()],
                    body: None,
                    notes: None,
                },
            ],
            ..Default::default()
        };

        let summary = build_pptx(&path, &spec).unwrap();
        assert_eq!(summary.format, DocFormat::Pptx);
        assert_eq!(summary.mode, DocBuildMode::Create);
        assert!(summary.bytes_written > 0);

        let entries = verify_zip_xml_well_formed(&path);
        for required in [
            "[Content_Types].xml",
            "_rels/.rels",
            "docProps/core.xml",
            "ppt/presentation.xml",
            "ppt/_rels/presentation.xml.rels",
            "ppt/theme/theme1.xml",
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            "ppt/slideLayouts/slideLayout1.xml",
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            "ppt/notesMasters/notesMaster1.xml",
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            "ppt/slides/slide1.xml",
            "ppt/slides/_rels/slide1.xml.rels",
            "ppt/notesSlides/notesSlide1.xml",
            "ppt/notesSlides/_rels/notesSlide1.xml.rels",
            "ppt/slides/slide2.xml",
            "ppt/slides/_rels/slide2.xml.rels",
        ] {
            assert!(
                entries.iter().any(|e| e == required),
                "missing zip entry `{required}`"
            );
        }
        assert!(
            !entries
                .iter()
                .any(|e| e == "ppt/notesSlides/notesSlide2.xml")
        );

        let content_types = read_entry(&path, "[Content_Types].xml");
        assert!(content_types.contains("/ppt/notesSlides/notesSlide1.xml"));
        assert!(content_types.contains(
            r#"<Override PartName="/ppt/notesMasters/notesMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml"/>"#
        ));

        let presentation = read_entry(&path, "ppt/presentation.xml");
        let notes_master_pos = presentation.find("<p:notesMasterIdLst>").unwrap();
        let sld_lst_pos = presentation.find("<p:sldIdLst>").unwrap();
        assert!(notes_master_pos < sld_lst_pos);
        assert!(presentation.contains(r#"<p:notesMasterId r:id="rId5"/>"#));

        let presentation_rels = read_entry(&path, "ppt/_rels/presentation.xml.rels");
        assert!(presentation_rels.contains(
            r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="notesMasters/notesMaster1.xml"/>"#
        ));

        let notes1_rels = read_entry(&path, "ppt/notesSlides/_rels/notesSlide1.xml.rels");
        assert!(notes1_rels.contains(r#"Target="../notesMasters/notesMaster1.xml""#));
        assert!(notes1_rels.contains(r#"Target="../slides/slide1.xml""#));

        let slide1 = read_entry(&path, "ppt/slides/slide1.xml");
        assert!(slide1.contains(r#"<p:ph type="title"/>"#));
        assert!(slide1.contains("Revenue &amp; Growth &lt;YoY&gt;"));
        assert!(slide1.contains("ARR grew &gt; 40%"));

        let notes1 = read_entry(&path, "ppt/notesSlides/notesSlide1.xml");
        assert!(notes1.contains("Mention R&amp;D &lt;investment&gt; explicitly"));
    }

    #[test]
    fn edits_pptx_slides_and_notes_with_xml_escaping() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("template.pptx");

        build_pptx(
            &path,
            &DocBuildSpec {
                slides: vec![SlideSpec {
                    title: "Deck for {{CLIENT}}".to_string(),
                    subtitle: None,
                    bullets: vec!["Contact {{CLIENT}}".to_string()],
                    body: None,
                    notes: Some("Speaker note for {{CLIENT}}".to_string()),
                }],
                ..Default::default()
            },
        )
        .unwrap();

        let edit_spec = DocBuildSpec {
            mode: DocBuildMode::Edit,
            replacements: vec![TextReplacement {
                find: "{{CLIENT}}".to_string(),
                replace: "Alpha & Omega <Inc>".to_string(),
            }],
            ..Default::default()
        };

        let summary = build_pptx(&path, &edit_spec).unwrap();
        assert_eq!(summary.mode, DocBuildMode::Edit);
        verify_zip_xml_well_formed(&path);

        let slide1 = read_entry(&path, "ppt/slides/slide1.xml");
        assert!(slide1.contains("Alpha &amp; Omega &lt;Inc&gt;"));
        assert!(!slide1.contains("{{CLIENT}}"));

        let notes1 = read_entry(&path, "ppt/notesSlides/notesSlide1.xml");
        assert!(notes1.contains("Alpha &amp; Omega &lt;Inc&gt;"));
        assert!(!notes1.contains("{{CLIENT}}"));
    }

    #[test]
    fn omits_notes_master_when_no_slide_has_notes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("no_notes.pptx");
        build_pptx(
            &path,
            &DocBuildSpec {
                slides: vec![SlideSpec {
                    title: "Clean Slide".to_string(),
                    subtitle: None,
                    bullets: vec!["Point 1".to_string()],
                    body: None,
                    notes: None,
                }],
                ..Default::default()
            },
        )
        .unwrap();

        let entries = verify_zip_xml_well_formed(&path);
        assert!(!entries.iter().any(|e| e.contains("notesMaster")));

        let content_types = read_entry(&path, "[Content_Types].xml");
        assert!(!content_types.contains("notesMaster"));

        let presentation = read_entry(&path, "ppt/presentation.xml");
        assert!(!presentation.contains("notesMasterIdLst"));

        let presentation_rels = read_entry(&path, "ppt/_rels/presentation.xml.rels");
        assert!(!presentation_rels.contains("notesMaster"));
    }

    #[test]
    fn rejects_empty_slides_on_create() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("empty.pptx");
        assert!(matches!(
            build_pptx(&path, &DocBuildSpec::default()),
            Err(DocError::InvalidInput(_))
        ));
    }
}
