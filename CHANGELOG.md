# Changelog

All notable changes to neuma are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

Version 0.1.0 is the first planned release. The Rust engine runs on servers, in
browsers and in native apps with the same line breaks and coordinates.

### Added

- **GABC reader** with source spans, stable [diagnostic codes](docs/diagnostics.md),
  suggested fixes and recovery from malformed input.
- **Square notation** with fused neumes, quadratum forms, oriscus scapus, independent
  mora and episema placement, parenthesized accidentals and automatic custodes before
  clef changes. See [GABC coverage](docs/DESIGN.md#gabc-coverage).
- **Text and initials** with vowel centering, styled above-staff text, underties,
  `initial-style:` support, adjustable initial size and margin, and mode numeral case.
- **Responsive layout** with optimal line breaks, natural spacing in `<eu>` endings,
  optional phrase lines, shorter final staves, adjustable lyric drop and centered
  hyphens between syllables.
- **SVG and native drawing** with CSS classes, decorative and crisp-staff options,
  per-line SVG reuse, staff coordinates and typed glyph paths.
- **Editing and playback** with incremental `Chant` updates, two-way source maps,
  note timing and pitch, and cursor positions for pauses at bars.
- **Library entries** with typed headers, incipit, searchable text, range and duration.
- **Psalmody** with 66 built-in tones, including 32 solemn variants, `per` and `dir`.
  Tone `6.F` uses alternate B. English pointing handles flexes and preserves manual
  corrections. Pointed psalters can control which acute accents appear.
- **Font metrics** with a compact `NMET` v2 writer, v1 compatibility and broader Unicode
  coverage in EB Garamond 12. Custom tables work across the engine and bindings.
- **[Command line](crates/neuma-cli/README.md)** with `render`, `notes`, `check`,
  `info`, `tones`, `point` and `psalm`, including strict pointing and psalter output.
- **[Browser modules](crates/neuma-wasm/README.md)** with TypeScript declarations.
  Binaryen 132 builds `dist/neuma.mjs` at about 428 KiB and `dist/neuma-external.mjs`
  at about 20 KiB plus a separate engine.
- **[Swift and Kotlin bindings](crates/neuma-mobile/README.md)** through UniFFI.
  Mobile and browser builds can omit font tables, tones or automatic pointing.
- **[CI](.github/workflows/ci.yml)** checks Rust 1.95 compatibility, crate packaging,
  feature combinations, documentation, bindings and a limit of 435 KiB (445,440 bytes)
  for the self-contained browser module.
- **Regression tests** include 29 golden snapshots, README doctests, five fuzz targets
  and nightly GregoBase checks.
