# ariadnes-weave

[![Crates.io](https://img.shields.io/crates/v/ariadnes-weave.svg)](https://crates.io/crates/ariadnes-weave)
[![docs.rs](https://img.shields.io/docsrs/ariadnes-weave)](https://docs.rs/ariadnes-weave)
![Build](https://github.com/Latka-Industries/ariadnes-weave/workflows/Build/badge.svg)
![Rust](https://img.shields.io/badge/rust-1.95-orange.svg)

Native deterministic print engine for [Tessera](https://github.com/Latka-Industries/tessera):
**print IR → PDF**.

HTML preview stays Tessera’s browser path. Native PDF is this crate: the same
document + print profile yields the same layout (see Tessera `docs/print_ir.md`
/ D21). A curated CSS subset (`parse_css`) lowers `@page` and a handful of
element rules into the same knobs — no Chromium.

Consumers: Tessera `0.3` (`--features native-pdf`) depends on this crate from
crates.io. Local suite work can still path-dep when cutting paired releases.

## Status

**Prose + structure emit** via `emit_pdf` / `emit_pdf_with`:

- Blocks: `Heading` / `Paragraph` / `List` / `Code` / `Quote` / `Callout` /
  `Break` / `Table` / `Figure` / `Row` / `TocEntry` / `Columns` / `Note` /
  `Slide` / `Math` / `Layout` (`place` / `vspace` / `rule`)
- Long-doc print (THI-316 / 398 / 409 / 410 / 385 / 412–415 / 435): page chrome
  (`{page}` / `{page_roman}` / `{pages}` / `{title}` / `{heading}`; optional
  even-page `align_even` / `format_even`; `[numbers].style` arabic/roman);
  per-block `text_align`; `Note` footnotes/endnotes; `Callout` titled band
  (one paint for theorem/definition and callout/Q&A); pack `[body].line_numbers`
  gutter per column (off by default); ASCII hyphenation + widow/orphan knobs;
  in-doc `TocEntry`; native PDF `/Outlines`; multi-column body flow (headings,
  titled bands, math, and tables stay in-column; figures still span);
  figure/table `dest_id` stamps for LOF/LOT; optional `Heading.body_size`
  (PDF points) for per-section body type from that heading through the next
  same-or-higher-level heading (absent → profile body size; THI-435);
  optional `leading_milli` / `space_before_pt` / `space_after_pt` on that
  same heading for section line height and paragraph, list, and quote gaps
  (absent leading still scales with the size ratio; a nested heading inherits
  unset spacing; THI-811, **0.2.20**);
  mid-doc `TextRun.size_milli_pt` (THI-713); pack `[page.setup]` for margins
  (uniform and per-side), `page_size`, footer inset / page-number format and
  align, `body_pt` / `leading_factor` / paragraph spacing (THI-722 / THI-763);
  CSS subset → those knobs (`src/css`, THI-767)
- Faces: Liberation Sans (R/B/I/BI), Serif (R/B/I/BI) for `manuscript@0`, Mono
  for `code`; optional Font Awesome Free behind `--features icons`; optional
  sealed CJK / emoji subsets behind `--features cjk` / `emoji` (script fallback)
- Host fonts: pin TTFs on `EmitOptions` and select with `TextRun::face` /
  `TextRun::pinned` (`FaceRef` / `FontBag`); optional `--features os-fonts` +
  `FontResolveMode::OsWithFallback` for OS lookup with Liberation fallback
- Shaping: `rustybuzz` + Type0 / CIDFontType2 / Identity-H; `subsetter` for
  used glyphs only
- Profiles: `print@0` (A4 prose), `print-letter@0` (US Letter prose),
  `resume@0` (dense Letter CV), `manuscript@0` (Letter, double-spaced, H1 page
  breaks — [literary unfolding](docs/decisions/D-literary-unfolding.md)),
  `deck@0` (16:9); axes in [`docs/profiles.md`](docs/profiles.md) /
  [D-print-profile-axes](docs/decisions/D-print-profile-axes.md)
- Layout knobs: named optical defaults in `defaults/*.toml` (prose / table /
  deck / math / page), overridable via `EmitOptions.layout`; pack
  `[page.setup]` for document margin / body size / leading (THI-722); quote
  body italic by default (`[quote].italic`); figure captions via `[caption]`
  (`italic`, `size_factor` vs body, `gap_after`); figure horizontal band via
  `[figure].align` / `[figure].max_width_factor` / `[figure].title_align` /
  `title_text_align` and `[caption].band` / `text_align` (`left` / `center` /
  `right` / `justify` / `follow`) / `overflow`; body
  `[paragraph].text_align`; `[wrap]` hyphenate / orphans / widows;
  `[body_columns].gap`; `[header]` / `[footer]` chrome tokens; optional
  `#RGB`/`#RRGGBB`
  fills for `[text]` / `[quote]` / `[caption]` / `[cite]` plus
  `[cite].underline`, `[link].underline` (default off), and per-run
  `InlineStyle.underline`; optional category
  `font` pin ids (same namespace as `TextRun.face`); dump with
  `cargo run --example dump_knobs` — see
  [`docs/layout-knobs.md`](docs/layout-knobs.md)
- Forced page breaks + keep-with-next; deterministic emit (sorted font object
  order + SHA-256 fixtures in `tests/determinism.rs`)
- `Table` → drawn grid + wrapped cells; `Figure` → PNG/JPEG XObject
  (`Flow` / `FloatNear` glue; title on figure; `[figure].align` /
  `max_width_factor` / `title_align`; caption `band` / `overflow`);
  `Slide` → one page with `layout_id` templates (`title-body`,
  `two-column`, …); `Math` → structured layout for
  `\frac`, `\bar`, multi-char scripts, `matrix`/`pmatrix`/`bmatrix`, and display
  under/over limits on `\sum`/`\prod`/…; `\int` keeps side limits (not full TeX).
  Deferred until a fixture needs them: `align`/`cases`, stretchy `\left`/`\right`,
  `\operatorname` (THI-385).

Not yet: sidenotes / perfect TeX footnote algorithms, full TeX/MathML, OS font
collection/CFF polish, full-coverage CJK/emoji packs (only tiny sealed subsets
behind features), color-emoji PDF paint.

| Later                                           | Where                                                                   |
| ----------------------------------------------- | ----------------------------------------------------------------------- |
| OS font scan polish / collections / CFF         | [THI-311](https://linear.app/thicclatka/issue/THI-311)                  |
| Larger / regional sealed CJK packs; color emoji | follow-ons under [THI-308](https://linear.app/thicclatka/issue/THI-308) |

**Bricks:** `pdf-writer` + `rustybuzz` + `ttf-parser`. Fonts under `fonts/`
(Liberation + optional FA / CJK / emoji; see [`docs/fonts.md`](docs/fonts.md)).
Not cosmic-text / krilla for v0.

**Font packs:** default sealed set = Liberation sans/serif/mono. Opt in with
`--features icons` for Font Awesome Free (`FaceId::Icon*`), `--features cjk` for
`FaceId::CjkSans`, `--features emoji` for `FaceId::Emoji`. Tessera may expose
these as `weave-icons` / `weave-cjk` / `weave-emoji`. Script fallback uses sealed
CJK/emoji when the primary face lacks a glyph. Host/GUI faces use pins; OS lookup
is behind `--features os-fonts`.

```bash
mise trust   # rust 1.95 via .mise.toml
cargo test
cargo test --features icons
cargo test --features cjk,emoji
cargo clippy --all-targets -- -D warnings
cargo run --example prose
mise samples   # regenerates tmp/*.pdf (prose, math, layout flush, caption/figure spotchecks, …)
```

CI (`.github/workflows/ci.yml`, same layout as Tessera): fmt / clippy / test on
Ubuntu · macOS · Windows (+ `--features icons`, `cjk`, `emoji`), plus an MSRV
`cargo check` on 1.95. Path filters skip docs-only pushes. SHA-256 fixtures live in
`tests/determinism.rs`.

**Release:** push a `v*` tag that matches `Cargo.toml` (e.g. `v0.2.17`).
`.github/workflows/release.yml` publishes a GitHub Release (not a draft) with
generated notes and `cargo publish --locked` to crates.io. `workflow_dispatch`
from a branch does not publish.

**Pinned transitive:** `zune-core = "=0.5.1"` (via `image` → `zune-jpeg`).
`zune-core` 0.5.2 emptied the stub `warn!` macro; `zune-jpeg` ≤0.5.15 still
calls it as an expression (missing `;`), so a plain `cargo update` can break
the build until upstream ships a fixed `zune-jpeg`. Do not bump past 0.5.1
without checking that JPEG decode still compiles.

## API

```rust
use ariadnes_weave::{
    emit_pdf, emit_pdf_with, BreakHint, EmitOptions, HeadingSection, ListItem, PrintBlock,
    PrintDocument, PrintMeta, PrintProfileId, TextRun,
};

// emit_pdf(&doc) == emit_pdf_with(&doc, &EmitOptions::bundled_only())
// Pin a host-loaded TTF:
//   let opts = EmitOptions::bundled_only().with_pinned_face("ui", ttf_bytes);
//   TextRun::pinned("…", "ui")  // or TextRun { face: Some("ui".into()), … }

let doc = PrintDocument {
    meta: PrintMeta {
        title: "Hello".into(),
        doc_kind: "note".into(),
        language: None,
        source_doc_id: None,
    },
    profile: PrintProfileId::print_v0(),
    blocks: vec![
        // 14 pt section, leading 1.15, 12 pt before / 8 pt after paragraphs, lists, and quotes:
        // PrintBlock::heading_section(1, runs, BreakHint::None, None, HeadingSection {
        //     body_size: Some(14), leading_milli: Some(1150),
        //     space_before_pt: Some(12), space_after_pt: Some(8),
        // })
        PrintBlock::heading(1, vec![TextRun::plain("Title")], BreakHint::None),
        PrintBlock::Paragraph {
            runs: vec![TextRun::plain("Body.")],
            indent: 0,
            text_align: None,
            leading_milli: None,
            space_before_pt: None,
            space_after_pt: None,
        },
        PrintBlock::List {
            ordered: false,
            items: vec![ListItem {
                runs: vec![TextRun::plain("Item")],
                children: vec![],
            }],
            indent: 0,
            text_align: None,
            leading_milli: None,
            space_before_pt: None,
            space_after_pt: None,
        },
    ],
};
let pdf: Vec<u8> = emit_pdf(&doc)?;
assert!(pdf.starts_with(b"%PDF-"));
```

## License

Dual-licensed under MIT or Apache-2.0.
