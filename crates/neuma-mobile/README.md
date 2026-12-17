# neuma for iOS and Android

UniFFI bindings for neuma (namespace `neuma`, UniFFI 0.33). A `Chant` engraves a score
once, and `update(src)` engraves it again after an edit, reusing what didn't change.
`layout(width, options)` returns a `ChantLayout`: `page()` holds what to draw (glyphs,
rectangles and text), `timeline(weights)` the playback timeline (a `ChantTimeline`), and
`noteAt`, `sourceAt` and `elementsAt` its hit tests. (The `Chant` prefix keeps them clear of
SwiftUI's `Layout` and WidgetKit's `Timeline`; Rust calls them `Layout` and `Timeline`.) Every
call is synchronous, and a `Chant` can be shared across threads. Each `ChantLayout` answers
for itself, so one `Chant` can serve a thumbnail and the main view, and a layout keeps
showing the score it was made from after an update.

## Options

Every field has a default. Swift and Kotlin use camel case for the Rust names below.
Ids, indices, counts and offsets are signed `Int` values (`Int32` in Swift).

| `ChantOptions` field | Swift and Kotlin | Default and behavior |
| --- | --- | --- |
| `initial` | `initial` | `i32::MAX` (2147483647) follows `initial-style:`, falling back to one staff. Zero or less disables it. Other positive counts are capped at four staves. |
| `annotation` | `annotation` | `true` shows the annotation or mode above the initial. |
| `mode_case` | `modeCase` | Null means `ModeCase.LOWER` (`.lower`). Uppercase affects only generated Roman numerals for modes 1–8. |
| `initial_scale` | `initialScale` | Share of the initial’s full height, clamped to 0.25–1 (default 1). |
| `initial_margin` | `initialMargin` | Space before the initial in staff spaces (1.39). Use 0 for flush left. |
| `lyric_size` | `lyricSize` | Text size in staff spaces (2.45). |
| `lyric_drop` | `lyricDrop` | Baseline distance below the bottom staff line (3.3 staff spaces). Low notes can push it farther down. |
| `font` | `font` | Null selects `LyricFont.GOOGLE` (`.google`). See [Drawing](#drawing) for custom metrics. |
| `every_hyphen` | `everyHyphen` | `false` uses GregorioTeX spacing. Enable to center a hyphen between every pair of syllables in a word. |
| `short_last_staff` | `shortLastStaff` | `false` extends the staff to the column edge. Enable to end a ragged last staff at its final ink. |
| `phrase_lines` | `phraseLines` | `false` by default. Enable for ragged lines ending at half, full and double bars where possible. |

`LayoutOptions` defaults to `scale = 6`, `lastLine = null` (ragged) and `maxLines = 0`
(all lines). `setOptions` replaces the entire `ChantOptions` record.

## Build

The crate is a plain Rust library; build the native library each platform loads with
`cargo rustc`:

```sh
# iOS: a static library per target, then an XCFramework as usual.
cargo rustc -p neuma-mobile --lib --release --target aarch64-apple-ios --crate-type staticlib
# Android: a shared library per ABI. Linking needs the NDK, e.g. through cargo-ndk.
cargo ndk -t arm64-v8a rustc -p neuma-mobile --lib --release --crate-type cdylib
# Bindings, from any host build of the shared library (.so on Linux, .dylib on macOS).
cargo rustc -p neuma-mobile --lib --crate-type cdylib
cargo run -p neuma-mobile --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libneuma_mobile.so --language kotlin --out-dir out
```

For a smaller build, pass `--no-default-features` and select features with
`--features` on both the target and host library builds. Generate bindings from the
matching host library, since omitted tone and pointing APIs disappear from the bindings.

- `fonts` (default) includes `font-google` and `font-garamond12`. With just one,
  both built-in choices use that font. With neither, lyrics use approximate measurements.
  Custom metrics work in every build.
- `tones` adds the [66 built-in tones](../neuma-tones/README.md#tones), custom tone
  blocks, psalm setting and display for hand-pointed text.
- `pointing` (default) includes `tones` and adds automatic pointing and the
  `point` and `pointWithTone` functions. Without it, `autoPoint` has no effect.

The library leaves out what an app doesn't use (the SVG writer). For a smaller library, build
it with link-time optimization in the app's release profile, `lto = "fat"` and
`codegen-units = 1`: about 12% smaller, and about as fast (engraving about 5% faster, line
breaking about 4% slower).

Generate Swift bindings with `--language swift`. Bindgen writes `Neuma.swift` plus the
`NeumaFFI` header and module map. The Kotlin bindings load the library through JNA, so an
Android app also depends on `net.java.dev.jna:jna:5.14.0@aar`.

If an app already has its own UniFFI crate, make that crate depend on `neuma-mobile` and
reference it so the linker keeps its exports (`use neuma_mobile as _;`). Then generate
bindings from the app's library in library mode: bindgen writes both crates' bindings, and
the app ships one native library. The two crates must use the same UniFFI version.

`crates/neuma-mobile/test.sh` runs every available smoke test by default. Pass `python`,
`kotlin`, or `swift` to generate and test just that binding. Kotlin on the JVM needs
`NEUMA_KOTLINC` and `NEUMA_JNA` set to the compiler and JNA jar. Swift runs on macOS.

## Use

```swift
let chant = Chant(gabc: source, options: ChantOptions())
let layout = chant.layout(width: Float(bounds.width), options: LayoutOptions())
for item in layout.page().items {
    switch item {
    case let .glyph(glyph, x, y, scale, role, notes): ...  // fill glyphOutline(id: glyph)!.path
    case let .rect(x, y, w, h, role, notes): ...
    case let .text(x, baseline, size, runs, role, syllable): ...
    }
}
```

```kotlin
val chant = Chant(source, ChantOptions(initial = 2))
val layout = chant.layout(width, LayoutOptions(scale = 8f))
val page = layout.page()      // keep it: each call copies the display list across
val timeline = layout.timeline(Weights(mediant = 3f))
val id = layout.noteAt(x, y)  // the note under a tap, or null
chant.update(edited)          // after an edit; lay it out again to see it
chant.setOptions(ChantOptions(initial = 2, lyricSize = 3f)) // a new text size; replaces all the options
chant.version()               // names the state: grows with each real change
layout.close()                // when a new layout replaces it
chant.close()
```

**A layout's lifetime.** Keep the result of `page()` since each call copies the display
list across the boundary. A layout retains its [engraving](../../docs/DESIGN.md#caching-and-incremental-update)
after edits. Release it when the view replaces it. In Swift, drop the reference.
In Kotlin, use `close()`, `use { }` or a Compose `DisposableEffect`.

**When to lay out again.** `chant.version()` names the chant's state: it grows with each
change that changed anything, no two chants share one, and `update` with the current source,
or `setOptions` with options that engrave the same, leave it as it is. `update` then
`version()` is not atomic: with several threads writing, another change can land between. Keep it in the app's state after each edit and key the layout on it, here
in Compose (in SwiftUI, `.id(version)` or an `onChange(of: version)`):

```kotlin
@Composable
fun Score(chant: Chant, width: Float, version: Long) { // version: chant.version(), as state
    val layout = remember(chant, width, version) { chant.layout(width, LayoutOptions()) }
    DisposableEffect(layout) { onDispose { layout.close() } }
    val page = remember(layout) { layout.page() }
    Canvas(Modifier.fillMaxWidth()) { draw(page) }
}
```

### Drawing

- **Coordinates.** Positions are in output units: `scale` units per staff space (default
  6), from the page's top left with y pointing down. Boxes (`Item.Rect`, `SourceElement`)
  are `x, y, w, h` from their top-left corner; a timeline note's notehead center is `cx,
  cy`. Pass the width in points and choose `scale` to suit the text size.
  Anchor a stanza number at `page.firstStaffTop` (`Page.first_staff_top` in Rust),
  the y coordinate of the top staff line. Each `LineBox` has `staffTop` (`staff_top`).
  Both are nullable for text without a staff, and an empty page has no first staff.
- **Glyphs.** Glyphs arrive as ids. Fetch each outline once with
  `glyphOutline(id)`. `GlyphOutline.commands` lists absolute `PathCommand`
  operations in glyph units (`MoveTo`, `LineTo`, `CubicTo` and `Close`).
  The same outline is available as SVG path data in `path`. Use nonzero fill,
  translate to (x, y) and scale by the item's `scale`.
- **Rectangles** are staff lines, ledger lines, stems, bars and episemata.
- **Text.** Draw lyrics with EB Garamond at the item's x, baseline and size, ligatures off,
  and without the app's own tracking. `ChantOptions.font` (a `LyricFont`) says which EB
  Garamond the app bundles, so lyrics are measured the way they will be drawn. The default
  (null) is the Google Fonts build, as in the browser; use `GARAMOND12` (`.garamond12`) for
  the EB Garamond 12 release. An app that draws lyrics in a face of its own passes that
  face's `neuma-metrics` table to `setLyricMetrics(bytes)` once and engraves with `CUSTOM`
  (`.custom`); it returns false, keeping the last table, when the table can't be read.
- **Highlighting.** `notes` lists the notes a piece of ink draws. A porrectus swash draws
  two. Every role (`Ink`, `TextRole`) can take its own color.
- **Accessibility.** `page.altText` is the plain lyric text.

### Timeline

`layout.timeline(weights)` returns a `ChantTimeline` with `notes`, `pauses` and total
`duration` in [relative weight units](../../docs/DESIGN.md#timeline). `Weights()` uses
the engine defaults. `virgula` also times minimis bars and `half` covers Dominican bars.
`layout.noteAtTime(t, weights)` reuses the timeline and returns null during a pause.
Use `pause.bar` for the cursor box when present and `layout.noteAt(x, y)` for taps.

A `TimelineNote` carries `sourceStart` and `sourceEnd` in UTF-8 bytes and
`sourceUtf16Start` and `sourceUtf16End` in UTF-16 units for Kotlin indices or Swift
`NSRange`.

### Library entries

`summarize(gabc)` and `chant.summary()` return a `Summary` with the
[library entry fields](../neuma-wasm/README.md#library-entries). For a preview use
`LayoutOptions(maxLines = 1)`. This preserves the first line break and initial size
of the full score and limits the timeline to the preview.

### Psalm tones

`psalm(text, tone, PsalmOptions())` sets psalm text (a verse per line, the mediant marked
`*`) to a built-in tone from `toneNames()`, and `psalmWithTone` to a tone block of your own.
The `PsalmSetting` holds GABC and each note's verse, half and role in the tone, with the sung
syllable's range in the text named as a timeline note's (`sourceStart`/`sourceEnd` and
`sourceUtf16Start`/`sourceUtf16End`). Half-verses with no pointing marks are pointed
automatically unless `PsalmOptions(autoPoint = false)`; `point(text, tone)` returns the
pointed text with the pointer's confidence and source range for each half-verse.

`PsalmOptions.intone` defaults to null (first verse only). Use `Intone.EVERY_VERSE`
for canticles or `Intone.NEVER` to skip the intonation. `PsalmOptions.accents` defaults
to null (`Accents.ALL`, Swift `.all`). `NONE` removes printed acutes and `OUTSIDE_FLEX`
omits them in flexes, in both GABC and display text. The melody stays the same.
A `ToneException`'s message says what is wrong ("no built-in tone 9.z").

`Chant.fromPsalm(text, tone, PsalmOptions(), ChantOptions())` sets and engraves the psalm in
one step, with its sources in the text: a tap on a note finds its syllable in the psalm, and
diagnostics (`point::unsure` among them) count the text. `tone` is a built-in name or a tone
block. `chant.psalm()` gives the setting as `psalm` returns it (`gabc`, `notes` with each
note's place in the tone, and `diagnostics`), and `chant.update(text)` sets new text to the
same tone and updates it. It is null for a chant made from GABC.

### A pointed psalter

Draw `Chant.fromTone(tone, ChantOptions())` once, then show the `runs` of each
`PsalmVerse` below it. `toneLabel(tone)` returns the printed label without setting text.
See [display text and search](../neuma-tones/README.md#display-text-and-search) for
copying, searching and preserving the source.

In Compose:

```kotlin
val red = Color(0xFFA3211C)
val display = remember(text) { psalmDisplay(text, "8.G", PsalmOptions(accents = Accents.OUTSIDE_FLEX)) }
for (verse in display.verses) {
    Text(buildAnnotatedString {
        verse.number?.let { withStyle(SpanStyle(color = red)) { append("$it ") } }
        for (run in verse.runs) {
            val style = when (val kind = run.kind) {
                PsalmRunKind.Point, PsalmRunKind.Held -> SpanStyle(color = red, fontWeight = FontWeight.Bold)
                PsalmRunKind.Mediant, PsalmRunKind.Flex -> SpanStyle(color = red)
                PsalmRunKind.Rubric -> SpanStyle(color = red, fontStyle = FontStyle.Italic)
                is PsalmRunKind.Syllable ->
                    if (kind.syllable.flexDrop) SpanStyle(fontStyle = FontStyle.Italic) else SpanStyle()
                PsalmRunKind.Text -> SpanStyle()
            }
            withStyle(style) { append(run.text) }
        }
    })
}
```

In SwiftUI:

```swift
func line(_ verse: PsalmVerse) -> AttributedString {
    var out = AttributedString(verse.number.map { "\($0) " } ?? "")
    out.foregroundColor = .red
    for run in verse.runs {
        var piece = AttributedString(run.text)
        switch run.kind {
        case .point, .held: piece.foregroundColor = .red; piece.inlinePresentationIntent = .stronglyEmphasized
        case .mediant, .flex: piece.foregroundColor = .red
        case .rubric: piece.foregroundColor = .red; piece.inlinePresentationIntent = .emphasized
        case .syllable(let syllable): if syllable.flexDrop { piece.inlinePresentationIntent = .emphasized }
        case .text: break
        }
        out += piece
    }
    return out
}
// ForEach(display.verses, id: \.sourceStart) { Text(line($0)) }
```

`·` and `–` are bold red, `*` and `†` red, rubrics red italic, and in a flex the syllables the
voice drops on (`syllable.flexDrop`) italic. A syllable run's kind carries its `syllable`
(a sealed class in Kotlin, an associated value in Swift), which also gives its `part`,
`role` in the tone, `accent`, `wordStart` and its range in the text in both units,
for a tap or a highlight that follows the singing. Unmarked half-verses are pointed for the
tone, and the `diagnostics` are `psalm`'s, `point::unsure` among them. `tone` is a built-in
name or a tone block.

### Editors

- **Diagnostics** carry `start`/`end` in UTF-8 bytes and `utf16Start`/`utf16End` in UTF-16
  code units (Kotlin string indices, `NSRange`). See the [stable codes](../../docs/diagnostics.md). `fix` is null or the one edit that fixes the problem: replace its range with
  `replacement`; `title` labels it in a menu.
- **`layout.sourceAt(x, y)`** returns the note, bar or syllable under a tap, as a
  `SourceElement` with its source range (both units), line, box and `cx` (a note's notehead
  center).
- **`layout.elementsAt(offset, unit)`** returns what to highlight for a caret, most specific
  first: the notes and bar whose source holds it, then a box per line for its syllable. Pass
  `OffsetUnit.UTF16` for a text view's caret, `OffsetUnit.UTF8` for a byte offset.

On each edit, call `chant.update(src)` and lay it out again: the engraving around the edit
is redone, and the rest, and the line breaks it can, are reused. A tap waits on no layout
in progress: hit tests run on the `ChantLayout`, not the `Chant`. The source or options the
chant already has change nothing, and leave `version()` as it was.
