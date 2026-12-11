//! Curated CSS subset lowered into weave's layout knobs (THI-767).
//!
//! CSS is the power-user styling surface for native PDF. This module parses a
//! small subset and writes it onto [`crate::ProfileMetrics`] and
//! [`crate::LayoutKnobs`]. It does not call a browser. Unsupported syntax is a
//! [`CssError`]. A property that is recognized but has no paint or layout path
//! is kept on the style IR and listed in [`CssStylesheet::warnings`] — it is
//! never dropped quietly.
//!
//! # Supported syntax
//!
//! * `@page { size; margin; margin-top; margin-right; margin-bottom; margin-left }`
//! * Element selectors: `body`, `p`, `h1`–`h6`, `blockquote`, `code`, `table`
//! * Comma groups (`h1, h2 { … }`)
//! * Lengths: `pt`, `px` (1px = 0.75pt), `in`, `mm`, `cm`, `pc`. Unitless `0` is allowed.
//! * Colors: `#RGB` / `#RRGGBB` only
//!
//! # What each selector changes
//!
//! | Selector | Applied |
//! | --- | --- |
//! | `@page` | `size` → [`crate::PageSize`] registry (`a4`, `letter`, `widescreen-16x9`, or two lengths that match one). `margin` → page insets. |
//! | `body` | `font-size` → body size, `line-height` → leading factor, `color` → text fill, `background` → page fill, `text-align` → paragraph align, `font-family` → serif/sans body or a face pin, `margin` → page insets for sides `@page` left unset |
//! | `p` | `margin-top` / `margin-bottom` → space before / after, `margin-left` → paragraph start inset, `text-align`, `color`, `font-size`, `line-height`, concrete `font-family` |
//! | `h1`–`h6` | `font-size` per level, shared `line-height`, `margin-bottom`, `text-align`, and concrete `font-family`. `color` sets the shared body fill and warns. |
//! | `blockquote` | `margin-left` + `padding-left` replace quote indent, plus `color`, `text-align`, concrete `font-family` |
//! | `code` | `font-size`, `line-height`, `color`. `font-family: monospace` is a no-op; any other family warns. |
//! | `table` | `padding` → cell pad, `margin-bottom` → gap after the table |
//!
//! `background` on anything except `body`, every `border`, and margin/padding
//! sides that have no knob are parsed, stored, and warned.
//!
//! # Rejected
//!
//! Class, id, attribute, and universal selectors; combinators; pseudo-classes;
//! `@media` and other at-rules; `!important`; custom properties; named colors;
//! `em` on margin/padding/border; font-size keywords; `line-height: normal`.
//!
//! Apply with [`CssStylesheet::apply`] after resolving the print profile.
//! Pass `[page.setup]` through [`crate::DocumentSetupKnobs`] first when TOML
//! is the base and CSS is the overlay.

mod lower;
mod model;
mod parse;

pub use model::{
    CssBorder, CssElement, CssElementStyle, CssError, CssFontFamily, CssFontSize, CssLineHeight,
    CssPage, CssSides, CssStylesheet, CssWarning,
};

/// Parse the supported CSS subset.
///
/// # Errors
///
/// Returns [`CssError`] at the first unsupported selector, at-rule, property,
/// or value. The message names what was rejected.
pub fn parse_css(css: &str) -> Result<CssStylesheet, CssError> {
    parse::parse(css)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::PrintProfileId;
    use crate::knobs::{LayoutKnobs, TextAlign};
    use crate::profile::{PageSize, resolve_metrics};

    fn apply(css: &str) -> (crate::profile::ProfileMetrics, LayoutKnobs, CssStylesheet) {
        let mut sheet = parse_css(css).unwrap_or_else(|err| panic!("{err}"));
        let mut metrics = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        let mut knobs = LayoutKnobs::bundled();
        sheet.apply(&mut metrics, &mut knobs);
        (metrics, knobs, sheet)
    }

    #[test]
    fn at_page_size_and_margins_lower_into_metrics() {
        let (metrics, _, sheet) = apply("@page { size: letter; margin: 72pt 36pt 60pt 40pt; }");
        assert_eq!(sheet.page.size, Some(PageSize::UsLetter));
        assert_eq!(
            (metrics.page_w, metrics.page_h),
            PageSize::UsLetter.dimensions()
        );
        assert_eq!(metrics.margin_top, 72.0);
        assert_eq!(metrics.margin_right, 36.0);
        assert_eq!(metrics.margin_bottom, 60.0);
        assert_eq!(metrics.margin_left, 40.0);
        assert!(sheet.warnings.is_empty(), "{:?}", sheet.warnings);
    }

    #[test]
    fn physical_size_must_match_the_registry() {
        let err = parse_css("@page { size: 200pt 300pt; }").unwrap_err();
        assert!(err.to_string().contains("not in the registry"), "{err}");
        let (metrics, _, _) = apply("@page { size: 8.5in 11in; }");
        assert_eq!(
            (metrics.page_w, metrics.page_h),
            PageSize::UsLetter.dimensions()
        );
    }

    #[test]
    fn paragraph_margin_and_align_lower_into_prose() {
        let (_, knobs, _) =
            apply("p { margin: 4pt 9pt 12pt 6pt; text-align: justify; color: #336699; }");
        assert_eq!(knobs.prose.paragraph.gap_before, 4.0);
        assert_eq!(knobs.prose.paragraph.gap_after, 12.0);
        assert_eq!(knobs.prose.paragraph.pad_start, 6.0);
        assert_eq!(knobs.prose.paragraph.text_align, TextAlign::Justify);
        assert_eq!(knobs.prose.text.color.unwrap().to_hex_string(), "#336699");
    }

    #[test]
    fn heading_font_size_is_per_level() {
        let (_, knobs, sheet) = apply(
            "h1 { font-size: 22pt; margin-bottom: 6pt; } h2 { font-size: 16pt; margin-bottom: 3pt; }",
        );
        assert_eq!(knobs.prose.heading.size_pt.h1, Some(22.0));
        assert_eq!(knobs.prose.heading.size_pt.h2, Some(16.0));
        assert_eq!(knobs.prose.heading.gap_after, 3.0);
        assert!(
            sheet
                .warnings
                .iter()
                .any(|w| w.message.contains("margin-bottom")),
            "{:?}",
            sheet.warnings
        );
    }

    #[test]
    fn heading_color_lowers_to_heading_knob() {
        let (_, knobs, sheet) = apply("body { color: #112233; } h1 { color: #aa3344; }");
        assert_eq!(knobs.prose.text.color.unwrap().to_hex_string(), "#112233");
        assert_eq!(
            knobs.prose.heading.color.unwrap().to_hex_string(),
            "#AA3344"
        );
        assert!(sheet.warnings.is_empty(), "{:?}", sheet.warnings);
    }

    #[test]
    fn body_font_and_background_apply() {
        let (metrics, knobs, _) = apply(
            "body { font-family: serif; font-size: 13pt; line-height: 1.5; background: #fff; text-align: center; }",
        );
        assert!(metrics.serif_body);
        assert_eq!(metrics.body_size, 13.0);
        assert!((metrics.body_leading - 19.5).abs() < 0.01);
        assert!(knobs.page.chrome.background.is_some());
        assert_eq!(knobs.prose.paragraph.text_align, TextAlign::Center);
    }

    #[test]
    fn blockquote_code_and_table_lower() {
        let (metrics, knobs, _) = apply(
            r#"
            blockquote { margin-left: 24pt; padding-left: 8pt; color: #445566; text-align: right; }
            code { font-size: 10pt; line-height: 1.2; color: #222222; font-family: monospace; }
            table { padding: 3pt; margin-bottom: 14pt; }
            "#,
        );
        assert_eq!(knobs.prose.quote.indent, 32.0);
        assert_eq!(knobs.prose.quote.text_align, Some(TextAlign::Right));
        assert_eq!(metrics.code_size, 10.0);
        assert!((knobs.prose.code.leading_factor - 1.2).abs() < f32::EPSILON);
        assert!(knobs.prose.code.color.is_some());
        assert_eq!(knobs.table.cell.pad, 3.0);
        assert_eq!(knobs.table.block.gap_after, 14.0);
    }

    #[test]
    fn unsupported_property_is_an_error() {
        let err = parse_css("body { display: flex; }").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("display"), "{msg}");
        assert!(msg.contains("supported"), "{msg}");
    }

    #[test]
    fn unsupported_selector_is_an_error() {
        let err = parse_css(".title { color: #000; }").unwrap_err();
        assert!(err.to_string().contains("class selectors"), "{err}");
        let err = parse_css("aside { color: #000; }").unwrap_err();
        assert!(err.to_string().contains("aside"), "{err}");
    }

    #[test]
    fn background_on_paragraph_warns_and_is_kept() {
        let mut sheet = parse_css("p { background: #abcdef; }").expect("parse");
        assert!(sheet.elements[&CssElement::Paragraph].background.is_some());
        assert!(
            sheet
                .warnings
                .iter()
                .any(|w| w.message.contains("background")),
            "{:?}",
            sheet.warnings
        );
        let mut metrics = resolve_metrics(&PrintProfileId::print_v0()).unwrap();
        let mut knobs = LayoutKnobs::bundled();
        sheet.apply(&mut metrics, &mut knobs);
        assert!(knobs.page.chrome.background.is_none());
    }

    #[test]
    fn border_warns_instead_of_being_dropped() {
        let sheet = parse_css("p { border: 1pt solid #ccc; }").expect("parse");
        let border = sheet.elements[&CssElement::Paragraph]
            .border
            .as_ref()
            .expect("border stored");
        assert_eq!(border.width_pt, Some(1.0));
        assert!(border.style.as_deref() == Some("solid"));
        assert!(
            sheet.warnings.iter().any(|w| w.message.contains("border")),
            "{:?}",
            sheet.warnings
        );
    }

    #[test]
    fn at_media_is_an_error() {
        let err = parse_css("@media print { body { margin: 1in; } }").unwrap_err();
        assert!(err.to_string().contains("@media"), "{err}");
    }
}
