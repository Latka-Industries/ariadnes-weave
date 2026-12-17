//! Versioned print profile metrics (policy, not CSS).
//!
//! Profiles are **coupled** `name@version` ids that compose three axes:
//! mode (type + pagination) · page size · margins. See
//! [`docs/decisions/D-print-profile-axes.md`](../../docs/decisions/D-print-profile-axes.md)
//! and [`docs/profiles.md`](../../docs/profiles.md).
//!
//! Literary unfolding (`manuscript@0`):
//! [`docs/decisions/D-literary-unfolding.md`](../../docs/decisions/D-literary-unfolding.md).

use serde::{Deserialize, Serialize};

use crate::error::WeaveError;
use crate::ir::PrintProfileId;

/// Layout metrics resolved from a [`PrintProfileId`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // orthogonal profile policy flags; not a state machine
pub struct ProfileMetrics {
    /// Page width in PDF points.
    pub page_w: f32,
    /// Page height in PDF points.
    pub page_h: f32,
    /// Uniform margin in PDF points.
    ///
    /// When all four sides match, this equals each side. When they differ,
    /// this stays the profile (or uniform `[page.setup].margin`) inset.
    /// Layout uses [`Self::margin_left`] / [`Self::margin_right`] /
    /// [`Self::margin_top`] / [`Self::margin_bottom`].
    pub margin: f32,
    /// Left inset in PDF points. Equals [`Self::margin`] when sides are uniform.
    pub margin_left: f32,
    /// Right inset in PDF points. Equals [`Self::margin`] when sides are uniform.
    pub margin_right: f32,
    /// Top inset in PDF points. Equals [`Self::margin`] when sides are uniform.
    pub margin_top: f32,
    /// Bottom inset in PDF points. Equals [`Self::margin`] when sides are uniform.
    pub margin_bottom: f32,
    /// Body text size.
    pub body_size: f32,
    /// Body line leading (size × factor baked in).
    pub body_leading: f32,
    /// Code block size.
    pub code_size: f32,
    /// Prefer Liberation Serif for unstyled body runs (`manuscript@0`).
    pub serif_body: bool,
    /// Force a page break before each H1 after the first content on a page.
    pub force_h1_page_break: bool,
    /// Deck/slide page geometry (landscape, larger type).
    pub is_deck: bool,
    /// Dense heading scale (`resume@0`): smaller display sizes vs print.
    pub dense_headings: bool,
}

impl ProfileMetrics {
    /// Content width inside the left and right insets.
    ///
    /// When every side equals [`Self::margin`], this is `page_w - 2 × margin`
    /// so uniform pages stay byte-identical with earlier emits.
    #[must_use]
    pub fn content_width(self) -> f32 {
        if self.margins_uniform() {
            self.page_w - 2.0 * self.margin
        } else {
            self.page_w - self.margin_left - self.margin_right
        }
    }

    /// Usable vertical span inside the top and bottom insets.
    ///
    /// Uniform pages use `page_h - 2 × margin` (see [`Self::content_width`]).
    #[must_use]
    pub fn content_height(self) -> f32 {
        if self.margins_uniform() {
            self.page_h - 2.0 * self.margin
        } else {
            self.page_h - self.margin_top - self.margin_bottom
        }
    }

    /// True when all four insets equal [`Self::margin`].
    #[must_use]
    pub fn margins_uniform(self) -> bool {
        same_pt(self.margin_left, self.margin)
            && same_pt(self.margin_right, self.margin)
            && same_pt(self.margin_top, self.margin)
            && same_pt(self.margin_bottom, self.margin)
    }

    /// Set body size and scale leading by the size ratio (keep factor).
    ///
    /// Used by section `Heading.body_size` and pack `[page.setup].body_pt`
    /// when `leading_factor` is omitted. A section `leading_milli` replaces
    /// this ratio for that section.
    pub fn scale_body_size(&mut self, new_body: f32) {
        if self.body_size > 0.0 {
            self.body_leading *= new_body / self.body_size;
        }
        self.body_size = new_body;
    }
}

/// Page geometry axis (PDF points). Orthogonal to [`DocMode`].
///
/// One registry for profile ids, `[page.setup].page_size`, and CSS `@page size`.
/// Canonical TOML / CSS names are [`Self::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSize {
    /// ISO A4 — `595 × 842`. Name: `a4`.
    A4,
    /// US Letter — `612 × 792`. Name: `letter`.
    UsLetter,
    /// 16:9 landscape at 72 pt/in — `960 × 540`. Name: `widescreen-16x9`.
    Widescreen16x9,
}

impl PageSize {
    /// Canonical names, in registry order.
    pub const NAMES: &'static [&'static str] = &["a4", "letter", "widescreen-16x9"];

    /// Every registered size, in the same order as [`Self::NAMES`].
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::A4, Self::UsLetter, Self::Widescreen16x9]
    }

    /// `(width, height)` in PDF points.
    #[must_use]
    pub const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.0, 842.0),
            Self::UsLetter => (612.0, 792.0),
            Self::Widescreen16x9 => (960.0, 540.0),
        }
    }

    /// Canonical registry name (`a4`, `letter`, `widescreen-16x9`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A4 => "a4",
            Self::UsLetter => "letter",
            Self::Widescreen16x9 => "widescreen-16x9",
        }
    }

    /// Parse a registry name.
    ///
    /// Accepts canonical names plus `us-letter` / `us_letter` / `iso-a4` /
    /// `widescreen` / `16x9`. Matching is case-insensitive.
    ///
    /// # Errors
    ///
    /// Returns the unknown name and the canonical registry list.
    pub fn parse(name: &str) -> Result<Self, String> {
        let key = name.trim().to_ascii_lowercase().replace('_', "-");
        match key.as_str() {
            "a4" | "iso-a4" => Ok(Self::A4),
            "letter" | "us-letter" | "usletter" => Ok(Self::UsLetter),
            "widescreen-16x9" | "widescreen" | "16x9" => Ok(Self::Widescreen16x9),
            _ => Err(format!(
                "unknown page size {name:?} (registry: {})",
                Self::NAMES.join(", ")
            )),
        }
    }

    /// Registry entry whose dimensions match `width` × `height` within `epsilon` points.
    #[must_use]
    pub fn matching_dimensions(width: f32, height: f32, epsilon: f32) -> Option<Self> {
        Self::all().iter().copied().find(|size| {
            let (w, h) = size.dimensions();
            (w - width).abs() <= epsilon && (h - height).abs() <= epsilon
        })
    }
}

impl Serialize for PageSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PageSize {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Document mode axis: type rhythm + pagination policy (not page size).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocMode {
    /// Technical prose — Sans, compact leading, no forced H1 breaks.
    Print,
    /// Literary / beta-reader — Serif, double-spaced, H1 page breaks.
    Manuscript,
    /// Slide deck — large type, one slide per page.
    Deck,
    /// Resume / CV — dense sans, tight margins, Letter page.
    Resume,
}

impl DocMode {
    /// Default uniform margin for this mode (margin axis, coupled in MVP ids).
    const fn default_margin(self) -> f32 {
        match self {
            Self::Print => 72.0,
            Self::Manuscript => 96.0,
            Self::Deck => 40.0,
            // ~0.25 in — matches typical one-column CV margins.
            Self::Resume => 18.0,
        }
    }

    /// `(body_size, leading_factor, code_size, serif_body, force_h1, is_deck)`.
    const fn type_rhythm(self) -> (f32, f32, f32, bool, bool, bool) {
        match self {
            Self::Print => (11.0, 1.4, 9.0, false, false, false),
            Self::Manuscript => (12.0, 2.0, 10.0, true, true, false),
            Self::Deck => (22.0, 1.35, 16.0, false, false, true),
            // LaTeX CV: `\fontsize{9.5pt}{11.5pt}` → leading factor 11.5/9.5.
            Self::Resume => (9.5, 11.5 / 9.5, 8.0, false, false, false),
        }
    }
}

/// Exact point equality. Signed zeroes compare equal; distinct `NaN` payloads do not.
fn same_pt(left: f32, right: f32) -> bool {
    let left = left.to_bits();
    let right = right.to_bits();
    left == right
        || (left == 0.0_f32.to_bits() && right == (-0.0_f32).to_bits())
        || (left == (-0.0_f32).to_bits() && right == 0.0_f32.to_bits())
}

/// Compose metrics from orthogonal axes (used by coupled profile ids).
fn compose(mode: DocMode, page: PageSize, margin: f32) -> ProfileMetrics {
    let (page_w, page_h) = page.dimensions();
    let (body_size, lead_f, code_size, serif_body, force_h1_page_break, is_deck) =
        mode.type_rhythm();
    ProfileMetrics {
        page_w,
        page_h,
        margin,
        margin_left: margin,
        margin_right: margin,
        margin_top: margin,
        margin_bottom: margin,
        body_size,
        body_leading: body_size * lead_f,
        code_size,
        serif_body,
        force_h1_page_break,
        is_deck,
        dense_headings: matches!(mode, DocMode::Resume),
    }
}

fn compose_default(mode: DocMode, page: PageSize) -> ProfileMetrics {
    compose(mode, page, mode.default_margin())
}

/// Resolve metrics for a known profile id.
///
/// # Errors
///
/// Returns [`WeaveError::UnsupportedProfile`] for unknown name/version.
pub fn resolve_metrics(profile: &PrintProfileId) -> Result<ProfileMetrics, WeaveError> {
    match (profile.name.as_str(), profile.version) {
        ("print", 0) => Ok(compose_default(DocMode::Print, PageSize::A4)),
        ("print-letter", 0) => Ok(compose_default(DocMode::Print, PageSize::UsLetter)),
        ("manuscript", 0) => Ok(compose_default(DocMode::Manuscript, PageSize::UsLetter)),
        ("deck", 0) => Ok(compose_default(DocMode::Deck, PageSize::Widescreen16x9)),
        ("resume", 0) => Ok(compose_default(DocMode::Resume, PageSize::UsLetter)),
        _ => Err(WeaveError::UnsupportedProfile {
            name: profile.name.clone(),
            version: profile.version,
        }),
    }
}

/// Heading size for a profile (shared scale; manuscript bumps body only).
#[must_use]
pub fn heading_size(level: u8, metrics: &ProfileMetrics) -> f32 {
    let base: f32 = if metrics.dense_headings {
        match level {
            1 => 18.0,
            2 => 11.5,
            3 => 10.0,
            _ => 9.5,
        }
    } else {
        match level {
            1 => 18.0,
            2 => 14.0,
            3 => 12.0,
            _ => 11.0,
        }
    };
    // Manuscript keeps display sizes close to print but not smaller than body.
    base.max(metrics.body_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::PrintProfileId;

    #[test]
    fn manuscript_v0_literary_metrics() {
        let m = resolve_metrics(&PrintProfileId::manuscript_v0()).expect("manuscript@0");
        assert_eq!((m.page_w, m.page_h), PageSize::UsLetter.dimensions());
        assert_eq!(m.margin, 96.0);
        assert_eq!(m.body_size, 12.0);
        assert_eq!(m.body_leading, 24.0);
        assert!(m.serif_body);
        assert!(m.force_h1_page_break);
        assert!(!m.is_deck);
        assert_eq!(m.margin_left, m.margin);
        assert_eq!(m.margin_right, m.margin);
        assert_eq!(m.margin_top, m.margin);
        assert_eq!(m.margin_bottom, m.margin);
    }

    #[test]
    fn page_size_registry_names_round_trip() {
        for size in PageSize::all() {
            assert_eq!(PageSize::parse(size.as_str()).unwrap(), *size);
            let (w, h) = size.dimensions();
            assert_eq!(PageSize::matching_dimensions(w, h, 0.5), Some(*size));
        }
        assert_eq!(PageSize::parse("Letter").unwrap(), PageSize::UsLetter);
        assert_eq!(PageSize::parse("US_Letter").unwrap(), PageSize::UsLetter);
        assert_eq!(PageSize::parse("ISO-A4").unwrap(), PageSize::A4);
        let err = PageSize::parse("tabloid").unwrap_err();
        assert!(err.contains("tabloid"), "{err}");
        assert!(err.contains("letter"), "{err}");
        assert!(err.contains("a4"), "{err}");
    }

    #[test]
    fn print_and_print_letter_share_mode_differ_by_page() {
        let a4 = resolve_metrics(&PrintProfileId::print_v0()).expect("print@0");
        let letter = resolve_metrics(&PrintProfileId::print_letter_v0()).expect("print-letter@0");
        assert_eq!((a4.page_w, a4.page_h), PageSize::A4.dimensions());
        assert_eq!(
            (letter.page_w, letter.page_h),
            PageSize::UsLetter.dimensions()
        );
        assert_eq!(a4.body_size, letter.body_size);
        assert_eq!(a4.body_leading, letter.body_leading);
        assert_eq!(a4.margin, letter.margin);
        assert_eq!(a4.serif_body, letter.serif_body);
        assert_eq!(a4.force_h1_page_break, letter.force_h1_page_break);
        assert!(!a4.is_deck && !letter.is_deck);
    }

    #[test]
    fn compose_is_orthogonal() {
        let m = compose(DocMode::Print, PageSize::UsLetter, 72.0);
        assert_eq!((m.page_w, m.page_h), PageSize::UsLetter.dimensions());
        assert_eq!(m.body_size, 11.0);
        assert!(!m.force_h1_page_break);
        assert!(!m.dense_headings);
    }

    #[test]
    fn resume_v0_letter_tight_dense() {
        let m = resolve_metrics(&PrintProfileId::resume_v0()).expect("resume@0");
        assert_eq!((m.page_w, m.page_h), PageSize::UsLetter.dimensions());
        assert_eq!(m.margin, 18.0);
        assert_eq!(m.body_size, 9.5);
        assert!((m.body_leading - 11.5).abs() < 0.01);
        assert!(m.dense_headings);
        assert!(!m.serif_body);
        assert!(!m.force_h1_page_break);
        assert!(!m.is_deck);
        assert_eq!(heading_size(1, &m), 18.0);
        assert_eq!(heading_size(2, &m), 11.5);
    }
}
