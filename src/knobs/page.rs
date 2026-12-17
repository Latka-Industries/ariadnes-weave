//! Page chrome knobs (`defaults/page.toml`).

use serde::{Deserialize, Serialize};

use crate::profile::{PageSize, ProfileMetrics};

/// Page chrome knobs (`defaults/page.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageKnobs {
    /// Page-number / running footer.
    pub footer: PageFooterKnobs,
    /// Running header (bundled off).
    #[serde(default)]
    pub header: PageHeaderKnobs,
    /// Content box clearance.
    pub content: PageContentKnobs,
    /// Stroke / fill gray for rules and math chrome.
    pub chrome: PageChromeKnobs,
    /// Footnote band above footer chrome (THI-410).
    #[serde(default)]
    pub footnote: FootnoteKnobs,
    /// Page-number style for `{page}` / TOC labels (THI-413).
    #[serde(default)]
    pub numbers: PageNumbersKnobs,
    /// Sparse profile overrides for Tesscriptor Page setup (THI-722).
    ///
    /// Pack `weave.toml` `[page.setup]` — not sealed into `.tes`. Absent keys
    /// keep the coupled profile metrics (`print@0`, …).
    #[serde(default, skip_serializing_if = "DocumentSetupKnobs::is_default")]
    pub setup: DocumentSetupKnobs,
}

/// Layout GUI default for [`DocumentSetupKnobs::footer_inset`] (points from the
/// bottom edge). Absent TOML keeps the bundled footer `y_margin_factor`.
pub const DEFAULT_FOOTER_INSET_PT: f32 = 36.0;

/// Vault Page setup overrides on top of a coupled [`crate::PrintProfileId`].
///
/// Written by Tesscriptor into pack `weave.toml` under `[page.setup]` (and
/// master `[weave.page.setup]`). Profiles still own the baseline. Absent keys
/// keep that baseline (THI-722, THI-763).
///
/// Side margins win over uniform [`Self::margin`] for that side. Uniform
/// `margin` fills any side that is still unset.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DocumentSetupKnobs {
    /// Uniform page margin in PDF points (all four sides).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f32>,
    /// Left inset in PDF points. Wins over [`Self::margin`] when set and `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_left: Option<f32>,
    /// Right inset in PDF points. Wins over [`Self::margin`] when set and `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_right: Option<f32>,
    /// Top inset in PDF points. Wins over [`Self::margin`] when set and `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_top: Option<f32>,
    /// Bottom inset in PDF points. Wins over [`Self::margin`] when set and `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_bottom: Option<f32>,
    /// Default body size in PDF points (`body_pt` in pack TOML).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_pt: Option<f32>,
    /// Body leading as a factor of body size (`leading = body_pt × factor`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_factor: Option<f32>,
    /// Space before a body paragraph, in PDF points. `0` is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_before: Option<f32>,
    /// Space after a body paragraph, in PDF points. `0` is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_after: Option<f32>,
    /// Page size from [`PageSize`]. Canonical names: `a4`, `letter`, `widescreen-16x9`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<PageSize>,
    /// Footer baseline distance from the bottom edge, in PDF points.
    ///
    /// Clamped into the bottom margin band at paint time so the footer stays
    /// inside that band. The Layout GUI default is [`DEFAULT_FOOTER_INSET_PT`];
    /// omitting the key keeps [`PageFooterKnobs::y_margin_factor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer_inset: Option<f32>,
    /// Page-number template written onto the footer. `hidden` turns the footer off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number_format: Option<PageNumberFormat>,
    /// Horizontal alignment of the page number in the footer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number_align: Option<PageNumberAlign>,
}

impl DocumentSetupKnobs {
    /// True when every field is unset (bundled / omit from dumps).
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Apply sparse page / type overrides onto resolved profile metrics.
    ///
    /// - `page_size` replaces page width and height from the registry.
    /// - An explicit side (`margin_left`, …) replaces that side when `> 0`.
    ///   Otherwise uniform `margin` (`> 0`) fills the side. Unset sides keep
    ///   the profile inset.
    /// - When all four sides match, [`ProfileMetrics::margin`] is that inset.
    ///   When they differ, `margin` stays the uniform override if one was set,
    ///   otherwise the profile inset. [`ProfileMetrics::content_width`] uses
    ///   the sides.
    /// - `body_pt` replaces body size when `Some` and `> 0`; if `leading_factor`
    ///   is unset, leading scales by the size ratio (same idea as section
    ///   `Heading.body_size` without `leading_milli`).
    /// - `leading_factor` sets `body_leading = body_size × factor` when `Some`
    ///   and `> 0` (uses the post-`body_pt` size).
    ///
    /// Paragraph spacing and footer chrome are applied by [`Self::apply_prose`]
    /// and [`Self::apply_footer`] so resume densify can run between them.
    pub fn apply_to(&self, metrics: &mut ProfileMetrics) {
        if let Some(size) = self.page_size {
            let (w, h) = size.dimensions();
            metrics.page_w = w;
            metrics.page_h = h;
        }
        let uniform = positive_pt(self.margin);
        let left = positive_pt(self.margin_left)
            .or(uniform)
            .unwrap_or(metrics.margin_left);
        let right = positive_pt(self.margin_right)
            .or(uniform)
            .unwrap_or(metrics.margin_right);
        let top = positive_pt(self.margin_top)
            .or(uniform)
            .unwrap_or(metrics.margin_top);
        let bottom = positive_pt(self.margin_bottom)
            .or(uniform)
            .unwrap_or(metrics.margin_bottom);
        metrics.margin_left = left;
        metrics.margin_right = right;
        metrics.margin_top = top;
        metrics.margin_bottom = bottom;
        if sides_match(left, right, top, bottom) {
            metrics.margin = left;
        } else if let Some(uniform) = uniform {
            metrics.margin = uniform;
        }
        if let Some(body) = positive_pt(self.body_pt) {
            if self.leading_factor.is_none() {
                metrics.scale_body_size(body);
            } else {
                metrics.body_size = body;
            }
        }
        if let Some(factor) = positive_pt(self.leading_factor) {
            metrics.body_leading = metrics.body_size * factor;
        }
    }

    /// Apply `[page.setup]` paragraph spacing onto prose knobs.
    ///
    /// `space_before` / `space_after` of `0` are kept. Negative values are ignored.
    pub fn apply_prose(&self, prose: &mut super::ProseKnobs) {
        if let Some(before) = non_negative_pt(self.space_before) {
            prose.paragraph.gap_before = before;
        }
        if let Some(after) = non_negative_pt(self.space_after) {
            prose.paragraph.gap_after = after;
        }
    }

    /// Apply footer inset, page-number format, and alignment onto page chrome.
    ///
    /// `footer_inset` is stored absolute and clamped to the bottom margin when
    /// the footer is painted. `hidden` disables the footer. Other formats
    /// enable it and replace `[footer].format`.
    pub fn apply_footer(&self, page: &mut PageKnobs) {
        if let Some(inset) = non_negative_pt(self.footer_inset) {
            page.footer.inset_pt = Some(inset);
        }
        if let Some(fmt) = self.page_number_format {
            match fmt.footer_template() {
                None => page.footer.enabled = false,
                Some(template) => {
                    page.footer.enabled = true;
                    template.clone_into(&mut page.footer.format);
                }
            }
        }
        if let Some(align) = self.page_number_align {
            page.footer.align = align.into();
        }
    }
}

fn positive_pt(value: Option<f32>) -> Option<f32> {
    value.filter(|n| n.is_finite() && *n > 0.0)
}

fn non_negative_pt(value: Option<f32>) -> Option<f32> {
    value.filter(|n| n.is_finite() && *n >= 0.0)
}

fn sides_match(left: f32, right: f32, top: f32, bottom: f32) -> bool {
    (left - right).abs() < 0.01 && (left - top).abs() < 0.01 && (left - bottom).abs() < 0.01
}

/// Page-number text written into the footer (`page_number_format`).
///
/// Templates use the existing chrome tokens (`{page}`, `{pages}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum PageNumberFormat {
    /// Do not draw a page number (footer disabled).
    #[serde(alias = "none")]
    Hidden,
    /// `{page}` → `1`.
    Number,
    /// `{page} / {pages}` → `1 / 3`.
    NumberOfTotal,
    /// `Page {page}` → `Page 1`.
    #[serde(alias = "page-n")]
    PageN,
    /// `- {page} -` → `- 1 -`.
    Dash,
}

impl PageNumberFormat {
    /// Footer format template, or `None` when the footer should be hidden.
    #[must_use]
    pub const fn footer_template(self) -> Option<&'static str> {
        match self {
            Self::Hidden => None,
            Self::Number => Some("{page}"),
            Self::NumberOfTotal => Some("{page} / {pages}"),
            Self::PageN => Some("Page {page}"),
            Self::Dash => Some("- {page} -"),
        }
    }
}

/// Horizontal placement of the page number (`page_number_align`).
///
/// `start` / `end` are accepted as aliases of `left` / `right`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum PageNumberAlign {
    /// Flush left. Alias: `start`.
    #[serde(alias = "start")]
    Left,
    /// Centered.
    Center,
    /// Flush right. Alias: `end`.
    #[serde(alias = "end")]
    Right,
}

impl From<PageNumberAlign> for ChromeAlign {
    fn from(value: PageNumberAlign) -> Self {
        match value {
            PageNumberAlign::Left => Self::Left,
            PageNumberAlign::Center => Self::Center,
            PageNumberAlign::Right => Self::Right,
        }
    }
}

#[cfg(test)]
mod document_setup_tests {
    use super::{
        ChromeAlign, DocumentSetupKnobs, PageFooterKnobs, PageNumberAlign, PageNumberFormat,
    };
    use crate::ir::PrintProfileId;
    use crate::profile::{PageSize, resolve_metrics};

    #[test]
    fn apply_margin_body_and_leading() {
        let mut m = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        assert_eq!(m.margin, 72.0);
        assert_eq!(m.body_size, 11.0);
        assert!((m.body_leading - 11.0 * 1.4).abs() < f32::EPSILON);

        DocumentSetupKnobs {
            margin: Some(54.0),
            body_pt: Some(12.0),
            leading_factor: Some(1.5),
            ..DocumentSetupKnobs::default()
        }
        .apply_to(&mut m);

        assert_eq!(m.margin, 54.0);
        assert_eq!(m.body_size, 12.0);
        assert!((m.body_leading - 18.0).abs() < f32::EPSILON);
        assert!((m.content_width() - (595.0 - 2.0 * 54.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn body_pt_alone_scales_leading() {
        let mut m = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        DocumentSetupKnobs {
            body_pt: Some(22.0),
            ..DocumentSetupKnobs::default()
        }
        .apply_to(&mut m);
        assert_eq!(m.body_size, 22.0);
        assert!((m.body_leading - 22.0 * 1.4).abs() < 0.01);
    }

    #[test]
    fn non_positive_values_ignored() {
        let mut m = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        let before = m;
        DocumentSetupKnobs {
            margin: Some(0.0),
            body_pt: Some(-1.0),
            leading_factor: Some(0.0),
            ..DocumentSetupKnobs::default()
        }
        .apply_to(&mut m);
        assert_eq!(m, before);
    }

    #[test]
    fn setup_toml_round_trips_sparse() {
        let setup: DocumentSetupKnobs = toml::from_str(
            r#"
margin = 48.0
body_pt = 10.0
"#,
        )
        .expect("toml");
        assert_eq!(setup.margin, Some(48.0));
        assert_eq!(setup.body_pt, Some(10.0));
        assert!(setup.leading_factor.is_none());
        assert!(setup.margin_top.is_none());
        assert!(setup.page_size.is_none());
        assert!(setup.footer_inset.is_none());
    }

    #[test]
    fn side_margins_override_uniform_and_page_size() {
        let mut m = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        DocumentSetupKnobs {
            margin: Some(50.0),
            margin_left: Some(30.0),
            margin_top: Some(40.0),
            page_size: Some(PageSize::UsLetter),
            ..DocumentSetupKnobs::default()
        }
        .apply_to(&mut m);
        assert_eq!((m.page_w, m.page_h), PageSize::UsLetter.dimensions());
        assert_eq!(m.margin_left, 30.0);
        assert_eq!(m.margin_right, 50.0);
        assert_eq!(m.margin_top, 40.0);
        assert_eq!(m.margin_bottom, 50.0);
        assert_eq!(m.margin, 50.0);
        assert!((m.content_width() - (612.0 - 30.0 - 50.0)).abs() < f32::EPSILON);
        assert!((m.content_height() - (792.0 - 40.0 - 50.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn explicit_side_without_uniform_keeps_other_profile_insets() {
        let mut m = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        DocumentSetupKnobs {
            margin_right: Some(36.0),
            margin_bottom: Some(48.0),
            ..DocumentSetupKnobs::default()
        }
        .apply_to(&mut m);
        assert_eq!(m.margin_left, 72.0);
        assert_eq!(m.margin_right, 36.0);
        assert_eq!(m.margin_top, 72.0);
        assert_eq!(m.margin_bottom, 48.0);
        assert_eq!(m.margin, 72.0);
    }

    #[test]
    fn geometry_toml_keys_round_trip() {
        let setup: DocumentSetupKnobs = toml::from_str(
            r#"
margin = 72.0
margin_left = 54.0
margin_right = 54.0
margin_top = 60.0
margin_bottom = 64.0
body_pt = 11.0
leading_factor = 1.4
space_before = 0.0
space_after = 8.0
page_size = "letter"
footer_inset = 36.0
page_number_format = "page_n"
page_number_align = "start"
"#,
        )
        .expect("toml");
        assert_eq!(setup.margin_left, Some(54.0));
        assert_eq!(setup.margin_top, Some(60.0));
        assert_eq!(setup.margin_bottom, Some(64.0));
        assert_eq!(setup.space_before, Some(0.0));
        assert_eq!(setup.space_after, Some(8.0));
        assert_eq!(setup.page_size, Some(PageSize::UsLetter));
        assert_eq!(setup.footer_inset, Some(36.0));
        assert_eq!(setup.page_number_format, Some(PageNumberFormat::PageN));
        assert_eq!(setup.page_number_align, Some(PageNumberAlign::Left));
    }

    #[test]
    fn unknown_page_size_is_an_error() {
        let err = toml::from_str::<DocumentSetupKnobs>("page_size = \"tabloid\"").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("tabloid"), "{msg}");
        assert!(msg.contains("letter"), "{msg}");
    }

    #[test]
    fn spacing_and_footer_apply_onto_knobs() {
        use crate::knobs::LayoutKnobs;

        let mut knobs = LayoutKnobs::bundled();
        let setup = DocumentSetupKnobs {
            space_before: Some(0.0),
            space_after: Some(4.0),
            footer_inset: Some(36.0),
            page_number_format: Some(PageNumberFormat::Dash),
            page_number_align: Some(PageNumberAlign::Right),
            ..DocumentSetupKnobs::default()
        };
        setup.apply_prose(&mut knobs.prose);
        setup.apply_footer(&mut knobs.page);
        assert_eq!(knobs.prose.paragraph.gap_before, 0.0);
        assert_eq!(knobs.prose.paragraph.gap_after, 4.0);
        assert_eq!(knobs.page.footer.inset_pt, Some(36.0));
        assert!(knobs.page.footer.enabled);
        assert_eq!(knobs.page.footer.format, "- {page} -");
        assert_eq!(knobs.page.footer.align, ChromeAlign::Right);

        let mut hidden = LayoutKnobs::bundled();
        DocumentSetupKnobs {
            page_number_format: Some(PageNumberFormat::Hidden),
            ..DocumentSetupKnobs::default()
        }
        .apply_footer(&mut hidden.page);
        assert!(!hidden.page.footer.enabled);
    }

    #[test]
    fn footer_inset_clamps_into_the_bottom_margin() {
        let footer = PageFooterKnobs {
            font_size: 9.0,
            y_margin_factor: 0.45,
            enabled: true,
            align: ChromeAlign::Center,
            format: "{page}".into(),
            format_even: None,
            align_even: None,
            inset_pt: Some(36.0),
        };
        assert!((footer.baseline_from_bottom(72.0) - 36.0).abs() < f32::EPSILON);
        assert!((footer.baseline_from_bottom(18.0) - 18.0).abs() < f32::EPSILON);
        let legacy = PageFooterKnobs {
            inset_pt: None,
            ..footer
        };
        assert!((legacy.baseline_from_bottom(72.0) - 72.0 * 0.45).abs() < f32::EPSILON);
    }
}

/// Minimum vertical reserve (pt) when a chrome band is enabled.
pub const CHROME_RESERVE_FLOOR: f32 = 18.0;

impl PageKnobs {
    /// Space reserved at the bottom for an enabled footer.
    #[must_use]
    pub fn footer_reserve(&self) -> f32 {
        if self.footer.enabled {
            self.content.bottom_clearance.max(CHROME_RESERVE_FLOOR)
        } else {
            0.0
        }
    }

    /// Space reserved at the top for an enabled header.
    #[must_use]
    pub fn header_reserve(&self) -> f32 {
        if self.header.enabled {
            self.content.top_clearance.max(CHROME_RESERVE_FLOOR)
        } else {
            0.0
        }
    }

    /// Header + footer reserve for pagination.
    #[must_use]
    pub fn chrome_reserve(&self) -> f32 {
        self.footer_reserve() + self.header_reserve()
    }

    /// Extra body reserve when the document has footnotes (THI-410).
    ///
    /// Precedence (bottom of page): content → footnote band → footer chrome →
    /// margin. The band is skipped when the document has no footnote-kind notes.
    #[must_use]
    pub fn footnote_reserve(&self, has_footnotes: bool) -> f32 {
        if has_footnotes {
            self.footnote.max_band.max(0.0)
        } else {
            0.0
        }
    }

    /// Enabled header/footer bands (for glyph collect / paint).
    #[must_use]
    pub fn bands(&self) -> [&dyn PageChromeBand; 2] {
        [&self.footer, &self.header]
    }
}

/// Shared surface for `[footer]` / `[header]` paint + glyph collect.
pub trait PageChromeBand {
    /// Whether this band is painted.
    fn enabled(&self) -> bool;
    /// Format template (`{page}`, `{pages}`, `{title}`, `{heading}`).
    fn format(&self) -> &str;
    /// Optional even-page format override (THI-413). `None` → [`Self::format`].
    fn format_even(&self) -> Option<&str>;
    /// Font size in points.
    fn font_size(&self) -> f32;
    /// Horizontal alignment within the content width.
    fn align(&self) -> ChromeAlign;
    /// Optional even-page align override (THI-413). `None` → [`Self::align`].
    fn align_even(&self) -> Option<ChromeAlign>;
    /// Baseline as a factor of the corresponding margin.
    fn y_margin_factor(&self) -> f32;

    /// Format for this 1-based page (even pages use `format_even` when set).
    fn format_for_page(&self, page_no: usize) -> &str {
        if page_no.is_multiple_of(2) {
            self.format_even().unwrap_or_else(|| self.format())
        } else {
            self.format()
        }
    }

    /// Align for this 1-based page (even pages use `align_even` when set).
    fn align_for_page(&self, page_no: usize) -> ChromeAlign {
        if page_no.is_multiple_of(2) {
            self.align_even().unwrap_or_else(|| self.align())
        } else {
            self.align()
        }
    }
}

/// Horizontal align for page chrome bands (no justify).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChromeAlign {
    /// Flush left in the content width.
    Left,
    /// Centered (bundled footer default).
    #[default]
    Center,
    /// Flush right.
    Right,
}

impl ChromeAlign {
    /// Horizontal origin for natural-width chrome text within `measure`.
    #[must_use]
    pub fn offset_x(self, measure: f32, item_w: f32) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Center => ((measure - item_w) / 2.0).max(0.0),
            Self::Right => (measure - item_w).max(0.0),
        }
    }
}

/// `[footer]` in `page.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageFooterKnobs {
    /// Footer font size (points).
    pub font_size: f32,
    /// Footer baseline as a factor of bottom margin.
    pub y_margin_factor: f32,
    /// Draw the footer (bundled `true`; resume turns off).
    #[serde(default = "default_footer_enabled")]
    pub enabled: bool,
    /// Left / center / right within the content width.
    #[serde(default)]
    pub align: ChromeAlign,
    /// Template with `{page}`, `{pages}`, `{title}`, `{heading}`.
    #[serde(default = "default_footer_format")]
    pub format: String,
    /// Even-page format override (THI-413). `None` → [`Self::format`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_even: Option<String>,
    /// Even-page align override (THI-413). `None` → [`Self::align`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_even: Option<ChromeAlign>,
    /// Absolute baseline distance from the bottom edge, in PDF points.
    ///
    /// When set, paint uses this instead of [`Self::y_margin_factor`], clamped
    /// so the baseline stays inside the bottom margin band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset_pt: Option<f32>,
}

impl PageFooterKnobs {
    /// Footer baseline measured up from the bottom edge.
    ///
    /// [`Self::inset_pt`] is clamped to `0..=margin_bottom`. Without an inset,
    /// the baseline is `margin_bottom × y_margin_factor`.
    #[must_use]
    pub fn baseline_from_bottom(&self, margin_bottom: f32) -> f32 {
        let band = margin_bottom.max(0.0);
        match self.inset_pt {
            Some(inset) => inset.clamp(0.0, band),
            None => band * self.y_margin_factor,
        }
    }
}

macro_rules! impl_page_chrome_band {
    ($ty:ty) => {
        impl PageChromeBand for $ty {
            fn enabled(&self) -> bool {
                self.enabled
            }
            fn format(&self) -> &str {
                &self.format
            }
            fn format_even(&self) -> Option<&str> {
                self.format_even.as_deref()
            }
            fn font_size(&self) -> f32 {
                self.font_size
            }
            fn align(&self) -> ChromeAlign {
                self.align
            }
            fn align_even(&self) -> Option<ChromeAlign> {
                self.align_even
            }
            fn y_margin_factor(&self) -> f32 {
                self.y_margin_factor
            }
        }
    };
}

impl_page_chrome_band!(PageFooterKnobs);

fn default_footer_enabled() -> bool {
    true
}

fn default_footer_format() -> String {
    "{page} / {pages}".into()
}

/// `[header]` in `page.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageHeaderKnobs {
    /// Header font size (points).
    #[serde(default = "default_header_font_size")]
    pub font_size: f32,
    /// Header baseline as a factor of top margin (from the top edge).
    #[serde(default = "default_header_y_factor")]
    pub y_margin_factor: f32,
    /// Draw the header (bundled `false`; resume forces off).
    #[serde(default)]
    pub enabled: bool,
    /// Left / center / right within the content width.
    #[serde(default = "default_header_align")]
    pub align: ChromeAlign,
    /// Template with `{page}`, `{pages}`, `{title}`, `{heading}`.
    #[serde(default = "default_header_format")]
    pub format: String,
    /// Even-page format override (THI-413). `None` → [`Self::format`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_even: Option<String>,
    /// Even-page align override (THI-413). `None` → [`Self::align`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_even: Option<ChromeAlign>,
}

impl_page_chrome_band!(PageHeaderKnobs);

impl Default for PageHeaderKnobs {
    fn default() -> Self {
        Self {
            font_size: default_header_font_size(),
            y_margin_factor: default_header_y_factor(),
            enabled: false,
            align: default_header_align(),
            format: default_header_format(),
            format_even: None,
            align_even: None,
        }
    }
}

fn default_header_font_size() -> f32 {
    9.0
}

fn default_header_y_factor() -> f32 {
    0.55
}

fn default_header_align() -> ChromeAlign {
    ChromeAlign::Left
}

fn default_header_format() -> String {
    "{title}".into()
}

/// `[numbers]` in `page.toml` — roman vs arabic page labels (THI-413).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageNumbersKnobs {
    /// Style for `{page}` and auto-resolved TOC labels.
    #[serde(default)]
    pub style: PageNumberStyle,
}

impl Default for PageNumbersKnobs {
    fn default() -> Self {
        Self {
            style: PageNumberStyle::Arabic,
        }
    }
}

/// Page index style for chrome `{page}` and TOC labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumberStyle {
    /// Decimal `1`, `2`, `3` (bundled).
    #[default]
    Arabic,
    /// Lowercase roman `i`, `ii`, `iii`.
    Roman,
    /// Uppercase roman `I`, `II`, `III`.
    RomanUpper,
}

impl PageNumberStyle {
    /// Format a 1-based page index.
    #[must_use]
    pub fn format(self, page_no: usize) -> String {
        match self {
            Self::Arabic => page_no.to_string(),
            Self::Roman => to_roman(page_no, false),
            Self::RomanUpper => to_roman(page_no, true),
        }
    }
}

/// Convert `n` (1-based) to roman numerals. Values outside 1..=3999 fall back to arabic.
#[must_use]
pub fn to_roman(n: usize, upper: bool) -> String {
    if !(1..=3999).contains(&n) {
        return n.to_string();
    }
    let table: &[(&str, usize)] = if upper {
        &[
            ("M", 1000),
            ("CM", 900),
            ("D", 500),
            ("CD", 400),
            ("C", 100),
            ("XC", 90),
            ("L", 50),
            ("XL", 40),
            ("X", 10),
            ("IX", 9),
            ("V", 5),
            ("IV", 4),
            ("I", 1),
        ]
    } else {
        &[
            ("m", 1000),
            ("cm", 900),
            ("d", 500),
            ("cd", 400),
            ("c", 100),
            ("xc", 90),
            ("l", 50),
            ("xl", 40),
            ("x", 10),
            ("ix", 9),
            ("v", 5),
            ("iv", 4),
            ("i", 1),
        ]
    };
    let mut rest = n;
    let mut out = String::new();
    for &(sym, val) in table {
        while rest >= val {
            out.push_str(sym);
            rest -= val;
        }
    }
    out
}

/// Expand chrome `format` tokens for one page.
///
/// Unknown `{…}` tokens are left unchanged. Empty `title` / `heading` yield
/// empty substitutions. `{page}` follows `number_style`; `{page_roman}` /
/// `{page_Roman}` are always roman (THI-413).
#[must_use]
pub fn expand_chrome_format(
    format: &str,
    page_no: usize,
    page_count: usize,
    title: &str,
    heading: &str,
    number_style: PageNumberStyle,
) -> String {
    let mut out = String::with_capacity(format.len() + title.len() + heading.len() + 8);
    let mut rest = format;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        let key = &after[..end];
        match key {
            "page" => out.push_str(&number_style.format(page_no)),
            "page_roman" => out.push_str(&to_roman(page_no, false)),
            "page_Roman" => out.push_str(&to_roman(page_no, true)),
            "pages" => out.push_str(&page_count.to_string()),
            "title" => out.push_str(title),
            "heading" => out.push_str(heading),
            _ => {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod chrome_format_tests {
    use super::{PageNumberStyle, expand_chrome_format, to_roman};

    #[test]
    fn expands_page_pages_title() {
        assert_eq!(
            expand_chrome_format(
                "{title} — {page}/{pages}",
                2,
                5,
                "Notes",
                "",
                PageNumberStyle::Arabic
            ),
            "Notes — 2/5"
        );
    }

    #[test]
    fn empty_title_and_unknown_token() {
        assert_eq!(
            expand_chrome_format(
                "{title}|{page}|{bogus}",
                1,
                1,
                "",
                "",
                PageNumberStyle::Arabic
            ),
            "|1|{bogus}"
        );
    }

    #[test]
    fn expands_heading_token() {
        assert_eq!(
            expand_chrome_format(
                "{heading} · {page}",
                3,
                8,
                "Doc",
                "Methods",
                PageNumberStyle::Arabic
            ),
            "Methods · 3"
        );
        assert_eq!(
            expand_chrome_format("{heading}", 1, 1, "Doc", "", PageNumberStyle::Arabic),
            ""
        );
    }

    #[test]
    fn roman_page_style_and_tokens() {
        assert_eq!(to_roman(4, false), "iv");
        assert_eq!(to_roman(14, true), "XIV");
        assert_eq!(
            expand_chrome_format("{page}", 4, 12, "", "", PageNumberStyle::Roman),
            "iv"
        );
        assert_eq!(
            expand_chrome_format("{page}", 4, 12, "", "", PageNumberStyle::RomanUpper),
            "IV"
        );
        assert_eq!(
            expand_chrome_format(
                "{page_roman}/{page_Roman}",
                9,
                9,
                "",
                "",
                PageNumberStyle::Arabic
            ),
            "ix/IX"
        );
    }
}

/// `[content]` in `page.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageContentKnobs {
    /// Extra clearance above bottom margin when painting (points).
    pub bottom_clearance: f32,
    /// Extra clearance below top margin when a header is enabled (points).
    #[serde(default)]
    pub top_clearance: f32,
}

/// `[chrome]` in `page.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageChromeKnobs {
    /// Default stroke gray for rules / math chrome.
    pub stroke_gray: f32,
    /// Default fill gray for math chrome.
    pub fill_gray: f32,
    /// Optional page fill painted behind body text (`body` / CSS background).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<super::HexColor>,
}

/// `[footnote]` in `page.toml` (THI-410).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FootnoteKnobs {
    /// Maximum footnote band height above footer chrome (points).
    pub max_band: f32,
    /// Marker size as a factor of the surrounding run size.
    pub marker_scale: f32,
    /// Rule thickness above the footnote band (points).
    pub rule_thickness: f32,
    /// Note body size as a factor of profile body size.
    pub size_factor: f32,
    /// Note line leading as a factor of note size.
    pub leading_factor: f32,
    /// Gap between the rule and the first note line (points).
    pub gap_before_rule: f32,
}

impl Default for FootnoteKnobs {
    fn default() -> Self {
        Self {
            max_band: 72.0,
            marker_scale: 0.7,
            rule_thickness: 0.4,
            size_factor: 0.8,
            leading_factor: 1.15,
            gap_before_rule: 4.0,
        }
    }
}
