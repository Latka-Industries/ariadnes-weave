//! Turn print IR blocks into laid segments, images, and glyph sets.

mod columns;
mod figure;
mod hyphen;
mod ops;
mod prose;
mod runs;
mod slide;
mod table;

use crate::error::WeaveError;
use crate::font::FontBag;
use crate::image_prep::PreparedImage;
use crate::ir::{BreakHint, NoteKind, PrintBlock, PrintDocument, TextRun};
use crate::knobs::{LayoutKnobs, TextAlign};
use crate::profile::ProfileMetrics;

use super::math::layout_math;
use super::notes::NoteBook;
use super::types::{
    ForcedBreak, GlyphSets, LaidItem, LaidLine, LayoutDoc, LayoutSegment, PaintCategory,
};

use columns::{LayoutColumnsArgs, layout_columns};
use figure::PushFigureArgs;
use ops::layout_layout_ops;
use prose::{
    ListFlow, TocEntryParts, layout_callout, layout_code, layout_heading, layout_quote,
    push_list_lines, push_row, push_toc_entry,
};
use runs::{body_layout, layout_ctx, push_styled_runs};
use slide::layout_slide;
use table::push_table;

pub(super) struct LayoutCtx<'a> {
    pub(super) metrics: &'a ProfileMetrics,
    pub(super) fonts: &'a FontBag,
    pub(super) knobs: &'a LayoutKnobs,
    pub(super) glyph_sets: &'a mut GlyphSets,
    pub(super) notes: &'a mut super::notes::NoteBook,
}

/// Walk document blocks into layout segments (reading order + break hints).
pub(super) fn collect_layout(
    doc: &PrintDocument,
    metrics: &ProfileMetrics,
    fonts: &FontBag,
    knobs: &LayoutKnobs,
) -> Result<LayoutDoc, WeaveError> {
    let mut segments: Vec<(ForcedBreak, Vec<LaidItem>)> = vec![(ForcedBreak::None, Vec::new())];
    let mut images: Vec<PreparedImage> = Vec::new();
    let mut glyph_sets: GlyphSets = std::collections::BTreeMap::new();
    let mut notes = NoteBook::collect(doc);
    let mut section_stack: Vec<SectionFrame> = Vec::new();

    for block in &doc.blocks {
        layout_block(
            block,
            &mut LayoutWalk {
                layout_metrics: metrics,
                doc_metrics: metrics,
                fonts,
                knobs,
                segments: &mut segments,
                images: &mut images,
                glyph_sets: &mut glyph_sets,
                notes: &mut notes,
                inherit_align: None,
                section_stack: &mut section_stack,
            },
        )?;
    }

    assign_line_numbers(&mut segments, metrics, fonts, knobs, &mut glyph_sets)?;

    dump_endnotes(
        &notes,
        metrics,
        fonts,
        knobs,
        &mut segments,
        &mut images,
        &mut glyph_sets,
    )?;
    layout_footnote_bodies(&mut notes, metrics, fonts, knobs, &mut glyph_sets)?;

    Ok((segments, images, glyph_sets, notes))
}

/// Stamp 1-based line numbers on non-gap body lines when `[body].line_numbers`.
fn assign_line_numbers(
    segments: &mut [LayoutSegment],
    metrics: &ProfileMetrics,
    fonts: &FontBag,
    knobs: &LayoutKnobs,
    glyph_sets: &mut GlyphSets,
) -> Result<(), WeaveError> {
    if !knobs.prose.body.numbers {
        return Ok(());
    }
    let font_size = metrics.body_size * knobs.prose.body.size_factor;
    let face = crate::font::FaceRef::Bundled(crate::font::FaceId::SansRegular);
    let fill = knobs.prose.text_fill_rgb01();
    let mut n = 1_u32;
    for (_, items) in segments.iter_mut() {
        for item in items.iter_mut() {
            item.for_each_content_line_mut(&mut |line| {
                if line.is_gap() {
                    return;
                }
                line.line_no = Some(n);
                n += 1;
            });
        }
    }
    let mut failed = None;
    for (_, items) in segments.iter_mut() {
        for item in items.iter_mut() {
            item.for_each_content_line_mut(&mut |line| {
                if failed.is_some() {
                    return;
                }
                let Some(no) = line.line_no else {
                    return;
                };
                let text = no.to_string();
                match super::types::shape_and_record_spans(super::types::ShapeSpans {
                    fonts,
                    face,
                    text: &text,
                    font_size,
                    glyph_sets,
                    fill,
                    underline: false,
                    link_uri: None,
                    link_dest: None,
                    baseline_shift: 0.0,
                    note_id: None,
                }) {
                    Ok((spans, _)) => line.gutter_spans = spans,
                    Err(e) => failed = Some(e),
                }
            });
        }
    }
    if let Some(e) = failed {
        return Err(e);
    }
    Ok(())
}

fn dump_endnotes(
    notes: &NoteBook,
    metrics: &ProfileMetrics,
    fonts: &FontBag,
    knobs: &LayoutKnobs,
    segments: &mut Vec<LayoutSegment>,
    images: &mut Vec<PreparedImage>,
    glyph_sets: &mut GlyphSets,
) -> Result<(), WeaveError> {
    let ids = notes.referenced_ids(NoteKind::Endnote);
    if ids.is_empty() {
        return Ok(());
    }
    let extra = {
        let mut blocks = vec![PrintBlock::heading(
            1,
            vec![TextRun::plain("Notes")],
            BreakHint::None,
        )];
        for id in &ids {
            blocks.push(PrintBlock::paragraph(notes.labeled_runs(id)));
        }
        blocks
    };
    let mut unused = NoteBook::default();
    let mut section_stack: Vec<SectionFrame> = Vec::new();
    for block in &extra {
        layout_block(
            block,
            &mut LayoutWalk {
                layout_metrics: metrics,
                doc_metrics: metrics,
                fonts,
                knobs,
                segments,
                images,
                glyph_sets,
                notes: &mut unused,
                inherit_align: None,
                section_stack: &mut section_stack,
            },
        )?;
    }
    Ok(())
}

fn layout_footnote_bodies(
    notes: &mut NoteBook,
    metrics: &ProfileMetrics,
    fonts: &FontBag,
    knobs: &LayoutKnobs,
    glyph_sets: &mut GlyphSets,
) -> Result<(), WeaveError> {
    let ids = notes.referenced_ids(NoteKind::Footnote);
    let layout = footnote_run_layout(metrics, knobs);
    for id in ids {
        let runs = notes.labeled_runs(&id);
        let mut items = Vec::new();
        let mut unused = NoteBook::default();
        let mut ctx = layout_ctx(metrics, fonts, knobs, glyph_sets, &mut unused);
        push_styled_runs(&mut items, &runs, &mut ctx, layout)?;
        notes.laid_footnotes.insert(id, items);
    }
    Ok(())
}

fn footnote_run_layout(metrics: &ProfileMetrics, knobs: &LayoutKnobs) -> super::types::RunLayout {
    let font_size = metrics.body_size * knobs.page.footnote.size_factor;
    super::types::RunLayout {
        font_size,
        leading: font_size * knobs.page.footnote.leading_factor,
        gap_after: 2.0,
        glue_last_content: false,
        mode: super::types::FaceMode::Body,
        indent: 0.0,
        max_width: None,
        paint: PaintCategory::Text,
        hard_break_overflow: true,
        text_align: TextAlign::Left,
    }
}

/// Pack `[paragraph].text_align`, overridden by inherit then explicit (THI-398).
fn resolved_prose_align(
    explicit: Option<TextAlign>,
    inherit: Option<TextAlign>,
    knobs: &LayoutKnobs,
) -> TextAlign {
    explicit
        .or(inherit)
        .unwrap_or(knobs.prose.paragraph.text_align)
}

/// Quotes stay flush-start unless a block, region, or `[quote].text_align` sets align.
fn resolved_quote_align(
    explicit: Option<TextAlign>,
    inherit: Option<TextAlign>,
    knobs: &LayoutKnobs,
) -> TextAlign {
    explicit
        .or(inherit)
        .or(knobs.prose.quote.text_align)
        .unwrap_or(TextAlign::Left)
}

/// Heading-scoped body size and spacing (THI-435 / THI-811).
///
/// A later heading of the same or higher level replaces the frame. A nested
/// heading inherits unset spacing fields from the parent frame.
#[derive(Clone, Copy)]
pub(super) struct SectionFrame {
    level: u8,
    body_size: f32,
    leading_milli: Option<u32>,
    space_before_pt: Option<u16>,
    space_after_pt: Option<u16>,
}

/// Convert `leading_milli` (thousandths of font size; `1150` = 1.15) to PDF points.
#[allow(clippy::cast_precision_loss)]
pub(super) fn leading_from_milli(font_size: f32, milli: u32) -> f32 {
    font_size * (milli as f32) / 1000.0
}

/// Active section, if a heading has opened one.
fn current_section(section_stack: &[SectionFrame]) -> Option<SectionFrame> {
    section_stack.last().copied()
}

/// Clone layout metrics with section body size and leading (THI-435 / THI-811).
///
/// When `leading_milli` is set, leading is `section_font_size * milli / 1000`
/// and the document ratio is not applied again. Otherwise leading is scaled
/// from the **document** profile ratio (not the already-scaled layout metrics).
fn effective_section_metrics(
    layout_metrics: &ProfileMetrics,
    doc_metrics: &ProfileMetrics,
    section: Option<SectionFrame>,
) -> ProfileMetrics {
    let mut m = *layout_metrics;
    let section_body = section.map_or(doc_metrics.body_size, |frame| frame.body_size);
    m.body_size = section_body;
    if let Some(milli) = section.and_then(|frame| frame.leading_milli) {
        m.body_leading = leading_from_milli(section_body, milli);
    } else if doc_metrics.body_size > 0.0 {
        m.body_leading = doc_metrics.body_leading * (section_body / doc_metrics.body_size);
    }
    m
}

fn push_heading_section(
    level: u8,
    body_size: Option<u16>,
    leading_milli: Option<u32>,
    space_before_pt: Option<u16>,
    space_after_pt: Option<u16>,
    section_stack: &mut Vec<SectionFrame>,
    doc_metrics: &ProfileMetrics,
) -> SectionFrame {
    while section_stack
        .last()
        .is_some_and(|frame| frame.level >= level)
    {
        section_stack.pop();
    }
    let parent = section_stack.last().copied();
    let frame = SectionFrame {
        level,
        body_size: body_size.map_or(doc_metrics.body_size, f32::from),
        leading_milli: leading_milli.or_else(|| parent.and_then(|frame| frame.leading_milli)),
        space_before_pt: space_before_pt.or_else(|| parent.and_then(|frame| frame.space_before_pt)),
        space_after_pt: space_after_pt.or_else(|| parent.and_then(|frame| frame.space_after_pt)),
    };
    section_stack.push(frame);
    frame
}

/// Point gap for one edge: explicit block value, then section, then pack default.
fn resolve_gap(block_pt: Option<u16>, section_pt: Option<u16>, pack: f32) -> f32 {
    block_pt.or(section_pt).map_or(pack, f32::from)
}

/// Shared state for one layout walk over print blocks.
struct LayoutWalk<'a> {
    layout_metrics: &'a ProfileMetrics,
    doc_metrics: &'a ProfileMetrics,
    fonts: &'a FontBag,
    knobs: &'a LayoutKnobs,
    segments: &'a mut Vec<LayoutSegment>,
    images: &'a mut Vec<PreparedImage>,
    glyph_sets: &'a mut GlyphSets,
    notes: &'a mut NoteBook,
    inherit_align: Option<TextAlign>,
    section_stack: &'a mut Vec<SectionFrame>,
}

fn layout_block(block: &PrintBlock, walk: &mut LayoutWalk<'_>) -> Result<(), WeaveError> {
    match block {
        PrintBlock::Break(hint) => {
            if hint.forces_page_break() {
                walk.segments.push((ForcedBreak::Always, Vec::new()));
            }
        }
        PrintBlock::Note { .. } => {}
        PrintBlock::Heading {
            level,
            runs,
            break_before,
            dest_id,
            body_size,
            leading_milli,
            space_before_pt,
            space_after_pt,
        } => {
            push_heading_section(
                *level,
                *body_size,
                *leading_milli,
                *space_before_pt,
                *space_after_pt,
                walk.section_stack,
                walk.doc_metrics,
            );
            let metrics = effective_section_metrics(
                walk.layout_metrics,
                walk.doc_metrics,
                current_section(walk.section_stack),
            );
            let mut ctx = layout_ctx(
                &metrics,
                walk.fonts,
                walk.knobs,
                walk.glyph_sets,
                walk.notes,
            );
            layout_heading(
                *level,
                runs,
                *break_before,
                dest_id.as_deref(),
                &mut ctx,
                walk.segments,
            )?;
        }
        PrintBlock::TocEntry {
            title,
            page_label,
            dest_id,
            indent,
            leaders,
        } => {
            let metrics = effective_section_metrics(
                walk.layout_metrics,
                walk.doc_metrics,
                current_section(walk.section_stack),
            );
            PushTocEntryArgs {
                title,
                page_label: page_label.as_deref(),
                dest_id: dest_id.as_deref(),
                indent: *indent,
                leaders: *leaders,
                metrics: &metrics,
                fonts: walk.fonts,
                knobs: walk.knobs,
                segments: walk.segments,
                glyph_sets: walk.glyph_sets,
                notes: walk.notes,
            }
            .run()?;
        }
        PrintBlock::Paragraph { .. }
        | PrintBlock::Quote { .. }
        | PrintBlock::Callout { .. }
        | PrintBlock::Code { .. }
        | PrintBlock::List { .. } => {
            let section = current_section(walk.section_stack);
            let metrics = effective_section_metrics(walk.layout_metrics, walk.doc_metrics, section);
            layout_flow_block(block, &metrics, section, walk)?;
        }
        other => {
            let metrics = effective_section_metrics(
                walk.layout_metrics,
                walk.doc_metrics,
                current_section(walk.section_stack),
            );
            layout_structure_block(other, &metrics, walk)?;
        }
    }
    Ok(())
}

fn with_block_leading(metrics: &ProfileMetrics, leading_milli: Option<u32>) -> ProfileMetrics {
    let mut m = *metrics;
    if let Some(milli) = leading_milli {
        m.body_leading = leading_from_milli(m.body_size, milli);
    }
    m
}

fn layout_flow_block(
    block: &PrintBlock,
    metrics: &ProfileMetrics,
    section: Option<SectionFrame>,
    walk: &mut LayoutWalk<'_>,
) -> Result<(), WeaveError> {
    let block_leading = match block {
        PrintBlock::Paragraph { leading_milli, .. }
        | PrintBlock::Quote { leading_milli, .. }
        | PrintBlock::Callout { leading_milli, .. }
        | PrintBlock::List { leading_milli, .. } => *leading_milli,
        _ => None,
    };
    let block_metrics = with_block_leading(metrics, block_leading);
    let section_before = section.and_then(|frame| frame.space_before_pt);
    let section_after = section.and_then(|frame| frame.space_after_pt);
    let fonts = walk.fonts;
    let knobs = walk.knobs;
    let inherit_align = walk.inherit_align;
    let segments = &mut *walk.segments;
    let glyph_sets = &mut *walk.glyph_sets;
    let notes = &mut *walk.notes;
    let mut ctx = layout_ctx(&block_metrics, fonts, knobs, glyph_sets, notes);
    match block {
        PrintBlock::Paragraph {
            runs,
            indent,
            text_align,
            leading_milli: _,
            space_before_pt,
            space_after_pt,
        } => {
            let seg = segments.last_mut().expect("segment");
            let gap_before = resolve_gap(
                *space_before_pt,
                section_before,
                knobs.prose.paragraph.gap_before,
            );
            if gap_before > 0.0 {
                seg.1.push(LaidItem::Text(LaidLine::gap(gap_before)));
            }
            let band = knobs.prose.indent.pts(*indent) + knobs.prose.paragraph.pad_start;
            let align = resolved_prose_align(*text_align, inherit_align, knobs);
            let mut layout = body_layout(&block_metrics, knobs, band, PaintCategory::Text, align);
            layout.gap_after = resolve_gap(
                *space_after_pt,
                section_after,
                knobs.prose.paragraph.gap_after,
            );
            push_styled_runs(&mut seg.1, runs, &mut ctx, layout)
        }
        PrintBlock::Quote {
            runs,
            text_align,
            leading_milli: _,
            space_before_pt,
            space_after_pt,
        } => {
            let gap_before = resolve_gap(*space_before_pt, section_before, 0.0);
            let gap_after = resolve_gap(
                *space_after_pt,
                section_after,
                knobs.prose.paragraph.gap_after,
            );
            layout_quote(
                runs,
                resolved_quote_align(*text_align, inherit_align, knobs),
                gap_before,
                gap_after,
                &mut ctx,
                segments,
            )
        }
        PrintBlock::Callout {
            title,
            body,
            callout_kind: _,
            leading_milli: _,
            space_before_pt,
            space_after_pt,
        } => {
            let gap_before = space_before_pt.map_or(0.0, f32::from);
            let gap_after = space_after_pt.map_or(knobs.prose.paragraph.gap_after, f32::from);
            layout_callout(title, body, gap_before, gap_after, &mut ctx, segments)
        }
        PrintBlock::Code { lang: _, text } => layout_code(text, &mut ctx, segments),
        PrintBlock::List {
            ordered,
            items,
            indent,
            text_align,
            leading_milli,
            space_before_pt,
            space_after_pt,
        } => {
            let seg = segments.last_mut().expect("segment");
            let gap_before = resolve_gap(*space_before_pt, section_before, 0.0);
            if gap_before > 0.0 {
                seg.1.push(LaidItem::Text(LaidLine::gap(gap_before)));
            }
            let pack_after = if block_metrics.dense_headings {
                2.5
            } else {
                8.0
            };
            let gap_after = resolve_gap(*space_after_pt, section_after, pack_after);
            let list_leading = leading_milli
                .or_else(|| section.and_then(|frame| frame.leading_milli))
                .map(|_| block_metrics.body_leading);
            let align = resolved_prose_align(*text_align, inherit_align, knobs);
            let flow = ListFlow {
                ordered: *ordered,
                items,
                band_indent: *indent,
                depth: 0,
                text_align: align,
                gap_after,
                section_leading: list_leading,
            };
            push_list_lines(&mut seg.1, &flow, &mut ctx)
        }
        _ => unreachable!("non-flow block in layout_flow_block"),
    }
}

fn layout_structure_block(
    block: &PrintBlock,
    metrics: &ProfileMetrics,
    walk: &mut LayoutWalk<'_>,
) -> Result<(), WeaveError> {
    let layout_metrics = walk.layout_metrics;
    let doc_metrics = walk.doc_metrics;
    let fonts = walk.fonts;
    let knobs = walk.knobs;
    let inherit_align = walk.inherit_align;
    let segments = &mut *walk.segments;
    let images = &mut *walk.images;
    let glyph_sets = &mut *walk.glyph_sets;
    let notes = &mut *walk.notes;
    let section_stack = &mut *walk.section_stack;
    match block {
        PrintBlock::Table { rows, dest_id } => {
            let mut ctx = layout_ctx(metrics, fonts, knobs, glyph_sets, notes);
            let seg = segments.last_mut().expect("segment");
            push_table(&mut seg.1, rows, dest_id.as_deref(), &mut ctx)?;
        }
        PrintBlock::Row { panes, indent } => {
            let mut ctx = layout_ctx(metrics, fonts, knobs, glyph_sets, notes);
            let seg = segments.last_mut().expect("segment");
            push_row(&mut seg.1, panes, *indent, &mut ctx)?;
        }
        PrintBlock::Figure {
            image,
            alt,
            title,
            caption,
            placement,
            dest_id,
            scale_milli,
            crop,
            title_align,
            caption_align,
        } => PushFigureArgs {
            segments,
            images,
            image,
            alt,
            title,
            caption,
            placement: *placement,
            dest_id: dest_id.as_deref(),
            scale_milli: *scale_milli,
            crop: *crop,
            title_align: *title_align,
            caption_align: *caption_align,
            metrics,
            fonts,
            knobs,
            glyph_sets,
            notes,
        }
        .run()?,
        PrintBlock::Math { display, latex } => {
            layout_math(
                *display,
                latex,
                metrics,
                fonts,
                &knobs.math,
                segments,
                glyph_sets,
            )?;
        }
        PrintBlock::Slide { layout_id, regions } => {
            let mut ctx = layout_ctx(metrics, fonts, knobs, glyph_sets, notes);
            layout_slide(layout_id, regions, &mut ctx, segments)?;
        }
        PrintBlock::Layout { ops } => {
            let mut ctx = layout_ctx(metrics, fonts, knobs, glyph_sets, notes);
            layout_layout_ops(ops, &mut ctx, segments)?;
        }
        PrintBlock::Columns {
            count,
            gap,
            children,
            text_align,
        } => layout_columns(LayoutColumnsArgs {
            count: *count,
            gap: *gap,
            children,
            inherit_align: text_align.or(inherit_align),
            layout_metrics,
            doc_metrics,
            metrics,
            fonts,
            knobs,
            segments,
            images,
            glyph_sets,
            notes,
            section_stack,
        })?,
        PrintBlock::Note { .. } => {}
        _ => unreachable!("text-like blocks handled in layout_block"),
    }
    Ok(())
}

/// Inputs for laying out a [`PrintBlock::TocEntry`].
struct PushTocEntryArgs<'a> {
    title: &'a [crate::ir::TextRun],
    page_label: Option<&'a str>,
    dest_id: Option<&'a str>,
    indent: u32,
    leaders: bool,
    metrics: &'a ProfileMetrics,
    fonts: &'a FontBag,
    knobs: &'a LayoutKnobs,
    segments: &'a mut [LayoutSegment],
    glyph_sets: &'a mut GlyphSets,
    notes: &'a mut NoteBook,
}

impl PushTocEntryArgs<'_> {
    fn run(self) -> Result<(), WeaveError> {
        let mut ctx = layout_ctx(
            self.metrics,
            self.fonts,
            self.knobs,
            self.glyph_sets,
            self.notes,
        );
        let seg = self.segments.last_mut().expect("segment");
        push_toc_entry(
            &mut seg.1,
            &TocEntryParts {
                title: self.title,
                page_label: self.page_label,
                dest_id: self.dest_id,
                indent: self.indent,
                leaders: self.leaders,
            },
            &mut ctx,
        )
    }
}

fn segment_has_content(segments: &[LayoutSegment]) -> bool {
    segments.last().is_some_and(|(_, items)| !items.is_empty())
}

fn block_name(block: &PrintBlock) -> &'static str {
    match block {
        PrintBlock::Heading { .. } => "heading",
        PrintBlock::Paragraph { .. } => "paragraph",
        PrintBlock::List { .. } => "list",
        PrintBlock::Code { .. } => "code",
        PrintBlock::Quote { .. } => "quote",
        PrintBlock::Callout { .. } => "callout",
        PrintBlock::Table { .. } => "table",
        PrintBlock::Row { .. } => "row",
        PrintBlock::TocEntry { .. } => "toc_entry",
        PrintBlock::Figure { .. } => "figure",
        PrintBlock::Math { .. } => "math",
        PrintBlock::Slide { .. } => "slide",
        PrintBlock::Layout { .. } => "layout",
        PrintBlock::Columns { .. } => "columns",
        PrintBlock::Note { .. } => "note",
        PrintBlock::Break(_) => "break",
    }
}

#[cfg(test)]
mod section_body_tests {
    use super::collect_layout;
    use crate::font::FontBag;
    use crate::ir::{
        BlockSpacing, BreakHint, HeadingSection, ListItem, PrintBlock, PrintDocument, PrintMeta,
        PrintProfileId, TextRun,
    };
    use crate::knobs::LayoutKnobs;
    use crate::options::EmitOptions;
    use crate::profile;
    use crate::resolve_fonts::build_font_bag;

    use super::super::types::{LaidItem, LayoutSegment};

    fn span_font_sizes(segments: &[LayoutSegment]) -> Vec<f32> {
        let mut sizes = Vec::new();
        for (_, items) in segments {
            for item in items {
                let LaidItem::Text(line) = item else {
                    continue;
                };
                if line.is_gap() {
                    continue;
                }
                for span in &line.spans {
                    if !span.glyphs.is_empty() {
                        sizes.push(span.font_size);
                    }
                }
            }
        }
        sizes
    }

    /// THI-435: per-heading `body_size` scales body (and derived heading) runs in each section.
    #[test]
    fn heading_section_body_size_scales_section_paragraphs() {
        let doc = PrintDocument {
            meta: PrintMeta {
                title: "Sections".into(),
                doc_kind: "note".into(),
                language: None,
                source_doc_id: None,
            },
            profile: PrintProfileId::print_v0(),
            blocks: vec![
                PrintBlock::heading_sized(
                    1,
                    vec![TextRun::plain("Large section")],
                    BreakHint::None,
                    Some(14),
                ),
                PrintBlock::paragraph(vec![TextRun::plain("Large body text.")]),
                PrintBlock::heading_sized(
                    1,
                    vec![TextRun::plain("Small section")],
                    BreakHint::None,
                    Some(9),
                ),
                PrintBlock::paragraph(vec![TextRun::plain("Small body text.")]),
            ],
        };
        let metrics = profile::resolve_metrics(&doc.profile).expect("metrics");
        let opts = EmitOptions::bundled_only();
        let layout = LayoutKnobs::bundled();
        let fonts: FontBag = build_font_bag(&doc, &opts).expect("fonts");
        let (segments, _, _, _) = collect_layout(&doc, &metrics, &fonts, &layout).expect("layout");
        let sizes = span_font_sizes(&segments);
        assert!(
            sizes.iter().any(|s| (*s - 14.0).abs() < 0.01),
            "expected 14pt section body in layout, got {sizes:?}"
        );
        assert!(
            sizes.iter().any(|s| (*s - 9.0).abs() < 0.01),
            "expected 9pt section body in layout, got {sizes:?}"
        );
        assert_ne!(
            metrics.body_size, 14.0,
            "test needs a profile default distinct from 14pt"
        );
    }

    struct Probe {
        gap: bool,
        leading: f32,
        font: Option<f32>,
    }

    fn probes(segments: &[LayoutSegment]) -> Vec<Probe> {
        let mut out = Vec::new();
        for (_, items) in segments {
            for item in items {
                let LaidItem::Text(line) = item else {
                    continue;
                };
                out.push(Probe {
                    gap: line.is_gap(),
                    leading: line.leading,
                    font: line.spans.first().map(|span| span.font_size),
                });
            }
        }
        out
    }

    /// Body lines at `font`: immediate previous gap, line leading, immediate following gap.
    fn body_edges(lines: &[Probe], font: f32) -> Vec<(f32, f32, f32)> {
        let mut edges = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if line.gap {
                continue;
            }
            let Some(size) = line.font else {
                continue;
            };
            if (size - font).abs() > 0.05 {
                continue;
            }
            let before = i
                .checked_sub(1)
                .and_then(|prev| lines.get(prev))
                .filter(|prev| prev.gap)
                .map_or(0.0, |prev| prev.leading);
            let after = lines
                .get(i + 1)
                .filter(|next| next.gap)
                .map_or(0.0, |next| next.leading);
            edges.push((before, line.leading, after));
        }
        edges
    }

    fn lay(blocks: Vec<PrintBlock>) -> (Vec<LayoutSegment>, crate::profile::ProfileMetrics) {
        let doc = PrintDocument {
            meta: PrintMeta {
                title: "Sections".into(),
                doc_kind: "note".into(),
                language: None,
                source_doc_id: None,
            },
            profile: PrintProfileId::print_v0(),
            blocks,
        };
        let metrics = profile::resolve_metrics(&doc.profile).expect("metrics");
        let fonts: FontBag = build_font_bag(&doc, &EmitOptions::bundled_only()).expect("fonts");
        let (segments, _, _, _) =
            collect_layout(&doc, &metrics, &fonts, &LayoutKnobs::bundled()).expect("layout");
        (segments, metrics)
    }

    fn heading(
        level: u8,
        title: &str,
        body_size: Option<u16>,
        leading_milli: Option<u32>,
        space_before_pt: Option<u16>,
        space_after_pt: Option<u16>,
    ) -> PrintBlock {
        PrintBlock::heading_section(
            level,
            vec![TextRun::plain(title)],
            BreakHint::None,
            None,
            HeadingSection {
                body_size,
                leading_milli,
                space_before_pt,
                space_after_pt,
            },
        )
    }

    fn bullet(text: &str) -> PrintBlock {
        PrintBlock::List {
            ordered: false,
            items: vec![ListItem {
                runs: vec![TextRun::plain(text)],
                children: Vec::new(),
            }],
            indent: 0,
            text_align: None,
            leading_milli: None,
            space_before_pt: None,
            space_after_pt: None,
        }
    }

    fn assert_close(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < 0.05,
            "{what}: expected {expected}, got {actual}"
        );
    }

    /// THI-811: two sections lay out with different leading and paragraph gaps.
    #[test]
    fn heading_section_spacing_differs_by_section() {
        let (segments, metrics) = lay(vec![
            heading(1, "Open", None, Some(1600), Some(12), Some(4)),
            PrintBlock::paragraph(vec![TextRun::plain("Open para.")]),
            PrintBlock::quote(vec![TextRun::plain("Open quote.")]),
            bullet("Open item"),
            heading(1, "Tight", None, Some(1000), Some(0), Some(20)),
            PrintBlock::paragraph(vec![TextRun::plain("Tight para.")]),
            PrintBlock::quote(vec![TextRun::plain("Tight quote.")]),
            bullet("Tight item"),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 6, "para, quote, and list in each section");
        let open_leading = metrics.body_size * 1.6;
        let tight_leading = metrics.body_size * 1.0;
        for (before, leading, after) in &edges[..3] {
            assert_close(*before, 12.0, "open space before");
            assert_close(*leading, open_leading, "open leading");
            assert_close(*after, 4.0, "open space after");
        }
        // No extra before-gap: the first tight block sits on the heading's own gap.
        assert_close(edges[3].0, 8.0, "tight paragraph keeps heading gap");
        assert_close(edges[3].1, tight_leading, "tight paragraph leading");
        assert_close(edges[3].2, 20.0, "tight paragraph space after");
        for (before, leading, after) in &edges[4..] {
            assert_close(*before, 20.0, "tight block uses previous space after");
            assert_close(*leading, tight_leading, "tight leading");
            assert_close(*after, 20.0, "tight space after");
        }
        assert!(
            (open_leading - metrics.body_leading).abs() > 0.5,
            "section leading must not fall back to the document ratio"
        );
    }

    /// THI-811: `size=` alone still scales leading by the document ratio (THI-435).
    #[test]
    fn size_only_heading_scales_leading_by_document_ratio() {
        let (segments, metrics) = lay(vec![
            heading(1, "Large", Some(14), None, None, None),
            PrintBlock::paragraph(vec![TextRun::plain("Large body.")]),
            heading(1, "Small", Some(9), None, None, None),
            PrintBlock::paragraph(vec![TextRun::plain("Small body.")]),
        ]);
        let lines = probes(&segments);
        let large = body_edges(&lines, 14.0);
        let small = body_edges(&lines, 9.0);
        assert_eq!(large.len(), 1);
        assert_eq!(small.len(), 1);
        let ratio = |size: f32| metrics.body_leading * (size / metrics.body_size);
        assert_close(large[0].1, ratio(14.0), "14pt leading");
        assert_close(small[0].1, ratio(9.0), "9pt leading");
        assert_close(large[0].2, 10.0, "pack space after");
        assert_close(small[0].2, 10.0, "pack space after");
    }

    /// A same-level heading replaces spacing. Omitted fields return to document metrics.
    #[test]
    fn same_level_heading_replaces_section_spacing() {
        let (segments, metrics) = lay(vec![
            heading(1, "Set", None, Some(1600), Some(12), Some(4)),
            PrintBlock::paragraph(vec![TextRun::plain("Set body.")]),
            heading(1, "Clear", None, None, None, None),
            PrintBlock::paragraph(vec![TextRun::plain("Clear body.")]),
            heading(1, "Before only", None, None, Some(3), None),
            PrintBlock::paragraph(vec![TextRun::plain("Before only.")]),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 3);
        assert_close(edges[0].1, metrics.body_size * 1.6, "set leading");
        assert_close(edges[0].0, 12.0, "set space before");
        assert_close(edges[0].2, 4.0, "set space after");
        assert_close(edges[1].1, metrics.body_leading, "cleared leading");
        assert_close(edges[1].0, 8.0, "cleared space before");
        assert_close(edges[1].2, 10.0, "cleared space after");
        assert_close(
            edges[2].1,
            metrics.body_leading,
            "sibling does not inherit leading",
        );
        assert_close(edges[2].0, 3.0, "sibling space before");
        assert_close(edges[2].2, 10.0, "sibling space after stays pack");
    }

    /// A nested heading inherits unset spacing and can override one edge.
    #[test]
    fn nested_heading_inherits_spacing_until_override() {
        let (segments, metrics) = lay(vec![
            heading(1, "Parent", None, Some(1600), Some(12), Some(6)),
            heading(2, "Child", None, None, None, None),
            PrintBlock::paragraph(vec![TextRun::plain("Inherited.")]),
            heading(2, "Tweak", None, None, Some(2), None),
            PrintBlock::paragraph(vec![TextRun::plain("Tweaked.")]),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 2);
        let leading = metrics.body_size * 1.6;
        assert_close(edges[0].0, 12.0, "inherited space before");
        assert_close(edges[0].1, leading, "inherited leading");
        assert_close(edges[0].2, 6.0, "inherited space after");
        assert_close(edges[1].0, 2.0, "overridden space before");
        assert_close(edges[1].1, leading, "leading still inherited");
        assert_close(edges[1].2, 6.0, "space after still inherited");
    }

    #[test]
    fn heading_spacing_fields_round_trip_and_stay_optional() {
        let spaced = PrintBlock::heading_section(
            1,
            vec![TextRun::plain("Hi")],
            BreakHint::None,
            Some("h1".into()),
            HeadingSection {
                body_size: Some(14),
                leading_milli: Some(1150),
                space_before_pt: Some(12),
                space_after_pt: None,
            },
        );
        let value = serde_json::to_value(&spaced).expect("serialize");
        assert_eq!(value["leading_milli"], 1150);
        assert_eq!(value["space_before_pt"], 12);
        assert!(value.get("space_after_pt").is_none());
        let parsed: PrintBlock = serde_json::from_value(value).expect("parse");
        assert_eq!(parsed, spaced);

        let sized =
            PrintBlock::heading_sized(1, vec![TextRun::plain("Hi")], BreakHint::None, Some(14));
        let old = serde_json::to_value(&sized).expect("serialize");
        assert!(old.get("leading_milli").is_none());
        assert!(old.get("space_before_pt").is_none());
        assert!(old.get("space_after_pt").is_none());
        let parsed: PrintBlock = serde_json::from_value(old).expect("parse");
        assert_eq!(parsed, sized);
    }

    /// THI-818: two paragraphs with different overrides inside one section do not leak.
    #[test]
    fn paragraph_spacing_overrides_section_without_leaking() {
        let (segments, metrics) = lay(vec![
            heading(1, "Section", None, Some(1500), Some(10), Some(6)),
            PrintBlock::paragraph(vec![TextRun::plain("First.")]).with_spacing(BlockSpacing {
                leading_milli: Some(2000),
                space_before_pt: Some(18),
                space_after_pt: Some(2),
            }),
            PrintBlock::paragraph(vec![TextRun::plain("Second.")]).with_spacing(BlockSpacing {
                leading_milli: Some(1100),
                space_before_pt: None,
                space_after_pt: Some(0),
            }),
            PrintBlock::paragraph(vec![TextRun::plain("Third.")]),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 3);
        // First overrides all three.
        assert_close(edges[0].0, 18.0, "first before");
        assert_close(edges[0].1, metrics.body_size * 2.0, "first leading");
        assert_close(edges[0].2, 2.0, "first after");
        // Second overrides leading + after (0 suppresses gap); before falls back to section (10).
        assert_close(edges[1].0, 10.0, "second before inherits section");
        assert_close(edges[1].1, metrics.body_size * 1.1, "second leading");
        // Third pushes its own before-gap (10), so line immediately after second is that gap (10),
        // not a leaked after-gap from first or section.
        assert_close(
            edges[1].2,
            10.0,
            "second after suppressed; next is third before",
        );
        // Third returns cleanly to section spacing.
        assert_close(edges[2].0, 10.0, "third before inherits section");
        assert_close(
            edges[2].1,
            metrics.body_size * 1.5,
            "third leading inherits section",
        );
        assert_close(edges[2].2, 6.0, "third after inherits section");
    }

    /// THI-818: two paragraphs with different overrides and no heading do not leak.
    #[test]
    fn paragraph_spacing_without_heading_overrides_pack_without_leaking() {
        let (segments, metrics) = lay(vec![
            PrintBlock::paragraph(vec![TextRun::plain("Tight.")]).with_spacing(BlockSpacing {
                leading_milli: Some(1000),
                space_before_pt: Some(0),
                space_after_pt: Some(0),
            }),
            PrintBlock::paragraph(vec![TextRun::plain("Loose.")]).with_spacing(BlockSpacing {
                leading_milli: Some(1800),
                space_before_pt: Some(14),
                space_after_pt: Some(22),
            }),
            PrintBlock::paragraph(vec![TextRun::plain("Default.")]),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 3);
        // Tight has no before gap; the line after it is Loose's before gap (14),
        // confirming Tight's after-gap was suppressed.
        assert_close(edges[0].0, 0.0, "tight before suppressed");
        assert_close(edges[0].1, metrics.body_size * 1.0, "tight leading");
        assert_close(edges[0].2, 14.0, "tight after suppressed");
        assert_close(edges[1].0, 14.0, "loose before");
        assert_close(edges[1].1, metrics.body_size * 1.8, "loose leading");
        assert_close(edges[1].2, 22.0, "loose after");
        // Default falls back to pack defaults (print@0: gap_before 0, gap_after 10, body_leading).
        assert_close(
            edges[2].0,
            22.0,
            "default before is pack (0), sees loose after",
        );
        assert_close(edges[2].1, metrics.body_leading, "default leading is pack");
        assert_close(edges[2].2, 10.0, "default after is pack");
    }

    /// THI-818: quote, list (including nested), and callout honor per-block spacing without leaking.
    #[test]
    fn quote_list_and_callout_per_block_spacing() {
        let nested_list = PrintBlock::List {
            ordered: false,
            items: vec![ListItem {
                runs: vec![TextRun::plain("Child")],
                children: Vec::new(),
            }],
            indent: 0,
            text_align: None,
            leading_milli: None,
            space_before_pt: None,
            space_after_pt: None,
        };
        let parent_list = PrintBlock::List {
            ordered: false,
            items: vec![ListItem {
                runs: vec![TextRun::plain("Parent")],
                children: vec![nested_list],
            }],
            indent: 0,
            text_align: None,
            leading_milli: None,
            space_before_pt: None,
            space_after_pt: None,
        }
        .with_spacing(BlockSpacing {
            leading_milli: Some(1900),
            space_before_pt: Some(9),
            space_after_pt: Some(15),
        });
        let (segments, metrics) = lay(vec![
            heading(1, "Sec", None, Some(1500), Some(5), Some(7)),
            PrintBlock::quote(vec![TextRun::plain("Q.")]).with_spacing(BlockSpacing {
                leading_milli: Some(1300),
                space_before_pt: Some(11),
                space_after_pt: Some(3),
            }),
            parent_list,
            PrintBlock::callout("note", vec![], vec![TextRun::plain("C.")]).with_spacing(
                BlockSpacing {
                    leading_milli: Some(1700),
                    space_before_pt: Some(13),
                    space_after_pt: Some(17),
                },
            ),
            PrintBlock::callout("note", vec![], vec![TextRun::plain("C2.")]),
            PrintBlock::paragraph(vec![TextRun::plain("After.")]),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        // Quote, Parent, Child, After (callouts are LaidItem::Callout, checked separately).
        assert_eq!(edges.len(), 4);
        assert_close(edges[0].0, 11.0, "quote before");
        assert_close(edges[0].1, metrics.body_size * 1.3, "quote leading");
        assert_close(edges[0].2, 3.0, "quote after");
        assert_close(edges[1].0, 9.0, "list before");
        assert_close(edges[1].1, metrics.body_size * 1.9, "list leading");
        assert_close(
            edges[2].1,
            metrics.body_size * 1.9,
            "nested list inherits list leading",
        );
        assert_close(edges[2].2, 15.0, "list after");
        assert_close(edges[3].0, 5.0, "after para restores section before");
        assert_close(
            edges[3].1,
            metrics.body_size * 1.5,
            "after para restores section leading",
        );
        assert_close(edges[3].2, 7.0, "after para restores section after");

        let callouts: Vec<&super::super::types::LaidCallout> = segments
            .iter()
            .flat_map(|(_, items)| items.iter())
            .filter_map(|item| match item {
                LaidItem::Callout(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(callouts.len(), 2);
        assert_close(
            callouts[0].lines[0].leading,
            metrics.body_size * 1.7,
            "callout leading",
        );
        assert_close(callouts[0].gap_after, 17.0, "callout after");
        // Second callout inherits section leading (1.5) and keeps pack gap_after (10), not section (7).
        assert_close(
            callouts[1].lines[0].leading,
            metrics.body_size * 1.5,
            "callout2 section leading",
        );
        assert_close(callouts[1].gap_after, 10.0, "callout2 pack after");
    }

    /// THI-818 / THI-813: `leading_milli` supports `u32` values above `u16::MAX` (e.g. 100_000).
    #[test]
    fn leading_milli_supports_u32_above_u16_max() {
        let (segments, metrics) = lay(vec![
            heading(1, "Wide", None, Some(100_000), None, None),
            PrintBlock::paragraph(vec![TextRun::plain("Section wide.")]),
            PrintBlock::paragraph(vec![TextRun::plain("Para wide.")]).with_spacing(BlockSpacing {
                leading_milli: Some(80_000),
                space_before_pt: None,
                space_after_pt: None,
            }),
        ]);
        let edges = body_edges(&probes(&segments), metrics.body_size);
        assert_eq!(edges.len(), 2);
        assert_close(edges[0].1, metrics.body_size * 100.0, "heading u32 leading");
        assert_close(
            edges[1].1,
            metrics.body_size * 80.0,
            "paragraph u32 leading",
        );
    }

    /// THI-818: per-block spacing fields round-trip in JSON and stay omitted when `None`.
    #[test]
    fn block_spacing_fields_round_trip_and_stay_optional() {
        let plain_blocks = vec![
            PrintBlock::paragraph(vec![TextRun::plain("p")]),
            PrintBlock::quote(vec![TextRun::plain("q")]),
            bullet("l"),
            PrintBlock::callout("note", vec![], vec![TextRun::plain("c")]),
        ];
        let spacing = BlockSpacing {
            leading_milli: Some(1250),
            space_before_pt: Some(4),
            space_after_pt: None,
        };
        for plain in plain_blocks {
            let old = serde_json::to_value(&plain).expect("serialize plain");
            assert!(old.get("leading_milli").is_none());
            assert!(old.get("space_before_pt").is_none());
            assert!(old.get("space_after_pt").is_none());
            assert_eq!(
                serde_json::from_value::<PrintBlock>(old).expect("parse"),
                plain
            );

            let spaced = plain.with_spacing(spacing);
            let value = serde_json::to_value(&spaced).expect("serialize spaced");
            assert_eq!(value["leading_milli"], 1250);
            assert_eq!(value["space_before_pt"], 4);
            assert!(value.get("space_after_pt").is_none());
            assert_eq!(
                serde_json::from_value::<PrintBlock>(value).expect("parse"),
                spaced
            );
        }
    }
}
