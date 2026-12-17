# README images

Run these commands from the repository root. The defaults replace the tracked
[images](../../docs/images) in the [project README](../../README.md).

## SVGs

```sh
cargo run --release --offline --locked -p readme-images
```

This draws `hero.svg`, `reflow.svg`, `psalm-tone.svg` and `timeline.svg`. Append
`-- OUT_DIR` or `-- OUT_DIR FONT_DIR` to override the paths. The generator expects
EB Garamond 12 regular, italic and bold in `/usr/share/fonts/opentype/ebgaramond`
(`fonts-ebgaramond` on Debian and Ubuntu). It measures with the matching built-in table
and draws outlines so GitHub can display the images without loading fonts. Reflow and
timeline use SMIL animation.

## Browser captures

Build the [browser package](../../crates/neuma-wasm/README.md) first. Both recorders
need [Playwright](https://playwright.dev) with Chromium. The editor also needs
`ffmpeg` on `PATH` with the `palettegen` and `paletteuse` filters.

```sh
cargo build --locked -p neuma-wasm --target wasm32-unknown-unknown --profile wasm
node crates/neuma-wasm/build.mjs
node tools/readme/record-editor.mjs
node tools/readme/record-psalm.mjs
```

Each recorder takes an optional output path. [serve.mjs](serve.mjs) serves the example
and module on loopback, opens Chromium and closes both after capture. `editor.gif`
hides the machine-dependent timing readout. `pointed-psalm.png` hides the review
underlines.

- `PLAYWRIGHT` can name an importable module or an absolute path to its entry point.
- By default the examples load EB Garamond from Google Fonts. For offline recording,
  set `FONTS_DIR` to a directory containing `css.css` and the referenced WOFF2 files.
  Name each file after its path on `fonts.gstatic.com`, removing the leading slash and
  replacing other slashes with underscores. To use installed EB Garamond 12 instead,
  `css.css` can refer directly to its local faces.

```css
@font-face { font-family: "EB Garamond"; font-style: normal; src: local("EBGaramond12-Regular"); }
@font-face { font-family: "EB Garamond"; font-style: italic; src: local("EBGaramond12-Italic"); }
```

The examples use Google Fonts metrics, so local faces can differ slightly in spacing.

## Sources

- The hero uses [Puer natus](scores/puer-natus.gabc) with an annotation.
- Reflow and timeline use [Salve Regina](../../crates/neuma/tests/golden/salve-regina-simple.gabc)
  and [Regina caeli](../../crates/neuma/tests/golden/regina-caeli-simple.gabc).
- The psalm tone uses [Psalm 117](scores/psalm-117.txt) from the Book of Common Prayer.
  The [psalter example](../../crates/neuma-wasm/examples/psalm.html) pairs Psalm 4 with
  the [Compline antiphon](../../examples/compline/have-mercy.gabc).

## README tests

[The library target](src/lib.rs) includes Rust examples from the project README and
the `neuma`, `neuma-tones` and `neuma-metrics` READMEs. Run them with
`cargo test -p readme-images --doc --offline --locked`.
