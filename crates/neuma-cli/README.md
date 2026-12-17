# neuma-cli

The `neuma` command, for the [neuma](https://github.com/orthodoxwest/neuma) chant engine: it
engraves [GABC](https://gregorio-project.github.io/gabc/) as SVG, checks scores, prints their
timelines and library entries, and sets English psalm text to the psalm tones.

```sh
cargo install --git https://github.com/orthodoxwest/neuma neuma-cli

neuma render --width 720 score.gabc > score.svg
neuma check *.gabc
neuma psalm --tone 8.G psalm.txt | neuma render - > psalm.svg
```

## Commands

| Command | Output | Options |
| --- | --- | --- |
| `render` | SVG | [Layout](#layout), `--decorative` to hide the SVG from assistive technology, `--crisp-staff` for crisp staff and ledger lines |
| `notes` | Layout and playback timeline as JSON | [Layout](#layout) |
| `check` | Diagnostics and suggested fixes in source order | `--initial`, `--font` or `--metrics` |
| `info` | One JSON library entry per file, including its name in `file` | None |
| `tones` | Built-in names, clefs, mediants and terminations | None |
| `point` | Psalm text with pointing marks | [Tone selection](#psalms), `--strict` |
| `psalm` | GABC or one pointed verse per line | [Psalm options](#psalms) |

`check` and `info` accept multiple files. `tones` takes none. Every other command takes
at most one. Omit the file or use `-` to read stdin. Use `--` before filenames that start
with a dash.

`neuma -h`, `neuma --help` and `neuma COMMAND --help` print the same full help.
`--version` prints the version. After a known command the first help or version flag
wins before reading input, skipping option values and stopping at `--`.

## Layout

`render` and `notes` accept all of these options. `check` accepts the first three.

| Option | Meaning |
| --- | --- |
| `--initial LINES` | Drop cap spanning 1–4 staves, or 0 to disable. Omit to follow `initial-style:`, falling back to 1. |
| `--font FONT` | EB Garamond metrics from `google` (default) or `eb-garamond-12`. |
| `--metrics FILE.nmet` | Custom `neuma-metrics` table. Mutually exclusive with `--font`. |
| `--width PX` | Column width above 0 through 1,000,000 px (default 800). |
| `--scale PX` | Pixels per staff space from 0.01 through 1,000 (default 6). |
| `--max-lines N` | Keep the first N lines of the full layout, including the full initial. 0 keeps all lines (default). |
| `--phrase-lines` | Break at phrase boundaries where possible. |
| `--mode-case CASE` | Generated Roman numerals in `lower` (default) or `upper` case. |
| `--hyphens WHERE` | `gregoriotex` (default) where the notes separate syllables, or `every` for a centered hyphen between each pair in a word. |

Use the matching font wherever you display the SVG.

## Psalms

Supply one verse per line with `*` at the mediant. Both `point` and `psalm` require
`--tone TONE` or `--tone-file FILE`. A file alone selects its first tone. With both
options, the name is looked up in the file first, then among the built-ins.

`point --strict` still prints the pointed text, but returns 1 for any `point::unsure`.
`psalm` accepts these additional options.

- `--intone first|every|never` selects which verses sing the intonation (default `first`).
- `--no-auto-point` leaves unmarked half-verses unpointed.
- `--accents all|none|outside-flex` keeps all printed acutes (default), removes them,
  or omits them in flexes. This works in both output formats.
- `--display` prints pointed verses with verse numbers and bracketed rubrics.
- For GABC output only, `--name NAME` sets the header and `--metrics FILE.nmet` checks
  engraving diagnostics against that table. `--display` rejects either option.

## Diagnostics and exit status

`check` writes to stdout. `point` and `psalm` write diagnostics to stderr.
Each line reads `FILE:LINE:COL: SEVERITY: CODE: MESSAGE`, followed by a fix when available.
`FILE` is `<stdin>` for stdin. Lines and columns start at 1. Columns count Unicode scalar
values, including a tab as one character, and ignore a leading byte-order mark.

```console
$ neuma check alleluia.gabc
alleluia.gabc:3:8: warning: gabc::hyphen-in-syllable: a hyphen at the end of a syllable prints in addition to the hyphen the engine draws; remove it
    fix: Remove the hyphen
```

- **0** on success. `render`, `notes` and `info` produce what they can from malformed GABC.
- **1** for input errors reported by `check`, `point` or `psalm`, or unsure pointing with `point --strict`.
- **2** for usage errors (including no command), invalid tones or metrics, or failed
  reads or writes. A closed output pipe stops printing quietly.

See the [diagnostic codes](https://github.com/orthodoxwest/neuma/blob/main/docs/diagnostics.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-MIT))

at your option. [NOTICE](https://github.com/orthodoxwest/neuma/blob/main/NOTICE) credits the work neuma builds on, with its licenses.
