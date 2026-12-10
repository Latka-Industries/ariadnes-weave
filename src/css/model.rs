//! Style IR produced by the CSS subset parser.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::knobs::{HexColor, TextAlign};
use crate::profile::PageSize;

/// Failure while parsing the supported CSS subset.
///
/// Unsupported selectors, at-rules, properties, and values are errors. Nothing
/// in the offending rule is applied.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("CSS parse error at line {line}, column {column}: {message}")]
pub struct CssError {
    /// 1-based line.
    pub line: usize,
    /// 1-based column.
    pub column: usize,
    /// What was rejected, including the supported alternative when there is one.
    pub message: String,
}

impl CssError {
    pub(super) fn new(line: usize, column: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            column,
            message: message.into(),
        }
    }
}

/// A supported construct that was kept on the style IR but does not change layout.
///
/// Callers must surface these. The parser never drops a recognized property silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssWarning {
    /// 1-based line of the declaration.
    pub line: usize,
    /// 1-based column of the declaration.
    pub column: usize,
    /// Selector, property, and why it has no layout effect.
    pub message: String,
}

/// Parsed subset stylesheet.
///
/// [`Self::apply`](crate::css::CssStylesheet::apply) writes this into profile
/// metrics and layout knobs. Fields stay public so tests and hosts can inspect
/// the lowering without emitting a PDF.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CssStylesheet {
    /// `@page` size and margins. Later `@page` rules override earlier ones per property.
    pub page: CssPage,
    /// Element rules. Later declarations override earlier ones for the same property.
    pub elements: BTreeMap<CssElement, CssElementStyle>,
    /// Recognized properties that do not change weave layout or paint.
    pub warnings: Vec<CssWarning>,
}

/// `@page` box. Only registry sizes and physical margins.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CssPage {
    /// Named page size from [`PageSize`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<PageSize>,
    /// Top margin in PDF points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_top: Option<f32>,
    /// Right margin in PDF points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_right: Option<f32>,
    /// Bottom margin in PDF points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_bottom: Option<f32>,
    /// Left margin in PDF points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_left: Option<f32>,
}

/// Element selectors the subset accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum CssElement {
    /// `body`
    Body,
    /// `p`
    Paragraph,
    /// `h1`
    H1,
    /// `h2`
    H2,
    /// `h3`
    H3,
    /// `h4`
    H4,
    /// `h5`
    H5,
    /// `h6`
    H6,
    /// `blockquote`
    Blockquote,
    /// `code`
    Code,
    /// `table`
    Table,
}

impl CssElement {
    /// CSS selector text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Paragraph => "p",
            Self::H1 => "h1",
            Self::H2 => "h2",
            Self::H3 => "h3",
            Self::H4 => "h4",
            Self::H5 => "h5",
            Self::H6 => "h6",
            Self::Blockquote => "blockquote",
            Self::Code => "code",
            Self::Table => "table",
        }
    }

    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            "body" => Some(Self::Body),
            "p" => Some(Self::Paragraph),
            "h1" => Some(Self::H1),
            "h2" => Some(Self::H2),
            "h3" => Some(Self::H3),
            "h4" => Some(Self::H4),
            "h5" => Some(Self::H5),
            "h6" => Some(Self::H6),
            "blockquote" => Some(Self::Blockquote),
            "code" => Some(Self::Code),
            "table" => Some(Self::Table),
            _ => None,
        }
    }

    pub(super) fn from_level(level: u8) -> Option<Self> {
        match level {
            1 => Some(Self::H1),
            2 => Some(Self::H2),
            3 => Some(Self::H3),
            4 => Some(Self::H4),
            5 => Some(Self::H5),
            6 => Some(Self::H6),
            _ => None,
        }
    }

    /// Page fill is the only background weave paints.
    pub(super) fn paints_background(self) -> bool {
        matches!(self, Self::Body)
    }

    pub(super) fn applies_margin(self, side: Side) -> bool {
        match self {
            Self::Body => true,
            Self::Paragraph => side != Side::Right,
            Self::H1 | Self::H2 | Self::H3 | Self::H4 | Self::H5 | Self::H6 => side == Side::Bottom,
            Self::Blockquote => side == Side::Left,
            Self::Table => side == Side::Bottom,
            Self::Code => false,
        }
    }

    pub(super) fn applies_padding(self, side: Side) -> bool {
        match self {
            Self::Blockquote => side == Side::Left,
            Self::Table => true,
            _ => false,
        }
    }
}

/// One side of a CSS box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub(super) const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }
}

/// Declarations captured for one element. Unset fields were not in the stylesheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CssElementStyle {
    /// `font-family` list, first family first.
    pub font_family: Option<CssFontFamily>,
    /// `font-size`.
    pub font_size: Option<CssFontSize>,
    /// `line-height`.
    pub line_height: Option<CssLineHeight>,
    /// `color` (`#RGB` / `#RRGGBB`).
    pub color: Option<HexColor>,
    /// `background`. Painted only for [`CssElement::Body`].
    pub background: Option<HexColor>,
    /// `margin` / `margin-*` in PDF points.
    pub margin: CssSides,
    /// `padding` / `padding-*` in PDF points.
    pub padding: CssSides,
    /// `border` shorthand pieces. Weave does not stroke element borders.
    pub border: Option<CssBorder>,
    /// `text-align`.
    pub text_align: Option<TextAlign>,
}

/// `font-family` names with quotes removed. Generics stay as written (`serif`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssFontFamily {
    /// Author order. The first name is the one weave tries to honor.
    pub names: Vec<String>,
}

/// `font-size` before it is resolved against the current body size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CssFontSize {
    /// Absolute points (`12pt`, `0.2in`, `16px`, …).
    Pt(f32),
    /// Relative to the body size after `body` / `p` font-size is applied.
    Em(f32),
    /// Percent of the body size (`120%` → `1.2`).
    Percent(f32),
}

/// `line-height`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CssLineHeight {
    /// Unitless factor (`1.4`).
    Factor(f32),
    /// Absolute length, converted to a factor of the element's font size at apply time.
    Pt(f32),
}

/// Four optional sides, in PDF points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CssSides {
    /// Top.
    pub top: Option<f32>,
    /// Right.
    pub right: Option<f32>,
    /// Bottom.
    pub bottom: Option<f32>,
    /// Left.
    pub left: Option<f32>,
}

impl CssSides {
    pub(super) fn set(&mut self, side: Side, value: f32) {
        match side {
            Side::Top => self.top = Some(value),
            Side::Right => self.right = Some(value),
            Side::Bottom => self.bottom = Some(value),
            Side::Left => self.left = Some(value),
        }
    }

    pub(super) fn get(self, side: Side) -> Option<f32> {
        match side {
            Side::Top => self.top,
            Side::Right => self.right,
            Side::Bottom => self.bottom,
            Side::Left => self.left,
        }
    }
}

/// Pieces of a `border` shorthand. Stored even though element borders are not painted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CssBorder {
    /// Border thickness in PDF points.
    pub width_pt: Option<f32>,
    /// `#RGB` / `#RRGGBB` border color.
    pub color: Option<HexColor>,
    /// Style keyword (`solid`, `dashed`, `none`, …).
    pub style: Option<String>,
}

/// Properties an element rule may name. Anything else is a [`CssError`].
pub(super) const ELEMENT_PROPERTIES: &[&str] = &[
    "font-family",
    "font-size",
    "line-height",
    "color",
    "background",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "border",
    "border-width",
    "border-color",
    "border-style",
    "text-align",
];

pub(super) const PAGE_PROPERTIES: &[&str] = &[
    "size",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
];
