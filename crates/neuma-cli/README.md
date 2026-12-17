# neuma-cli

The `neuma` command, for the [neuma](https://github.com/orthodoxwest/neuma) chant engine: it
engraves [GABC](https://gregorio-project.github.io/gabc/) as SVG, checks scores, prints their
timelines and library entries, and sets English psalm text to the psalm tones.

```sh
cargo install neuma-cli

neuma render --width 720 score.gabc > score.svg
neuma check *.gabc                # diagnostics, with fixes; exits 1 on errors
```

```text
neuma render [OPTIONS] FILE|-       SVG to stdout
neuma notes [OPTIONS] FILE|-        the layout and timeline as JSON
neuma check FILE...                 diagnostics, with fixes; exits 1 on errors
neuma info FILE...                  one library entry per file, as JSON lines
neuma tones                         the built-in psalm tones
neuma point --tone TONE FILE        psalm text with pointing marks added
neuma psalm --tone TONE FILE        GABC or pointed psalter text
neuma --help | --version
```

`render` and `notes` share layout options including `--width PX`, `--scale PX`, `--initial LINES`,
`--max-lines N`, `--phrase-lines`, `--mode-case lower|upper` and `--hyphens gregoriotex|every`.
Choose a built-in `--font` or pass `--metrics FILE.nmet` from `neuma-metrics`. Set the same
font in the page that displays the SVG. Only `render` accepts `--decorative` and `--crisp-staff`.

`psalm --display` prints pointed verses, one per line. Both psalm formats accept
`--accents all|none|outside-flex`. With `--metrics FILE.nmet`, `psalm` checks engraving
diagnostics while writing GABC (`--metrics` and `--name` cannot be combined with `--display`).
`point --strict` still prints the pointed text and exits 1 if any half-verse is marked
`point::unsure`.

A file named `-` is stdin, and without a file every command but `tones` reads
stdin, so commands chain: `neuma psalm --tone 8.G psalm.txt | neuma render - > psalm.svg`.
`neuma COMMAND --help` shows the same command and option list as `neuma --help`.

Diagnostics come one to a line as `FILE:LINE:COL: SEVERITY: CODE: MESSAGE`, with the fix, if
there is one, on the next line:

```console
$ neuma check alleluia.gabc
alleluia.gabc:3:8: warning: gabc::hyphen-in-syllable: a hyphen at the end of a syllable prints in addition to the hyphen the engine draws; remove it
    fix: Remove the hyphen
```

The exit status is 1 for input errors or unsure pointing with `--strict`, and 2 for a usage
error, invalid metrics, or a file that can't be read or written. Every diagnostic code is listed in
[docs/diagnostics.md](https://github.com/orthodoxwest/neuma/blob/main/docs/diagnostics.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-APACHE))
- MIT license ([LICENSE-MIT](https://github.com/orthodoxwest/neuma/blob/main/LICENSE-MIT))

at your option. [NOTICE](https://github.com/orthodoxwest/neuma/blob/main/NOTICE) credits the work neuma builds on, with its licenses.
