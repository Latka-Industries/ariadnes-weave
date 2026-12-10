//! Tokenizer and parser for the documented CSS subset.

use super::model::{
    CssBorder, CssElement, CssElementStyle, CssError, CssFontFamily, CssFontSize, CssLineHeight,
    CssPage, CssSides, CssStylesheet, CssWarning, ELEMENT_PROPERTIES, PAGE_PROPERTIES, Side,
};
use crate::knobs::{HexColor, TextAlign};
use crate::profile::PageSize;

pub(super) fn parse(css: &str) -> Result<CssStylesheet, CssError> {
    let tokens = tokenize(css)?;
    let mut parser = Parser {
        tokens: &tokens,
        index: 0,
    };
    parser.parse_stylesheet()
}

struct Token {
    kind: TokenKind,
    line: usize,
    column: usize,
}

enum TokenKind {
    Ident(String),
    String(String),
    Number(f32),
    Dimension(f32, String),
    Percent(f32),
    Hash(String),
    At(String),
    Comma,
    Colon,
    Semi,
    LBrace,
    RBrace,
    Bang,
}

struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl Parser<'_> {
    fn parse_stylesheet(&mut self) -> Result<CssStylesheet, CssError> {
        let mut sheet = CssStylesheet::default();
        while let Some(token) = self.peek() {
            match &token.kind {
                TokenKind::At(name) => {
                    let at = name.to_ascii_lowercase();
                    let line = token.line;
                    let column = token.column;
                    self.bump();
                    if at != "page" {
                        return Err(CssError::new(
                            line,
                            column,
                            format!("unsupported at-rule `@{at}` (only @page is supported)"),
                        ));
                    }
                    self.parse_page(&mut sheet)?;
                }
                TokenKind::Ident(_) => self.parse_rule(&mut sheet)?,
                TokenKind::Hash(_) => {
                    return Err(self.err_here("id selectors are not supported"));
                }
                TokenKind::Colon => {
                    return Err(
                        self.err_here("pseudo-classes and pseudo-elements are not supported")
                    );
                }
                TokenKind::Bang => {
                    return Err(self.err_here("`!important` is not supported"));
                }
                _ => {
                    return Err(self.err_here(
                        "expected an element selector (`body`, `p`, `h1`–`h6`, `blockquote`, `code`, `table`) or @page",
                    ));
                }
            }
        }
        Ok(sheet)
    }

    fn parse_page(&mut self, sheet: &mut CssStylesheet) -> Result<(), CssError> {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::LBrace) => {}
            Some(_) => {
                return Err(self.err_here(
                    "only a bare @page rule is supported (no :first, :left, or named pages)",
                ));
            }
            None => return Err(self.err_eof("expected `{` after @page")),
        }
        self.expect_lbrace()?;
        while !self.at_rbrace() {
            if self.peek().is_none() {
                return Err(self.err_eof("unclosed @page block"));
            }
            let (prop, value, line, column) = self.parse_declaration()?;
            let prop = prop.to_ascii_lowercase();
            if !PAGE_PROPERTIES.contains(&prop.as_str()) {
                return Err(CssError::new(
                    line,
                    column,
                    format!(
                        "property `{prop}` is not supported on @page (supported: {})",
                        PAGE_PROPERTIES.join(", ")
                    ),
                ));
            }
            self.apply_page_decl(sheet, &prop, &value, line, column)?;
            self.eat_semi();
        }
        self.bump();
        Ok(())
    }

    fn apply_page_decl(
        &self,
        sheet: &mut CssStylesheet,
        prop: &str,
        value: &[Token],
        line: usize,
        column: usize,
    ) -> Result<(), CssError> {
        match prop {
            "size" => {
                sheet.page.size = Some(parse_page_size(value, line, column)?);
            }
            "margin" => {
                let sides = parse_box(value, line, column)?;
                assign_page_margins(&mut sheet.page, sides);
            }
            "margin-top" => sheet.page.margin_top = Some(parse_one_length(value, line, column)?),
            "margin-right" => {
                sheet.page.margin_right = Some(parse_one_length(value, line, column)?);
            }
            "margin-bottom" => {
                sheet.page.margin_bottom = Some(parse_one_length(value, line, column)?);
            }
            "margin-left" => sheet.page.margin_left = Some(parse_one_length(value, line, column)?),
            _ => {
                return Err(CssError::new(
                    line,
                    column,
                    format!("property `{prop}` is not supported on @page"),
                ));
            }
        }
        Ok(())
    }

    fn parse_rule(&mut self, sheet: &mut CssStylesheet) -> Result<(), CssError> {
        let selectors = self.parse_selectors()?;
        self.expect_lbrace()?;
        let mut decls = Vec::new();
        while !self.at_rbrace() {
            if self.peek().is_none() {
                return Err(self.err_eof("unclosed rule block"));
            }
            decls.push(self.parse_declaration()?);
            self.eat_semi();
        }
        self.bump();
        for element in selectors {
            let style = sheet.elements.entry(element).or_default();
            for (prop, value, line, column) in &decls {
                apply_element_decl(
                    style,
                    element,
                    prop,
                    value,
                    *line,
                    *column,
                    &mut sheet.warnings,
                )?;
            }
        }
        Ok(())
    }

    fn parse_selectors(&mut self) -> Result<Vec<CssElement>, CssError> {
        let mut out = Vec::new();
        loop {
            let token = self
                .peek()
                .ok_or_else(|| self.err_eof("expected a selector"))?;
            let TokenKind::Ident(name) = &token.kind else {
                return Err(self.err_here(
                    "only element selectors are supported (`body`, `p`, `h1`–`h6`, `blockquote`, `code`, `table`)",
                ));
            };
            let name = name.to_ascii_lowercase();
            let line = token.line;
            let column = token.column;
            let Some(element) = CssElement::parse(&name) else {
                return Err(CssError::new(
                    line,
                    column,
                    format!(
                        "unsupported selector `{name}` (supported: body, p, h1, h2, h3, h4, h5, h6, blockquote, code, table)"
                    ),
                ));
            };
            self.bump();
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Ident(_))) {
                return Err(self.err_here("descendant combinators are not supported"));
            }
            out.push(element);
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                self.bump();
                continue;
            }
            break;
        }
        if out.is_empty() {
            return Err(self.err_here("expected a selector"));
        }
        Ok(out)
    }

    fn parse_declaration(&mut self) -> Result<(String, Vec<Token>, usize, usize), CssError> {
        let token = self
            .peek()
            .ok_or_else(|| self.err_eof("expected a property"))?;
        let TokenKind::Ident(name) = &token.kind else {
            return Err(self.err_here("expected a property name"));
        };
        let name = name.clone();
        let line = token.line;
        let column = token.column;
        self.bump();
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Colon) => {
                self.bump();
            }
            Some(_) => return Err(self.err_here("expected `:` after property name")),
            None => return Err(self.err_eof("expected `:` after property name")),
        }
        let mut value = Vec::new();
        loop {
            match self.peek().map(|t| &t.kind) {
                None => break,
                Some(TokenKind::Semi | TokenKind::RBrace) => break,
                Some(TokenKind::Bang) => {
                    return Err(self.err_here("`!important` is not supported"));
                }
                Some(_) => {
                    value.push(self.bump().expect("peeked"));
                }
            }
        }
        if value.is_empty() {
            return Err(CssError::new(
                line,
                column,
                format!("`{name}` is missing a value"),
            ));
        }
        Ok((name, value, line, column))
    }

    fn expect_lbrace(&mut self) -> Result<(), CssError> {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::LBrace) => {
                self.bump();
                Ok(())
            }
            Some(_) => Err(self.err_here("expected `{`")),
            None => Err(self.err_eof("expected `{`")),
        }
    }

    fn at_rbrace(&self) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokenKind::RBrace))
    }

    fn eat_semi(&mut self) {
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Semi)) {
            self.bump();
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn bump(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index)?;
        self.index += 1;
        Some(Token {
            kind: clone_kind(&token.kind),
            line: token.line,
            column: token.column,
        })
    }

    fn err_here(&self, message: &str) -> CssError {
        let (line, column) = self.here();
        CssError::new(line, column, message)
    }

    fn err_eof(&self, message: &str) -> CssError {
        let (line, column) = self.here();
        CssError::new(line, column, message)
    }

    fn here(&self) -> (usize, usize) {
        self.tokens
            .get(self.index)
            .map(|t| (t.line, t.column))
            .unwrap_or_else(|| {
                self.tokens
                    .last()
                    .map(|t| (t.line, t.column))
                    .unwrap_or((1, 1))
            })
    }
}

fn clone_kind(kind: &TokenKind) -> TokenKind {
    match kind {
        TokenKind::Ident(s) | TokenKind::String(s) | TokenKind::Hash(s) | TokenKind::At(s) => {
            match kind {
                TokenKind::Ident(_) => TokenKind::Ident(s.clone()),
                TokenKind::String(_) => TokenKind::String(s.clone()),
                TokenKind::Hash(_) => TokenKind::Hash(s.clone()),
                TokenKind::At(_) => TokenKind::At(s.clone()),
                _ => unreachable!(),
            }
        }
        TokenKind::Number(n) => TokenKind::Number(*n),
        TokenKind::Dimension(n, unit) => TokenKind::Dimension(*n, unit.clone()),
        TokenKind::Percent(n) => TokenKind::Percent(*n),
        TokenKind::Comma => TokenKind::Comma,
        TokenKind::Colon => TokenKind::Colon,
        TokenKind::Semi => TokenKind::Semi,
        TokenKind::LBrace => TokenKind::LBrace,
        TokenKind::RBrace => TokenKind::RBrace,
        TokenKind::Bang => TokenKind::Bang,
    }
}

fn apply_element_decl(
    style: &mut CssElementStyle,
    element: CssElement,
    prop: &str,
    value: &[Token],
    line: usize,
    column: usize,
    warnings: &mut Vec<CssWarning>,
) -> Result<(), CssError> {
    let prop = prop.to_ascii_lowercase();
    if !ELEMENT_PROPERTIES.contains(&prop.as_str()) {
        return Err(CssError::new(
            line,
            column,
            format!(
                "unsupported property `{prop}` on `{}` (supported: {})",
                element.as_str(),
                ELEMENT_PROPERTIES.join(", ")
            ),
        ));
    }
    match prop.as_str() {
        "font-family" => style.font_family = Some(parse_font_family(value, line, column)?),
        "font-size" => style.font_size = Some(parse_font_size(value, line, column)?),
        "line-height" => style.line_height = Some(parse_line_height(value, line, column)?),
        "color" => style.color = Some(parse_color(value, line, column)?),
        "background" => {
            style.background = Some(parse_color(value, line, column)?);
            if !element.paints_background() {
                warnings.push(unpainted(
                    line,
                    column,
                    format!(
                        "`{}` background is parsed but not painted (only `body` background fills the page)",
                        element.as_str()
                    ),
                ));
            }
        }
        "text-align" => style.text_align = Some(parse_text_align(value, line, column)?),
        "margin" => {
            let sides = parse_box(value, line, column)?;
            warn_unapplied_sides(element, "margin", sides, true, line, column, warnings);
            write_sides(&mut style.margin, sides);
        }
        "padding" => {
            let sides = parse_box(value, line, column)?;
            warn_unapplied_sides(element, "padding", sides, false, line, column, warnings);
            write_sides(&mut style.padding, sides);
        }
        "border" | "border-width" | "border-color" | "border-style" => {
            let piece = parse_border(&prop, value, line, column)?;
            let border = style.border.get_or_insert_with(CssBorder::default);
            if let Some(w) = piece.width_pt {
                border.width_pt = Some(w);
            }
            if let Some(c) = piece.color {
                border.color = Some(c);
            }
            if let Some(s) = piece.style {
                border.style = Some(s);
            }
            warnings.push(unpainted(
                line,
                column,
                format!(
                    "`{}` `{prop}` is parsed but not painted (element borders have no stroke path)",
                    element.as_str()
                ),
            ));
        }
        other if let Some(side) = margin_side(other) => {
            let length = parse_one_length(value, line, column)?;
            let is_margin = other.starts_with("margin");
            let applies = if is_margin {
                element.applies_margin(side)
            } else {
                element.applies_padding(side)
            };
            if !applies {
                warnings.push(unpainted(
                    line,
                    column,
                    format!("`{}` `{other}` is parsed but not applied", element.as_str()),
                ));
            }
            if is_margin {
                style.margin.set(side, length);
            } else {
                style.padding.set(side, length);
            }
        }
        _ => {
            return Err(CssError::new(
                line,
                column,
                format!("unsupported property `{prop}`"),
            ));
        }
    }
    Ok(())
}

fn margin_side(prop: &str) -> Option<Side> {
    match prop {
        "margin-top" | "padding-top" => Some(Side::Top),
        "margin-right" | "padding-right" => Some(Side::Right),
        "margin-bottom" | "padding-bottom" => Some(Side::Bottom),
        "margin-left" | "padding-left" => Some(Side::Left),
        _ => None,
    }
}

fn write_sides(dest: &mut CssSides, src: CssSides) {
    for side in Side::ALL {
        if let Some(value) = src.get(side) {
            dest.set(side, value);
        }
    }
}

fn warn_unapplied_sides(
    element: CssElement,
    prop: &str,
    sides: CssSides,
    margin: bool,
    line: usize,
    column: usize,
    warnings: &mut Vec<CssWarning>,
) {
    for side in Side::ALL {
        if sides.get(side).is_none() {
            continue;
        }
        let applies = if margin {
            element.applies_margin(side)
        } else {
            element.applies_padding(side)
        };
        if !applies {
            warnings.push(unpainted(
                line,
                column,
                format!(
                    "`{}` `{prop}-{name}` is parsed but not applied",
                    element.as_str(),
                    name = side.as_str()
                ),
            ));
        }
    }
}

fn unpainted(line: usize, column: usize, message: String) -> CssWarning {
    CssWarning {
        line,
        column,
        message,
    }
}

fn assign_page_margins(page: &mut CssPage, sides: CssSides) {
    if let Some(v) = sides.top {
        page.margin_top = Some(v);
    }
    if let Some(v) = sides.right {
        page.margin_right = Some(v);
    }
    if let Some(v) = sides.bottom {
        page.margin_bottom = Some(v);
    }
    if let Some(v) = sides.left {
        page.margin_left = Some(v);
    }
}

fn parse_page_size(value: &[Token], line: usize, column: usize) -> Result<PageSize, CssError> {
    match value {
        [
            Token {
                kind: TokenKind::Ident(name),
                ..
            },
        ] => PageSize::parse(name).map_err(|message| CssError::new(line, column, message)),
        [a, b] => {
            let width = token_length(a)?;
            let height = token_length(b)?;
            PageSize::matching_dimensions(width, height, 0.6).ok_or_else(|| {
                CssError::new(
                    line,
                    column,
                    format!(
                        "page size {width}pt × {height}pt is not in the registry ({})",
                        PageSize::NAMES.join(", ")
                    ),
                )
            })
        }
        _ => Err(CssError::new(
            line,
            column,
            format!(
                "unsupported @page size (use a registry name — {} — or two lengths that match one)",
                PageSize::NAMES.join(", ")
            ),
        )),
    }
}

fn parse_font_family(
    value: &[Token],
    line: usize,
    column: usize,
) -> Result<CssFontFamily, CssError> {
    let mut names = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, names: &mut Vec<String>| {
        let name = current.trim().to_string();
        if !name.is_empty() {
            names.push(name);
        }
        current.clear();
    };
    for token in value {
        match &token.kind {
            TokenKind::Comma => flush(&mut current, &mut names),
            TokenKind::Ident(s) => {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(s);
            }
            TokenKind::String(s) => {
                if !current.is_empty() {
                    return Err(CssError::new(
                        token.line,
                        token.column,
                        "font-family names must be separated by commas",
                    ));
                }
                names.push(s.clone());
            }
            _ => {
                return Err(CssError::new(
                    token.line,
                    token.column,
                    "unsupported font-family token",
                ));
            }
        }
    }
    flush(&mut current, &mut names);
    if names.is_empty() {
        return Err(CssError::new(line, column, "font-family is empty"));
    }
    for name in &names {
        if is_rejected_generic(name) {
            return Err(CssError::new(
                line,
                column,
                format!(
                    "unsupported generic font-family `{name}` (supported generics: serif, sans-serif, monospace)"
                ),
            ));
        }
    }
    Ok(CssFontFamily { names })
}

fn is_rejected_generic(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cursive" | "fantasy" | "system-ui" | "ui-sans-serif" | "ui-serif" | "ui-monospace"
    )
}

fn parse_font_size(value: &[Token], line: usize, column: usize) -> Result<CssFontSize, CssError> {
    let [token] = value else {
        return Err(CssError::new(line, column, "font-size expects one length"));
    };
    match &token.kind {
        TokenKind::Percent(n) => Ok(CssFontSize::Percent(*n)),
        TokenKind::Dimension(n, unit) if unit.eq_ignore_ascii_case("em") => Ok(CssFontSize::Em(*n)),
        TokenKind::Ident(word) => Err(CssError::new(
            line,
            column,
            format!("font-size keyword `{word}` is not supported; use a length"),
        )),
        _ => Ok(CssFontSize::Pt(token_length(token)?)),
    }
}

fn parse_line_height(
    value: &[Token],
    line: usize,
    column: usize,
) -> Result<CssLineHeight, CssError> {
    let [token] = value else {
        return Err(CssError::new(
            line,
            column,
            "line-height expects a unitless number or a length",
        ));
    };
    match &token.kind {
        TokenKind::Number(n) if *n > 0.0 => Ok(CssLineHeight::Factor(*n)),
        TokenKind::Ident(word) => Err(CssError::new(
            line,
            column,
            format!("line-height `{word}` is not supported; use a number or a length"),
        )),
        TokenKind::Percent(_) => Err(CssError::new(
            line,
            column,
            "line-height percentages are not supported; use a unitless number or a length",
        )),
        _ => Ok(CssLineHeight::Pt(token_length(token)?)),
    }
}

fn parse_text_align(value: &[Token], line: usize, column: usize) -> Result<TextAlign, CssError> {
    let [
        Token {
            kind: TokenKind::Ident(name),
            ..
        },
    ] = value
    else {
        return Err(CssError::new(
            line,
            column,
            "text-align expects left, center, right, justify, start, or end",
        ));
    };
    match name.to_ascii_lowercase().as_str() {
        "left" | "start" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" | "end" => Ok(TextAlign::Right),
        "justify" => Ok(TextAlign::Justify),
        other => Err(CssError::new(
            line,
            column,
            format!("unsupported text-align `{other}`"),
        )),
    }
}

fn parse_color(value: &[Token], line: usize, column: usize) -> Result<HexColor, CssError> {
    let [token] = value else {
        return Err(CssError::new(line, column, "color expects #RGB or #RRGGBB"));
    };
    match &token.kind {
        TokenKind::Hash(hex) => HexColor::parse(&format!("#{hex}"))
            .map_err(|message| CssError::new(line, column, message)),
        TokenKind::Ident(name) => Err(CssError::new(
            line,
            column,
            format!("named color `{name}` is not supported; use #RGB or #RRGGBB"),
        )),
        _ => Err(CssError::new(line, column, "color expects #RGB or #RRGGBB")),
    }
}

fn parse_border(
    prop: &str,
    value: &[Token],
    line: usize,
    column: usize,
) -> Result<CssBorder, CssError> {
    let mut border = CssBorder::default();
    match prop {
        "border-width" => border.width_pt = Some(parse_one_length(value, line, column)?),
        "border-color" => border.color = Some(parse_color(value, line, column)?),
        "border-style" => {
            let [
                Token {
                    kind: TokenKind::Ident(style),
                    ..
                },
            ] = value
            else {
                return Err(CssError::new(
                    line,
                    column,
                    "border-style expects one keyword",
                ));
            };
            border.style = Some(style.to_ascii_lowercase());
        }
        "border" => {
            for token in value {
                match &token.kind {
                    TokenKind::Hash(hex) => {
                        border.color =
                            Some(HexColor::parse(&format!("#{hex}")).map_err(|message| {
                                CssError::new(token.line, token.column, message)
                            })?);
                    }
                    TokenKind::Ident(style) => {
                        border.style = Some(style.to_ascii_lowercase());
                    }
                    TokenKind::Number(_) | TokenKind::Dimension(_, _) => {
                        border.width_pt = Some(token_length(token)?);
                    }
                    _ => {
                        return Err(CssError::new(
                            token.line,
                            token.column,
                            "unsupported border token (use a width, a style keyword, and/or #RRGGBB)",
                        ));
                    }
                }
            }
        }
        _ => {
            return Err(CssError::new(
                line,
                column,
                format!("unsupported property `{prop}`"),
            ));
        }
    }
    Ok(border)
}

fn parse_box(value: &[Token], line: usize, column: usize) -> Result<CssSides, CssError> {
    let mut lengths = Vec::new();
    for token in value {
        lengths.push(token_length(token)?);
    }
    let sides = match lengths.as_slice() {
        [all] => CssSides {
            top: Some(*all),
            right: Some(*all),
            bottom: Some(*all),
            left: Some(*all),
        },
        [vertical, horizontal] => CssSides {
            top: Some(*vertical),
            right: Some(*horizontal),
            bottom: Some(*vertical),
            left: Some(*horizontal),
        },
        [top, horizontal, bottom] => CssSides {
            top: Some(*top),
            right: Some(*horizontal),
            bottom: Some(*bottom),
            left: Some(*horizontal),
        },
        [top, right, bottom, left] => CssSides {
            top: Some(*top),
            right: Some(*right),
            bottom: Some(*bottom),
            left: Some(*left),
        },
        _ => {
            return Err(CssError::new(
                line,
                column,
                "margin and padding take 1, 2, 3, or 4 lengths",
            ));
        }
    };
    Ok(sides)
}

fn parse_one_length(value: &[Token], line: usize, column: usize) -> Result<f32, CssError> {
    let [token] = value else {
        return Err(CssError::new(line, column, "expected one length"));
    };
    token_length(token)
}

fn token_length(token: &Token) -> Result<f32, CssError> {
    match &token.kind {
        TokenKind::Number(n) if *n == 0.0 => Ok(0.0),
        TokenKind::Number(_) => Err(CssError::new(
            token.line,
            token.column,
            "lengths need a unit (pt, px, in, mm, cm, pc); only 0 may be unitless",
        )),
        TokenKind::Dimension(n, unit) => length_to_pt(*n, unit)
            .map_err(|message| CssError::new(token.line, token.column, message)),
        TokenKind::Percent(_) => Err(CssError::new(
            token.line,
            token.column,
            "percent lengths are not supported here",
        )),
        _ => Err(CssError::new(token.line, token.column, "expected a length")),
    }
}

fn length_to_pt(value: f32, unit: &str) -> Result<f32, String> {
    let pt = match unit.to_ascii_lowercase().as_str() {
        "pt" => value,
        "px" => value * 0.75,
        "in" => value * 72.0,
        "cm" => value * 72.0 / 2.54,
        "mm" => value * 72.0 / 25.4,
        "pc" => value * 12.0,
        "em" => {
            return Err(
                "em lengths are not supported on margin, padding, or border; use pt".into(),
            );
        }
        other => return Err(format!("unsupported length unit `{other}`")),
    };
    if pt.is_finite() {
        Ok(pt)
    } else {
        Err("length is not finite".into())
    }
}

fn tokenize(css: &str) -> Result<Vec<Token>, CssError> {
    let mut tokens = Vec::new();
    let bytes = css.as_bytes();
    let mut i = 0;
    if css.starts_with('\u{feff}') {
        i = '\u{feff}'.len_utf8();
    }
    while i < bytes.len() {
        let ch = css[i..].chars().next().expect("index on char boundary");
        let (line, column) = line_col(css, i);
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '/' {
            if bytes.get(i + 1) == Some(&b'*') {
                i = skip_comment(css, i)?;
                continue;
            }
            return Err(CssError::new(
                line,
                column,
                "unexpected `/` (comments must be /* */)",
            ));
        }
        if ch == '"' || ch == '\'' {
            let (text, next) = read_string(css, i, ch)?;
            tokens.push(Token {
                kind: TokenKind::String(text),
                line,
                column,
            });
            i = next;
            continue;
        }
        if ch == '#' {
            let (hex, next) = read_hash(css, i)?;
            tokens.push(Token {
                kind: TokenKind::Hash(hex),
                line,
                column,
            });
            i = next;
            continue;
        }
        if ch == '.'
            && bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_' || *b == b'-')
        {
            return Err(CssError::new(
                line,
                column,
                "class selectors are not supported",
            ));
        }
        if ch == '*' {
            return Err(CssError::new(
                line,
                column,
                "the universal selector is not supported",
            ));
        }
        if ch == '[' {
            return Err(CssError::new(
                line,
                column,
                "attribute selectors are not supported",
            ));
        }
        if matches!(ch, '>' | '+' | '~') {
            return Err(CssError::new(line, column, "combinators are not supported"));
        }
        if ch == '@' {
            let (name, next) = read_ident(css, i + 1)?;
            if name.is_empty() {
                return Err(CssError::new(line, column, "expected an at-rule name"));
            }
            tokens.push(Token {
                kind: TokenKind::At(name),
                line,
                column,
            });
            i = next;
            continue;
        }
        if is_number_start(css, i) {
            let (token, next) = read_number(css, i)?;
            tokens.push(token);
            i = next;
            continue;
        }
        if is_ident_start(ch) {
            let (name, next) = read_ident(css, i)?;
            if name.starts_with("--") {
                return Err(CssError::new(
                    line,
                    column,
                    "custom properties are not supported",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Ident(name),
                line,
                column,
            });
            i = next;
            continue;
        }
        let kind = match ch {
            ',' => TokenKind::Comma,
            ':' => TokenKind::Colon,
            ';' => TokenKind::Semi,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '!' => TokenKind::Bang,
            other => {
                return Err(CssError::new(
                    line,
                    column,
                    format!("unexpected character `{other}`"),
                ));
            }
        };
        tokens.push(Token { kind, line, column });
        i += ch.len_utf8();
    }
    Ok(tokens)
}

fn skip_comment(css: &str, start: usize) -> Result<usize, CssError> {
    let (line, column) = line_col(css, start);
    let rest = &css[start + 2..];
    match rest.find("*/") {
        Some(rel) => Ok(start + 2 + rel + 2),
        None => Err(CssError::new(line, column, "unclosed comment")),
    }
}

fn read_string(css: &str, start: usize, quote: char) -> Result<(String, usize), CssError> {
    let (line, column) = line_col(css, start);
    let mut out = String::new();
    let mut chars = css[start + quote.len_utf8()..].chars();
    let mut consumed = quote.len_utf8();
    while let Some(ch) = chars.next() {
        consumed += ch.len_utf8();
        if ch == quote {
            return Ok((out, start + consumed));
        }
        if ch == '\\' {
            match chars.next() {
                Some(escaped) => {
                    consumed += escaped.len_utf8();
                    out.push(escaped);
                }
                None => break,
            }
            continue;
        }
        if ch == '\n' {
            break;
        }
        out.push(ch);
    }
    Err(CssError::new(line, column, "unclosed string"))
}

fn read_hash(css: &str, start: usize) -> Result<(String, usize), CssError> {
    let (line, column) = line_col(css, start);
    let rest = &css[start + 1..];
    let hex: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 3 && hex.len() != 6 {
        return Err(CssError::new(
            line,
            column,
            format!("expected #RGB or #RRGGBB, got #{hex}"),
        ));
    }
    let next = start + 1 + hex.len();
    Ok((hex, next))
}

fn read_ident(css: &str, start: usize) -> Result<(String, usize), CssError> {
    let mut end = start;
    for ch in css[start..].chars() {
        if is_ident_char(ch) {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    Ok((css[start..end].to_string(), end))
}

fn read_number(css: &str, start: usize) -> Result<(Token, usize), CssError> {
    let (line, column) = line_col(css, start);
    let bytes = css.as_bytes();
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    let num_start = start;
    let mut seen_dot = false;
    let mut seen_digit = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => {
                seen_digit = true;
                i += 1;
            }
            b'.' if !seen_dot => {
                seen_dot = true;
                i += 1;
            }
            _ => break,
        }
    }
    if !seen_digit {
        return Err(CssError::new(line, column, "expected a number"));
    }
    let lexeme = &css[num_start..i];
    let value: f32 = lexeme
        .parse()
        .map_err(|_| CssError::new(line, column, format!("invalid number `{lexeme}`")))?;
    if bytes.get(i) == Some(&b'%') {
        return Ok((
            Token {
                kind: TokenKind::Percent(value),
                line,
                column,
            },
            i + 1,
        ));
    }
    if i < bytes.len() && is_ident_start(css[i..].chars().next().unwrap_or(' ')) {
        let (unit, next) = read_ident(css, i)?;
        return Ok((
            Token {
                kind: TokenKind::Dimension(value, unit),
                line,
                column,
            },
            next,
        ));
    }
    Ok((
        Token {
            kind: TokenKind::Number(value),
            line,
            column,
        },
        i,
    ))
}

fn is_number_start(css: &str, index: usize) -> bool {
    let bytes = css.as_bytes();
    let mut i = index;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    match bytes.get(i) {
        Some(b'0'..=b'9') => true,
        Some(b'.') => bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit()),
        _ => false,
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '-'
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn line_col(css: &str, index: usize) -> (usize, usize) {
    let prefix = &css[..index];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = prefix
        .rsplit_once('\n')
        .map_or(index, |(_, tail)| tail.len())
        + 1;
    (line, column)
}
