//! Lower a parsed stylesheet onto profile metrics and layout knobs.

use super::model::{
    CssElement, CssElementStyle, CssFontFamily, CssFontSize, CssLineHeight, CssStylesheet,
    CssWarning,
};
use crate::knobs::{DocumentSetupKnobs, LayoutKnobs, TextAlign};
use crate::profile::{self, ProfileMetrics};

impl CssStylesheet {
    /// Write this stylesheet onto resolved metrics and layout knobs.
    ///
    /// `@page` margins win over `body` margins on the same side. `p` font-size
    /// and line-height override `body` for the single document body size.
    /// Heading levels share one gap, leading, and alignment; when they disagree,
    /// the highest level that set the property wins and a warning is recorded.
    ///
    /// Call this after `[page.setup]` if TOML should be the base and CSS the overlay.
    pub fn apply(&mut self, metrics: &mut ProfileMetrics, knobs: &mut LayoutKnobs) {
        let elements = self.elements.clone();
        let page = self.page.clone();
        let mut warnings = Vec::new();
        let body = elements.get(&CssElement::Body);
        let paragraph = elements.get(&CssElement::Paragraph);

        // Start from pack `[page.setup]` so keys CSS does not mention survive,
        // and write the merge back. `emit_pdf_with` re-resolves metrics from
        // that table; page size and margins have to live there, not only on
        // the `metrics` argument.
        let mut setup = knobs.page.setup.clone();
        if page.size.is_some() {
            setup.page_size = page.size;
        }
        if let Some(v) = prefer(page.margin_top, body.and_then(|s| s.margin.top)) {
            setup.margin_top = Some(v);
        }
        if let Some(v) = prefer(page.margin_right, body.and_then(|s| s.margin.right)) {
            setup.margin_right = Some(v);
        }
        if let Some(v) = prefer(page.margin_bottom, body.and_then(|s| s.margin.bottom)) {
            setup.margin_bottom = Some(v);
        }
        if let Some(v) = prefer(page.margin_left, body.and_then(|s| s.margin.left)) {
            setup.margin_left = Some(v);
        }
        note_page_wins(&page, body, &mut warnings);

        if let Some(style) = body {
            apply_body_type(style, metrics, knobs, &mut setup, &mut warnings);
        }
        if let Some(style) = paragraph {
            apply_paragraph(style, metrics, knobs, &mut setup, &mut warnings);
        }
        knobs.page.setup = setup.clone();
        setup.apply_to(metrics);
        setup.apply_prose(&mut knobs.prose);

        apply_headings(&elements, metrics, knobs, &mut warnings);
        if let Some(style) = elements.get(&CssElement::Blockquote) {
            apply_blockquote(style, knobs);
        }
        if let Some(style) = elements.get(&CssElement::Code) {
            apply_code(style, metrics, knobs, &mut warnings);
        }
        if let Some(style) = elements.get(&CssElement::Table) {
            apply_table(style, knobs, &mut warnings);
        }
        self.warnings.append(&mut warnings);
    }
}

fn prefer(page: Option<f32>, body: Option<f32>) -> Option<f32> {
    page.or(body)
}

fn note_page_wins(
    page: &super::model::CssPage,
    body: Option<&CssElementStyle>,
    warnings: &mut Vec<CssWarning>,
) {
    let Some(body) = body else {
        return;
    };
    let pairs = [
        ("top", page.margin_top, body.margin.top),
        ("right", page.margin_right, body.margin.right),
        ("bottom", page.margin_bottom, body.margin.bottom),
        ("left", page.margin_left, body.margin.left),
    ];
    for (side, page_side, body_side) in pairs {
        if page_side.is_some() && body_side.is_some() {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: format!(
                    "`body` margin-{side} is ignored because @page margin-{side} is set"
                ),
            });
        }
    }
}

fn apply_body_type(
    style: &CssElementStyle,
    metrics: &mut ProfileMetrics,
    knobs: &mut LayoutKnobs,
    setup: &mut DocumentSetupKnobs,
    warnings: &mut Vec<CssWarning>,
) {
    if let Some(size) = style.font_size {
        setup.body_pt = Some(resolve_font_size(size, metrics.body_size));
    }
    if let Some(lh) = style.line_height {
        let size = setup.body_pt.unwrap_or(metrics.body_size);
        setup.leading_factor = Some(resolve_line_height(lh, size));
    }
    if let Some(color) = style.color {
        knobs.prose.text.color = Some(color);
    }
    if let Some(bg) = style.background {
        knobs.page.chrome.background = Some(bg);
    }
    if let Some(align) = style.text_align {
        knobs.prose.paragraph.text_align = align;
    }
    apply_family(
        style.font_family.as_ref(),
        FamilySlot::Body,
        metrics,
        knobs,
        warnings,
    );
}

fn apply_paragraph(
    style: &CssElementStyle,
    metrics: &mut ProfileMetrics,
    knobs: &mut LayoutKnobs,
    setup: &mut DocumentSetupKnobs,
    warnings: &mut Vec<CssWarning>,
) {
    if let Some(top) = style.margin.top {
        setup.space_before = Some(top);
    }
    if let Some(bottom) = style.margin.bottom {
        setup.space_after = Some(bottom);
    }
    if let Some(left) = style.margin.left {
        knobs.prose.paragraph.pad_start = left;
    }
    if let Some(align) = style.text_align {
        knobs.prose.paragraph.text_align = align;
    }
    if let Some(color) = style.color {
        knobs.prose.text.color = Some(color);
    }
    if let Some(size) = style.font_size {
        if setup.body_pt.is_some() {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: "`p` font-size overrides `body` font-size (weave has one body size)"
                    .into(),
            });
        }
        let base = setup.body_pt.unwrap_or(metrics.body_size);
        setup.body_pt = Some(resolve_font_size(size, base));
    }
    if let Some(lh) = style.line_height {
        let size = setup.body_pt.unwrap_or(metrics.body_size);
        setup.leading_factor = Some(resolve_line_height(lh, size));
    }
    apply_family(
        style.font_family.as_ref(),
        FamilySlot::Text,
        metrics,
        knobs,
        warnings,
    );
}

fn apply_headings(
    elements: &std::collections::BTreeMap<CssElement, CssElementStyle>,
    metrics: &mut ProfileMetrics,
    knobs: &mut LayoutKnobs,
    warnings: &mut Vec<CssWarning>,
) {
    let mut gap: Option<(u8, f32)> = None;
    let mut leading: Option<(u8, f32)> = None;
    let mut align: Option<(u8, TextAlign)> = None;
    let mut color_set: Option<(u8, crate::knobs::HexColor)> = None;
    for level in 1..=6 {
        let Some(element) = CssElement::from_level(level) else {
            continue;
        };
        let Some(style) = elements.get(&element) else {
            continue;
        };
        if let Some(size) = style.font_size {
            let pt = resolve_font_size(size, metrics.body_size);
            knobs.prose.heading.size_pt.set_level(level, pt);
        }
        if let Some(bottom) = style.margin.bottom {
            note_shared(
                &mut gap,
                level,
                bottom,
                "margin-bottom",
                "heading gap",
                warnings,
            );
            knobs.prose.heading.gap_after = bottom;
        }
        if let Some(lh) = style.line_height {
            let size = knobs
                .prose
                .heading
                .size_pt
                .for_level(level)
                .unwrap_or_else(|| profile::heading_size(level, metrics));
            let factor = resolve_line_height(lh, size);
            note_shared(
                &mut leading,
                level,
                factor,
                "line-height",
                "heading leading",
                warnings,
            );
            knobs.prose.heading.leading_factor = factor;
        }
        if let Some(text_align) = style.text_align {
            if let Some((prev_level, prev)) = align
                && prev != text_align
            {
                warnings.push(CssWarning {
                    line: 1,
                    column: 1,
                    message: format!(
                        "h{level} text-align overrides h{prev_level} (headings share one alignment)"
                    ),
                });
            }
            align = Some((level, text_align));
            knobs.prose.heading.text_align = Some(text_align);
        }
        if let Some(color) = style.color {
            if let Some((prev_level, prev)) = color_set
                && prev != color
            {
                warnings.push(CssWarning {
                    line: 1,
                    column: 1,
                    message: format!(
                        "h{level} color overrides h{prev_level} (headings share one color)"
                    ),
                });
            }
            color_set = Some((level, color));
            knobs.prose.heading.color = Some(color);
        }
        apply_family(
            style.font_family.as_ref(),
            FamilySlot::Heading,
            metrics,
            knobs,
            warnings,
        );
    }
}

fn note_shared(
    prev: &mut Option<(u8, f32)>,
    level: u8,
    value: f32,
    property: &str,
    what: &str,
    warnings: &mut Vec<CssWarning>,
) {
    if let Some((prev_level, prev_value)) = *prev
        && (prev_value - value).abs() > 0.01
    {
        warnings.push(CssWarning {
            line: 1,
            column: 1,
            message: format!(
                "h{level} {property} overrides h{prev_level} ({what} is shared; h{level} wins)"
            ),
        });
    }
    *prev = Some((level, value));
}

fn apply_blockquote(style: &CssElementStyle, knobs: &mut LayoutKnobs) {
    if style.margin.left.is_some() || style.padding.left.is_some() {
        knobs.prose.quote.indent =
            style.margin.left.unwrap_or(0.0) + style.padding.left.unwrap_or(0.0);
    }
    if let Some(color) = style.color {
        knobs.prose.quote.color = Some(color);
    }
    if let Some(align) = style.text_align {
        knobs.prose.quote.text_align = Some(align);
    }
    if let Some(family) = concrete_family(style.font_family.as_ref()) {
        knobs.prose.quote.font = Some(family);
    }
}

fn apply_code(
    style: &CssElementStyle,
    metrics: &mut ProfileMetrics,
    knobs: &mut LayoutKnobs,
    warnings: &mut Vec<CssWarning>,
) {
    if let Some(size) = style.font_size {
        metrics.code_size = resolve_font_size(size, metrics.body_size);
    }
    if let Some(lh) = style.line_height {
        knobs.prose.code.leading_factor = resolve_line_height(lh, metrics.code_size);
    }
    if let Some(color) = style.color {
        knobs.prose.code.color = Some(color);
    }
    if let Some(family) = &style.font_family {
        let first = family.names.first().map_or("", |s| s.as_str());
        if !first.eq_ignore_ascii_case("monospace") {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: format!(
                    "`code` font-family `{first}` is parsed but not applied (code stays Liberation Mono)"
                ),
            });
        }
    }
}

fn apply_table(style: &CssElementStyle, knobs: &mut LayoutKnobs, warnings: &mut Vec<CssWarning>) {
    let pads = [
        style.padding.top,
        style.padding.right,
        style.padding.bottom,
        style.padding.left,
    ];
    let set: Vec<f32> = pads.into_iter().flatten().collect();
    if let Some(first) = set.first().copied() {
        if set.iter().any(|p| (*p - first).abs() > 0.01) {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: "table padding sides differ; cell pad uses the first set side in top/right/bottom/left order".into(),
            });
        }
        knobs.table.cell.pad = style
            .padding
            .top
            .or(style.padding.right)
            .or(style.padding.bottom)
            .or(style.padding.left)
            .unwrap_or(first);
    }
    if let Some(bottom) = style.margin.bottom {
        knobs.table.block.gap_after = bottom;
    }
}

#[derive(Clone, Copy)]
enum FamilySlot {
    Body,
    Text,
    Heading,
}

fn apply_family(
    family: Option<&CssFontFamily>,
    slot: FamilySlot,
    metrics: &mut ProfileMetrics,
    knobs: &mut LayoutKnobs,
    warnings: &mut Vec<CssWarning>,
) {
    let Some(family) = family else {
        return;
    };
    let Some(first) = family.names.first() else {
        return;
    };
    if first.eq_ignore_ascii_case("serif") {
        if matches!(slot, FamilySlot::Body) {
            metrics.serif_body = true;
        } else {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: "generic font-family `serif` only changes the body face on `body`".into(),
            });
        }
        return;
    }
    if first.eq_ignore_ascii_case("sans-serif") {
        if matches!(slot, FamilySlot::Body) {
            metrics.serif_body = false;
        } else {
            warnings.push(CssWarning {
                line: 1,
                column: 1,
                message: "generic font-family `sans-serif` only changes the body face on `body`"
                    .into(),
            });
        }
        return;
    }
    if first.eq_ignore_ascii_case("monospace") {
        warnings.push(CssWarning {
            line: 1,
            column: 1,
            message: "font-family `monospace` is not a body or heading face pin".into(),
        });
        return;
    }
    match slot {
        FamilySlot::Body | FamilySlot::Text => knobs.prose.text.font = Some(first.clone()),
        FamilySlot::Heading => knobs.prose.heading.font = Some(first.clone()),
    }
}

fn concrete_family(family: Option<&CssFontFamily>) -> Option<String> {
    let first = family?.names.first()?;
    if first.eq_ignore_ascii_case("serif")
        || first.eq_ignore_ascii_case("sans-serif")
        || first.eq_ignore_ascii_case("monospace")
    {
        None
    } else {
        Some(first.clone())
    }
}

fn resolve_line_height(lh: CssLineHeight, font_pt: f32) -> f32 {
    match lh {
        CssLineHeight::Factor(factor) => factor,
        CssLineHeight::Pt(pt) => {
            if font_pt > 0.0 {
                pt / font_pt
            } else {
                1.0
            }
        }
    }
}

fn resolve_font_size(size: CssFontSize, body_pt: f32) -> f32 {
    match size {
        CssFontSize::Pt(pt) => pt,
        CssFontSize::Em(em) => body_pt * em,
        CssFontSize::Percent(pct) => body_pt * pct / 100.0,
    }
}
