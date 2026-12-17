# neuma-metrics

Builds the font metrics tables the [neuma](https://github.com/orthodoxwest/neuma/tree/main/crates/neuma) chant engine
measures lyrics with. neuma spaces the text under the notes from each glyph's advance and the
kerning between pairs of characters, so its line breaks match what a renderer draws with the
same font. It has tables for EB Garamond built in; this tool makes one for another font.

```sh
cargo install --git https://github.com/orthodoxwest/neuma neuma-metrics

neuma-metrics --regular Font-Regular.otf --italic Font-Italic.otf -o font.nmet
```

Supply at least one TrueType or OpenType file. Each of `--regular`, `--italic`, `--bold` and
`--bold-italic` may appear once. The tool shapes each character and each pair lyrics are likely to
set, with the features renderers use for lyrics (kerning on, ligatures off), and writes the
advances, small-cap advances and kerning pairs without outlines. Each face records the
SHA-256 of its source file. `-h` or `--help` prints usage and `-V` or `--version` prints
the version. Invalid arguments exit 2 and font or output errors exit 1.

## Format and coverage

The writer produces `NMET` v2. It stores code point deltas and signed measurements in
font units, with full-width entries for characters or values that cannot be represented
exactly. `MetricsTable::from_bytes` reads v1 and v2. See the
[format specification](https://github.com/orthodoxwest/neuma/blob/main/crates/neuma/src/metrics.rs)
for the byte layout.

The rebuilt `eb-garamond-12.bin` (24,208 bytes) measures regular and italic. Coverage
includes extended Latin, Greek including polytonic letters, Cyrillic, superscripts,
arrows, the minus sign and liturgical symbols such as †, ℣ and ℟. Only glyphs present in
the face get entries. The two crosses ✝ and ✠ are missing from both faces and use the
0.5 em fallback. Kerning covers a smaller set of common lyric characters.

## Using a table

Pass `--metrics font.nmet` to `neuma render`, `notes` or `check`. For `neuma psalm`
it checks engraving diagnostics while producing GABC. The GABC carries no font data,
so pass the table again when rendering it.

Load the table with `MetricsTable::from_bytes` and engrave with it:

```rust,no_run
use std::sync::Arc;
use neuma::{Chant, ChantOptions, MetricsTable};

let table = MetricsTable::from_bytes(&std::fs::read("font.nmet").unwrap()).unwrap();
let options = ChantOptions::default().with_measure(Arc::new(table));
let chant = Chant::with_options("(c4) Al(f)le(gf)lú(gh)ia.(g.) (::)", options);
```

The pages that show the chant must then set its lyrics in that font.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-MIT))

at your option.
