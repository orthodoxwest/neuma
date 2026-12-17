<p align="center">
  <img src="https://raw.githubusercontent.com/orthodoxwest/neuma/main/docs/images/hero.svg" width="100%" alt="The introit Puer natus est in square notation, engraved by neuma: a drop-cap P with its annotation, four-line staves, neumes, bars, a custos at the end of the first line and the Latin text under the notes">
</p>

# neuma

The engine of [neuma](https://github.com/orthodoxwest/neuma): it reads
[GABC](https://gregorio-project.github.io/gabc/), the text format of the Gregorio project, and
engraves Gregorian chant in square notation, in Gregorio's style, that reflows to any width.
A layout comes out as SVG, as a renderer-neutral display list of glyphs, rectangles and text,
and as a timeline with the position, pitch and duration of every note. The same engine, with
the same line breaks and coordinates, runs in the browser and on iOS and Android.

Create a `Chant` once, then lay it out at each new width. `Chant::update` reuses
unchanged engraving after an edit. For indexing without layout, `summarize` extracts
typed headers, incipit, searchable lyrics, pitch range and duration.

```toml
[dependencies]
neuma = { git = "https://github.com/orthodoxwest/neuma" }
```

```rust
use neuma::{Chant, ChantOptions, Hyphens};

let options = ChantOptions::default()
    .with_hyphens(Hyphens::EverySyllable)
    .with_phrase_lines(true);
let chant = Chant::with_options("(c4) Al(f)le(gf)lú(gh)ia.(g.) (::)", options);
assert!(chant.diagnostics().is_empty());

for width in [360.0, 720.0] {
    let layout = chant.layout(width);
    assert!(layout.svg().starts_with("<svg"));
    let first = &layout.timeline().notes[0];
    assert_eq!(layout.note_at(first.cx, first.cy), Some(first.id));
}
```

## GABC and engraving

Use `g@h` to fuse two notes or `@[gihg]` for a group. `<alt>…</alt>` sets text above
the staff, `~` ties lyric syllables with an undertie and `<eu>…</eu>` keeps the ending
together at its natural spacing. The default `Initial::Auto` reads `initial-style:`
and falls back to one staff. A mid-line clef change gets a custos in the old clef
when the upcoming pitch fits. See [GABC coverage](https://github.com/orthodoxwest/neuma/blob/main/docs/DESIGN.md#gabc-coverage)
for note shapes, signs and placement modifiers.

Run `cargo doc -p neuma --open` to explore the options, the display list, the
coordinate system and the pipeline under `Chant`. Every diagnostic code is listed in
[docs/diagnostics.md](https://github.com/orthodoxwest/neuma/blob/main/docs/diagnostics.md).

## Features

| Feature | Default | What it adds |
| --- | --- | --- |
| `svg` | yes | `Layout::svg` and the SVG writer |
| `fonts` | yes | both built-in EB Garamond metrics tables (`font-google` and `font-garamond12`) |
| `font-google` | through `fonts` | the table for the EB Garamond Google Fonts serves (about 45 KB) |
| `font-garamond12` | through `fonts` | the table for the EB Garamond 12 release (about 24 KB) |
| `json` | no | `neuma::json`: the outputs as the JSON the browser module and the CLI give |

The crate has no dependencies. With one font feature, both font choices use that table.
Without either, measurements are approximate unless you provide a `TextMeasure`.
[neuma-metrics](https://github.com/orthodoxwest/neuma/tree/main/crates/neuma-metrics)
builds an `NMET` v2 table for your own font. The renderer supplies the font itself.

## Related crates

- [neuma-tones](https://github.com/orthodoxwest/neuma/tree/main/crates/neuma-tones): psalm tones, and English psalm text
  pointed automatically and set to them.
- [neuma-cli](https://github.com/orthodoxwest/neuma/tree/main/crates/neuma-cli): the `neuma` command.
- The browser module and the Swift and Kotlin bindings are built from the
  [repository](https://github.com/orthodoxwest/neuma/blob/main/README.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-MIT))

at your option. [NOTICE](https://github.com/orthodoxwest/neuma/blob/main/NOTICE) credits the work neuma builds on, with its licenses.
