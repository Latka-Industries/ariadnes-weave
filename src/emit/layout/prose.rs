//! Heading, quote, code, and list layout.

use crate::error::WeaveError;
use crate::font::{FaceId, FaceRef};
use crate::ir::{BreakHint, InlineStyle, PrintBlock, TextRun};
use crate::knobs::TextAlign;
use crate::profile;

use super::super::types::{
    FaceMode, ForcedBreak, LaidCallout, LaidColumns, LaidItem, LaidLine, LaidSpan, LayoutSegment,
    PaintCategory, RunLayout, ShapeSpans, shape_and_record_spans, text_column,
};
use super::LayoutCtx;
use super::block_name;
use super::runs::{
    body_layout, measure_runs_natural_width, push_styled_runs, resolve_run_face, with_knob_italic,
};
use super::segment_has_content;

pub(super) fn layout_heading(
    level: u8,
    runs: &[TextRun],
    break_before: BreakHint,
    dest_id: Option<&str>,
    ctx: &mut LayoutCtx,
    segments: &mut Vec<LayoutSegment>,
) -> Result<(), WeaveError> {
    // Profile H1 break (manuscript@0) and/or explicit Page / PageAlways.
    let profile_h1_break = ctx.metrics.force_h1_page_break && level == 1;
    if (profile_h1_break || break_before.forces_page_break()) && segment_has_content(segments) {
        segments.push((ForcedBreak::Always, Vec::new()));
    }
    let font_size = ctx
        .knobs
        .prose
        .heading
        .size_pt
        .for_level(level)
        .unwrap_or_else(|| profile::heading_size(level, ctx.metrics));
    let heading_align = ctx
        .knobs
        .prose
        .heading
        .text_align
        .unwrap_or(TextAlign::Left);
    let glue = matches!(break_before, BreakHint::KeepWithNext) || level <= 2;
    let seg = segments.last_mut().expect("segment");
    let start = seg.1.len();
    push_styled_runs(
        &mut seg.1,
        runs,
        ctx,
        RunLayout {
            font_size,
            leading: font_size * ctx.knobs.prose.heading.leading_factor,
            gap_after: ctx.knobs.prose.heading.gap_after,
            glue_last_content: glue,
            mode: FaceMode::Heading,
            indent: ctx.knobs.prose.body.gutter(),
            max_width: None,
            paint: PaintCategory::Heading,
            hard_break_overflow: true,
            text_align: heading_align,
        },
    )?;
    // Tag the first content line so pagination can map dest → page, and so
    // page chrome can expand `{heading}` (H1/H2 only; THI-409).
    let chrome = (level <= 2).then(|| {
        let t: String = runs.iter().map(|r| r.text.as_str()).collect();
        t.trim().to_string()
    });
    let chrome = chrome.filter(|t| !t.is_empty());
    for item in &mut seg.1[start..] {
        if let LaidItem::Text(line) = item
            && !line.is_gap()
        {
            if let Some(id) = dest_id {
                line.dest_id = Some(id.to_owned());
            }
            line.chrome_heading = chrome;
            break;
        }
    }
    Ok(())
}

/// TOC line: nested title + optional dotted leaders; page digits flush-right.
///
/// Nesting uses list `indent_per_depth` (not `[indent].step`, often `0`) on the
/// **title** only. The page column stays on the content right edge for every
/// level (classic TOC).
pub(super) struct TocEntryParts<'a> {
    pub title: &'a [TextRun],
    pub page_label: Option<&'a str>,
    pub dest_id: Option<&'a str>,
    pub indent: u32,
    pub leaders: bool,
}

pub(super) fn push_toc_entry(
    out: &mut Vec<LaidItem>,
    parts: &TocEntryParts<'_>,
    ctx: &mut LayoutCtx,
) -> Result<(), WeaveError> {
    let nest_step = ctx.knobs.prose.list.indent_per_depth.max(12.0);
    #[allow(clippy::cast_precision_loss)]
    let nest = nest_step * parts.indent as f32;
    let leading = ctx.metrics.body_leading;
    let content_w = ctx.metrics.content_width();
    let font_size = ctx.metrics.body_size;
    let fill = ctx.knobs.prose.text_fill_rgb01();
    let col_gap = 6.0_f32;
    let mut shape = TocShape {
        ctx,
        face: FaceRef::Bundled(FaceId::SansRegular),
        font_size,
        fill,
    };

    let (title_spans, title_w) = shape.shape_title(parts.title, parts.dest_id)?;
    let (page_spans, page_slot) = shape.shape_page_column(parts.page_label, parts.dest_id)?;

    let left_w = if page_slot > 0.0 {
        (content_w - col_gap - page_slot).max(shape.ctx.knobs.prose.wrap.min_width)
    } else {
        content_w
    };
    let title_measure = (left_w - nest).max(shape.ctx.knobs.prose.wrap.min_width);
    let left_spans = shape.extend_leaders(title_spans, title_w, title_measure, parts.leaders)?;

    let left_line = LaidLine {
        spans: left_spans,
        leading,
        glue_after: false,
        indent: nest,
        measure: title_measure,
        text_align: TextAlign::Left,
        dest_id: None,
        chrome_heading: None,
        line_no: None,
        gutter_spans: Vec::new(),
    };

    if page_slot <= 0.0 {
        out.push(LaidItem::Text(left_line));
        out.push(LaidItem::Text(LaidLine::gap(
            shape.ctx.knobs.prose.paragraph.gap_after,
        )));
        return Ok(());
    }

    let right_line = LaidLine {
        spans: page_spans,
        leading,
        glue_after: false,
        indent: 0.0,
        measure: page_slot,
        text_align: TextAlign::Right,
        dest_id: None,
        chrome_heading: None,
        line_no: None,
        gutter_spans: Vec::new(),
    };

    out.push(LaidItem::Columns(LaidColumns {
        columns: vec![
            vec![LaidItem::Text(left_line)],
            vec![LaidItem::Text(right_line)],
        ],
        col_widths: vec![left_w, page_slot],
        gap: col_gap,
        gap_after: shape.ctx.knobs.prose.paragraph.gap_after,
        indent: 0.0,
    }));
    Ok(())
}

struct TocShape<'a, 'ctx> {
    ctx: &'a mut LayoutCtx<'ctx>,
    face: FaceRef,
    font_size: f32,
    fill: [f32; 3],
}

impl TocShape<'_, '_> {
    fn shape_title(
        &mut self,
        title: &[TextRun],
        link_dest: Option<&str>,
    ) -> Result<(Vec<LaidSpan>, f32), WeaveError> {
        let mut title_spans: Vec<LaidSpan> = Vec::new();
        let mut title_w = 0.0_f32;
        for run in title {
            let run_face = resolve_run_face(
                run,
                self.ctx.metrics,
                FaceMode::Body,
                self.ctx.fonts,
                self.ctx.knobs,
                PaintCategory::Text,
            )?;
            let (run_spans, w) = shape_and_record_spans(ShapeSpans {
                fonts: self.ctx.fonts,
                face: run_face,
                text: &run.text,
                font_size: self.font_size,
                glyph_sets: self.ctx.glyph_sets,
                fill: self.fill,
                underline: false,
                link_uri: None,
                link_dest,
                baseline_shift: 0.0,
                note_id: None,
            })?;
            title_spans.extend(run_spans);
            title_w += w;
        }
        Ok((title_spans, title_w))
    }

    /// Page label spans + fixed column width (≥ two digits), or empty / 0 when none.
    fn shape_page_column(
        &mut self,
        page_label: Option<&str>,
        dest_id: Option<&str>,
    ) -> Result<(Vec<LaidSpan>, f32), WeaveError> {
        // Known label, or "0" placeholder when dest will resolve after a layout pass.
        let page_text = page_label
            .map(str::to_owned)
            .or_else(|| dest_id.map(|_| "0".into()))
            .unwrap_or_default();
        if page_text.is_empty() {
            return Ok((Vec::new(), 0.0));
        }
        let (page_spans, page_w) = shape_and_record_spans(ShapeSpans {
            fonts: self.ctx.fonts,
            face: self.face,
            text: &page_text,
            font_size: self.font_size,
            glyph_sets: self.ctx.glyph_sets,
            fill: self.fill,
            underline: false,
            link_uri: None,
            link_dest: dest_id,
            baseline_shift: 0.0,
            note_id: None,
        })?;
        let (_, two_w) = shape_and_record_spans(ShapeSpans {
            fonts: self.ctx.fonts,
            face: self.face,
            text: "88",
            font_size: self.font_size,
            glyph_sets: self.ctx.glyph_sets,
            fill: self.fill,
            underline: false,
            link_uri: None,
            link_dest: None,
            baseline_shift: 0.0,
            note_id: None,
        })?;
        Ok((page_spans, page_w.max(two_w)))
    }

    fn extend_leaders(
        &mut self,
        mut left_spans: Vec<LaidSpan>,
        title_w: f32,
        title_measure: f32,
        leaders: bool,
    ) -> Result<Vec<LaidSpan>, WeaveError> {
        let gap = (title_measure - title_w).max(0.0);
        if gap <= 0.0 {
            return Ok(left_spans);
        }
        let fill_char = if leaders { "." } else { " " };
        let (unit_spans, unit_w) = shape_and_record_spans(ShapeSpans {
            fonts: self.ctx.fonts,
            face: self.face,
            text: fill_char,
            font_size: self.font_size,
            glyph_sets: self.ctx.glyph_sets,
            fill: self.fill,
            underline: false,
            link_uri: None,
            link_dest: None,
            baseline_shift: 0.0,
            note_id: None,
        })?;
        if unit_w > 0.0 {
            let n = (gap / unit_w).floor() as usize;
            for _ in 0..n {
                left_spans.extend(unit_spans.iter().cloned());
            }
        }
        Ok(left_spans)
    }
}

pub(super) fn layout_quote(
    runs: &[TextRun],
    text_align: TextAlign,
    gap_before: f32,
    gap_after: f32,
    ctx: &mut LayoutCtx,
    segments: &mut [LayoutSegment],
) -> Result<(), WeaveError> {
    let seg = segments.last_mut().expect("segment");
    if gap_before > 0.0 {
        seg.1.push(LaidItem::Text(LaidLine::gap(gap_before)));
    }
    let body = with_knob_italic(runs, ctx.knobs.prose.quote.italic);
    let quoted: Vec<_> = std::iter::once(emphasized_quote_mark())
        .chain(body)
        .chain(std::iter::once(emphasized_quote_mark()))
        .collect();
    let mut layout = body_layout(
        ctx.metrics,
        ctx.knobs,
        ctx.knobs.prose.quote.indent,
        PaintCategory::Quote,
        text_align,
    );
    layout.gap_after = gap_after;
    push_styled_runs(&mut seg.1, &quoted, ctx, layout)
}

/// Titled band: left rule + strong title + body (THI-412 / THI-414).
///
/// `callout_kind` is IR-only; paint is one band for every kind.
pub(super) fn layout_callout(
    title: &[TextRun],
    body: &[TextRun],
    ctx: &mut LayoutCtx,
    segments: &mut [LayoutSegment],
) -> Result<(), WeaveError> {
    if title.is_empty() && body.is_empty() {
        return Ok(());
    }
    let gutter = ctx.knobs.prose.body.gutter();
    let band_indent = ctx.knobs.prose.callout.indent + gutter;
    let rule_w = ctx.knobs.prose.callout.rule_thickness;
    let rule_gap = ctx.knobs.prose.callout.rule_gap;
    let text_indent = band_indent + rule_w + rule_gap;
    let title_gap = ctx.knobs.prose.callout.title_gap;
    let gap_after = ctx.knobs.prose.paragraph.gap_after;

    let mut lines: Vec<LaidLine> = Vec::new();
    if !title.is_empty() {
        let strong: Vec<TextRun> = title
            .iter()
            .cloned()
            .map(|mut r| {
                r.style.strong = true;
                r
            })
            .collect();
        let mut items = Vec::new();
        push_styled_runs(
            &mut items,
            &strong,
            ctx,
            RunLayout {
                font_size: ctx.metrics.body_size,
                leading: ctx.metrics.body_leading,
                gap_after: 0.0,
                glue_last_content: false,
                mode: FaceMode::Body,
                indent: text_indent,
                max_width: None,
                paint: PaintCategory::Text,
                hard_break_overflow: true,
                text_align: TextAlign::Left,
            },
        )?;
        take_text_lines(&mut items, &mut lines);
        if !body.is_empty() && title_gap > 0.0 {
            lines.push(LaidLine::gap(title_gap));
        }
    }
    if !body.is_empty() {
        let mut items = Vec::new();
        push_styled_runs(
            &mut items,
            body,
            ctx,
            RunLayout {
                font_size: ctx.metrics.body_size,
                leading: ctx.metrics.body_leading,
                gap_after: 0.0,
                glue_last_content: false,
                mode: FaceMode::Body,
                indent: text_indent,
                max_width: None,
                paint: PaintCategory::Text,
                hard_break_overflow: true,
                text_align: TextAlign::Left,
            },
        )?;
        take_text_lines(&mut items, &mut lines);
    }
    let seg = segments.last_mut().expect("segment");
    seg.1.push(LaidItem::Callout(LaidCallout {
        lines,
        gap_after,
        indent: band_indent,
        rule_thickness: rule_w,
    }));
    Ok(())
}

fn take_text_lines(items: &mut Vec<LaidItem>, lines: &mut Vec<LaidLine>) {
    for item in std::mem::take(items) {
        if let LaidItem::Text(line) = item
            && !line.is_gap()
        {
            lines.push(line);
        }
    }
}

fn emphasized_quote_mark() -> TextRun {
    TextRun {
        text: "\"".into(),
        style: InlineStyle {
            emphasis: true,
            ..InlineStyle::default()
        },
        face: None,
        size_milli_pt: None,
        link_uri: None,
        note_id: None,
    }
}

pub(super) fn layout_code(
    text: &str,
    ctx: &mut LayoutCtx,
    segments: &mut [LayoutSegment],
) -> Result<(), WeaveError> {
    let seg = segments.last_mut().expect("segment");
    let font_size = ctx.metrics.code_size;
    let leading = font_size * ctx.knobs.prose.code.leading_factor;
    for line in text.lines() {
        let mut laid = LaidLine::shaped(
            ctx.fonts,
            FaceRef::Bundled(FaceId::MonoRegular),
            line,
            font_size,
            leading,
            ctx.glyph_sets,
            ctx.knobs.prose.code_fill_rgb01(),
        )?;
        laid.indent = ctx.knobs.prose.body.gutter();
        seg.1.push(LaidItem::Text(laid));
    }
    seg.1.push(LaidItem::Text(LaidLine::gap(
        ctx.knobs.prose.code.gap_after,
    )));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_list_lines(
    out: &mut Vec<LaidItem>,
    ordered: bool,
    items: &[crate::ir::ListItem],
    band_indent: u32,
    depth: usize,
    text_align: TextAlign,
    gap_after: f32,
    section_leading: Option<f32>,
    ctx: &mut LayoutCtx,
) -> Result<(), WeaveError> {
    for (i, item) in items.iter().enumerate() {
        push_one_list_item(
            out,
            ListPlace {
                ordered,
                item,
                index: i,
                band_indent,
                depth,
                text_align,
                section_leading,
            },
            ctx,
        )?;
    }
    // Only top-level lists trail into the next CV entry; nested trailers
    // were stacking a fat gap after every sub-bullet group.
    if depth == 0 && gap_after > 0.0 {
        out.push(LaidItem::Text(LaidLine::gap(gap_after)));
    }
    Ok(())
}

struct ListPlace<'a> {
    ordered: bool,
    item: &'a crate::ir::ListItem,
    index: usize,
    band_indent: u32,
    depth: usize,
    text_align: TextAlign,
    section_leading: Option<f32>,
}

fn push_one_list_item(
    out: &mut Vec<LaidItem>,
    place: ListPlace<'_>,
    ctx: &mut LayoutCtx,
) -> Result<(), WeaveError> {
    let ListPlace {
        ordered,
        item,
        index,
        band_indent,
        depth,
        text_align,
        section_leading,
    } = place;
    let marker = shape_list_marker(ordered, index, band_indent, depth, section_leading, ctx)?;
    let gutter = ctx.knobs.prose.list.end_gutter.max(0.0);
    let max_width = (ctx.metrics.content_width() - marker.body_indent - gutter)
        .max(ctx.knobs.prose.wrap.min_width);

    let start = out.len();
    let marker_run = TextRun::plain(marker.text.clone());
    let body_runs = if item.runs.is_empty() {
        // Marker-only item (rare): still emit the bullet on the first line.
        std::slice::from_ref(&marker_run)
    } else {
        item.runs.as_slice()
    };
    push_styled_runs(
        out,
        body_runs,
        ctx,
        RunLayout {
            font_size: marker.font_size,
            leading: marker.leading,
            gap_after: 0.0,
            glue_last_content: false,
            mode: FaceMode::Body,
            indent: marker.body_indent,
            max_width: Some(max_width),
            paint: PaintCategory::Text,
            hard_break_overflow: true,
            text_align,
        },
    )?;
    prepend_list_marker(
        out,
        start,
        item,
        marker.spans,
        marker.base_indent,
        marker.width,
        max_width,
    );
    push_nested_list_children(
        out,
        item,
        band_indent,
        depth,
        text_align,
        section_leading,
        ctx,
    )
}

struct ListMarkerGeom {
    text: String,
    spans: Vec<LaidSpan>,
    width: f32,
    font_size: f32,
    leading: f32,
    base_indent: f32,
    body_indent: f32,
}

fn shape_list_marker(
    ordered: bool,
    index: usize,
    band_indent: u32,
    depth: usize,
    section_leading: Option<f32>,
    ctx: &mut LayoutCtx,
) -> Result<ListMarkerGeom, WeaveError> {
    let text = if ordered {
        format!("{}. ", index + 1)
    } else {
        "• ".into()
    };
    #[allow(clippy::cast_precision_loss)]
    let nest = ctx.knobs.prose.list.indent_per_depth * depth as f32;
    let base_indent = ctx.knobs.prose.indent.pts(band_indent) + nest;
    let font_size = ctx.metrics.body_size;
    let leading = section_leading.unwrap_or(if ctx.metrics.dense_headings {
        ctx.metrics.body_leading
    } else {
        font_size * ctx.knobs.prose.list.item_leading_factor
    });
    let marker_run = TextRun::plain(text.clone());
    let face = resolve_run_face(
        &marker_run,
        ctx.metrics,
        FaceMode::Body,
        ctx.fonts,
        ctx.knobs,
        PaintCategory::Text,
    )?;
    let (fill, underline) = ctx
        .knobs
        .prose
        .run_paint_rgb01(false, PaintCategory::Text, false);
    let (spans, width) = shape_and_record_spans(ShapeSpans {
        fonts: ctx.fonts,
        face,
        text: &text,
        font_size,
        glyph_sets: ctx.glyph_sets,
        fill,
        underline,
        link_uri: None,
        link_dest: None,
        baseline_shift: 0.0,
        note_id: None,
    })?;
    Ok(ListMarkerGeom {
        text,
        spans,
        width,
        font_size,
        leading,
        base_indent,
        body_indent: base_indent + width,
    })
}

fn push_nested_list_children(
    out: &mut Vec<LaidItem>,
    item: &crate::ir::ListItem,
    band_indent: u32,
    depth: usize,
    text_align: TextAlign,
    section_leading: Option<f32>,
    ctx: &mut LayoutCtx,
) -> Result<(), WeaveError> {
    for child in &item.children {
        match child {
            PrintBlock::List {
                ordered: child_ordered,
                items: child_items,
                indent: child_indent,
                text_align: child_align,
            } => {
                let band = if *child_indent > 0 {
                    *child_indent
                } else {
                    band_indent
                };
                push_list_lines(
                    out,
                    *child_ordered,
                    child_items,
                    band,
                    depth + 1,
                    child_align.unwrap_or(text_align),
                    0.0,
                    section_leading,
                    ctx,
                )?;
            }
            other => return Err(WeaveError::UnsupportedBlock(block_name(other))),
        }
    }
    Ok(())
}

fn prepend_list_marker(
    out: &mut [LaidItem],
    start: usize,
    item: &crate::ir::ListItem,
    marker_spans: Vec<LaidSpan>,
    base_indent: f32,
    marker_w: f32,
    max_width: f32,
) {
    // Hanging indent: marker on first line at `base_indent`; wraps stay under text
    // at `base_indent + marker_w` (already set via RunLayout.indent).
    if !item.runs.is_empty()
        && let Some(line) = out[start..].iter_mut().find_map(|laid| match laid {
            LaidItem::Text(line) if !line.is_gap() => Some(line),
            _ => None,
        })
    {
        line.spans.splice(0..0, marker_spans);
        line.indent = base_indent;
        line.measure = max_width + marker_w;
    } else if item.runs.is_empty()
        && let Some(LaidItem::Text(line)) = out.get_mut(start)
    {
        line.indent = base_indent;
    }
}

/// N-pane meta row: last pane natural-width flush-end; earlier panes share leftover.
pub(super) fn push_row(
    out: &mut Vec<LaidItem>,
    panes: &[Vec<TextRun>],
    indent_level: u32,
    ctx: &mut LayoutCtx,
) -> Result<(), WeaveError> {
    if panes.is_empty() {
        return Ok(());
    }
    let gap_after = row_gap_after(ctx);
    let geom = RowGeom {
        measure: ctx.metrics.content_width(),
        body: ctx.metrics.body_size,
        leading: ctx.metrics.body_leading,
        min_w: ctx.knobs.prose.wrap.min_width,
        gap: 6.0,
        row_indent: ctx.knobs.prose.indent.pts(indent_level),
        gap_after,
    };

    if panes.len() == 1 {
        return push_single_pane_row(out, &panes[0], ctx, &geom);
    }

    let laid = layout_row_columns(panes, ctx, &geom)?;
    if laid.columns.iter().all(Vec::is_empty) {
        return Ok(());
    }

    let flex_n = panes.len() - 1;
    // Flush-right only (all leading panes empty).
    if laid.columns[..flex_n].iter().all(Vec::is_empty) {
        let mut columns = laid.columns;
        push_flush_right_lines(
            out,
            columns.pop().unwrap_or_default(),
            geom.measure,
            geom.gap_after,
        );
        return Ok(());
    }

    let LaidRowColumns {
        mut columns,
        mut col_widths,
        last_w,
    } = laid;
    // Leading panes only (empty last): drop the empty trailing column.
    if columns[panes.len() - 1].is_empty() && last_w == 0.0 {
        columns.pop();
        col_widths.pop();
        if columns.len() == 1 {
            push_indented_lines(
                out,
                columns.pop().unwrap_or_default(),
                geom.row_indent,
                geom.gap_after,
            );
            return Ok(());
        }
    }

    out.push(LaidItem::Columns(LaidColumns {
        columns: columns.into_iter().map(text_column).collect(),
        col_widths,
        gap: geom.gap,
        gap_after: geom.gap_after,
        indent: geom.row_indent,
    }));
    Ok(())
}

struct RowGeom {
    measure: f32,
    body: f32,
    leading: f32,
    min_w: f32,
    gap: f32,
    row_indent: f32,
    gap_after: f32,
}

struct LaidRowColumns {
    columns: Vec<Vec<LaidLine>>,
    col_widths: Vec<f32>,
    last_w: f32,
}

/// Dense CV rows stay on the baseline grid; entry separation is the list trailer.
fn row_gap_after(ctx: &LayoutCtx) -> f32 {
    if ctx.metrics.dense_headings {
        0.5
    } else {
        (ctx.knobs.prose.paragraph.gap_after * 0.5).max(2.0)
    }
}

fn push_single_pane_row(
    out: &mut Vec<LaidItem>,
    pane: &[TextRun],
    ctx: &mut LayoutCtx,
    geom: &RowGeom,
) -> Result<(), WeaveError> {
    let mut items = Vec::new();
    if !pane.is_empty() {
        let max_w = (geom.measure - geom.row_indent).max(geom.min_w);
        push_styled_runs(
            &mut items,
            pane,
            ctx,
            row_pane_layout(geom.body, geom.leading, geom.row_indent, max_w),
        )?;
    }
    push_indented_lines(
        out,
        take_content_lines(items),
        geom.row_indent,
        geom.gap_after,
    );
    Ok(())
}

fn layout_row_columns(
    panes: &[Vec<TextRun>],
    ctx: &mut LayoutCtx,
    geom: &RowGeom,
) -> Result<LaidRowColumns, WeaveError> {
    let n = panes.len();
    let last = panes[n - 1].as_slice();
    let last_w = if last.is_empty() {
        0.0
    } else {
        // Slack so italic loc/dates don't soft-wrap from float rounding.
        measure_runs_natural_width(last, ctx, geom.body)? + 3.0
    };
    let flex_n = n - 1;
    // Pane counts are tiny; f32 is exact for these values.
    #[allow(clippy::cast_precision_loss)]
    let flex_n_f = flex_n as f32;
    let gaps_w = geom.gap * flex_n_f;
    let flex_budget = (geom.measure - geom.row_indent - last_w - gaps_w).max(geom.min_w * flex_n_f);
    let each_flex = flex_budget / flex_n_f;

    let mut col_widths = Vec::with_capacity(n);
    let mut columns = Vec::with_capacity(n);
    for (i, pane) in panes.iter().enumerate() {
        let is_last = i + 1 == n;
        let col_w = if is_last {
            if pane.is_empty() {
                0.0
            } else {
                last_w.max(geom.min_w)
            }
        } else {
            each_flex.max(geom.min_w)
        };
        let mut items = Vec::new();
        if !pane.is_empty() {
            // Column band indent is on LaidColumns; per-line indent stays 0.
            push_styled_runs(
                &mut items,
                pane,
                ctx,
                row_pane_layout(geom.body, geom.leading, 0.0, col_w.max(geom.min_w)),
            )?;
        }
        col_widths.push(col_w);
        columns.push(take_content_lines(items));
    }
    Ok(LaidRowColumns {
        columns,
        col_widths,
        last_w,
    })
}

fn push_indented_lines(out: &mut Vec<LaidItem>, lines: Vec<LaidLine>, indent: f32, gap_after: f32) {
    for mut line in lines {
        line.indent = indent;
        out.push(LaidItem::Text(line));
    }
    out.push(LaidItem::Text(LaidLine::gap(gap_after)));
}

fn push_flush_right_lines(
    out: &mut Vec<LaidItem>,
    lines: Vec<LaidLine>,
    measure: f32,
    gap_after: f32,
) {
    for mut line in lines {
        line.indent = (measure - line.width()).max(0.0);
        out.push(LaidItem::Text(line));
    }
    out.push(LaidItem::Text(LaidLine::gap(gap_after)));
}

fn take_content_lines(items: Vec<LaidItem>) -> Vec<LaidLine> {
    items
        .into_iter()
        .filter_map(|item| match item {
            LaidItem::Text(line) if !line.is_gap() => Some(line),
            _ => None,
        })
        .collect()
}

fn row_pane_layout(font_size: f32, leading: f32, indent: f32, max_width: f32) -> RunLayout {
    RunLayout {
        font_size,
        leading,
        gap_after: 0.0,
        glue_last_content: false,
        mode: FaceMode::Body,
        indent,
        max_width: Some(max_width),
        paint: PaintCategory::Text,
        hard_break_overflow: true,
        text_align: TextAlign::Left,
    }
}
