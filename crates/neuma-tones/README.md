# neuma-tones

Sets English psalm text to a psalm tone and returns the chant as a neuma `Score` and GABC,
with each note's place in the tone (intonation, tenor, preparatory, accent or ending) for
practice tools. Text can come hand-pointed, or plain: the pointer marks each half-verse's
accents and cadence for the tone, the way a hand-pointed psalter does, and says how sure it is.

```rust
use neuma_tones::{PsalmOptions, Tone, psalm};

let tone = Tone::named("8.G").unwrap();
let text = "1 The Lord is King, and hath put on glorious ap·pá-rel; * \
    the Lord hath put on his apparel, and gird·ed him-sélf with strength.";
let setting = psalm(text, tone, &PsalmOptions::default());
// setting.gabc:    "(c4) The(g) Lord(h) is(j) King,(j) … ap(j)pá(k)rel;(j.) *(:) …"
// setting.notes[i] describes note i of the engraved score, and its `span` is the sung
// syllable's bytes in `text`. So are the spans of `setting.score`.

// A PsalmChant engraves it with its spans in the text, and keeps its notes in step:
let options = neuma::ChantOptions::default();
let mut chant = neuma_tones::PsalmChant::new(text, tone, &PsalmOptions::default(), options);
chant.update("O praise the Lord * all ye nations."); // set to the same tone again
assert_eq!(chant.notes().len(), chant.layout(600.0).timeline().notes.len());
```

`PsalmOptions::default().with_intone(Intone::EveryVerse)` sings the intonation on every
verse, as in the Gospel canticles; `with_auto_point(false)` leaves unmarked halves unpointed.
`Tone::named` returns a `ToneError` for a name that isn't built in, and `Tone::parse` one for
a tone block it can't read.

From the command line: `neuma psalm --tone 8.G psalm.txt | neuma render - > psalm.svg`, and
`neuma point --tone 8.G psalm.txt` to see the pointing.

## Pointing plain text

The default `pointing` feature includes the stress dictionary, model and `point` function.
With `default-features = false` you can still set and display hand-pointed text.
Unmarked halves stay unpointed even when `auto_point` is enabled.

```rust
use neuma_tones::{Tone, point};

let p = point("O come, let us sing unto the Lord * \
    let us heartily rejoice in the strength of our salvation.", Tone::named("8.G").unwrap());
assert_eq!(p.text, "O come, let us sing unto the · Lórd * let us heartily rejoice in the \
    strength of · our salvátion.\n");
// p.halves[i].confidence: how sure the pointer is of each half-verse, 0 to 1.
```

`psalm` points any half-verse that has no marks before setting it (unless
`PsalmOptions::auto_point` is off), and reports one it is less than 80% sure of as `point::unsure`. A
half with marks is kept as written, so correcting one half and pointing again keeps the fix.

A one-accent flex looks for the last primary stress within the final five syllables before `†`,
stopping at a clause break. If none is stressed, the last singable syllable takes the
accent. In “no sácrifice †” the voice drops
on the last two syllables. The flex appears first in the verse’s `halves` when present.

For mediants and terminations, the pointer chooses among the ways to place the cadence's accents on the last syllables with
a linear model over the syllables' lexical stress (from a stress table drawn from the CMU
Pronouncing Dictionary, `tones/stress.txt`), the small words involved, how many syllables
follow the last accent, the gap between accents, the stressed syllables passed over, and the
shape of the tone's cadence. Its weights (`tones/pointing.weights`) were fitted to a
hand-pointed English psalter with `scripts/fit_pointing.py`. On psalms held out from fitting
(split into syllables as the hand split them) it agrees with the hand pointing on about 85% of
half-verses, where the same hand agrees with itself across settings of a psalm about 89% of
the time. It is 80% sure or more of about two thirds of half-verses, and those agree about 92%
of the time.

## A pointed psalter's display

A pointed psalter prints the tone once, as a line of notes with no words, and the verses
beneath as text with their pointing marks. `Tone::gabc` is that line, `Tone::label` its name
beside it ("Tone 8 G", "Tonus peregrinus"), and `PsalmDisplay` the verses, as runs of text
to style:

```rust
use neuma_tones::{Accents, PsalmDisplay, PsalmOptions, PsalmRunKind, Tone};

let tone = Tone::named("8.G").unwrap();
let tone_line = neuma::Chant::new(&tone.gabc()); // lay it out above the verses
let text = "1 Hear me when I call, O God of my righteousness * thou hast set me at liberty.\n\
            3 Know this also, that the Lord hath chosen to himself † the man that is godly * \
              [Sit.] when I call upon the Lord, he will hear me.";
// A pointed psalter prints no acute in a flex: its italics show where the voice drops.
let options = PsalmOptions::default().with_accents(Accents::OutsideFlex);
let display = PsalmDisplay::new(text, tone, &options);
assert_eq!(tone.label(), "Tone 8 G");
let mut html = String::new();
for verse in display.verses() {
    // verse.number goes in the margin; the runs, joined, are the line.
    for run in &verse.runs {
        let class = match &run.kind {
            PsalmRunKind::Point | PsalmRunKind::Held => "mark bold", // `·` and `–`, bold red
            PsalmRunKind::Mediant | PsalmRunKind::Flex => "mark",    // `*` and `†`, red
            PsalmRunKind::Rubric => "rubric",                        // red italic
            PsalmRunKind::Syllable(s) if s.flex_drop => "drop",      // italic
            _ => "",
        };
        html.push_str(&format!("<span class=\"{class}\">{}</span>", run.text));
    }
    html.push('\n');
}
assert!(html.contains(r#"<span class="mark bold">·</span>"#));
assert!(html.contains(r#"<span class="mark">†</span>"#) && html.contains(r#"<span class="rubric">Sit.</span>"#));
```

Unmarked half-verses are pointed for the tone, as `psalm` points them, and
`display.diagnostics()` are `psalm`'s (`point::unsure` among them). Each syllable's run
carries its place in the text (`span`) and in the tone (`part`, `role`, `accent`), for a tap
or a highlight that follows the singing; in a flex, `flex_drop` marks the syllables the voice
drops on, which a psalter prints in italic. `update(text)` points new text for the same tone.

### Display text and search

Keep the text returned by `point` for editing or singing again. `PsalmDisplay` puts verse numbers in
their own field and drops rubric brackets. `Accents::All` (default), `None` and
`OutsideFlex` control which acutes appear in the display and GABC. The cadence stays
the same.

The display keeps marks with their syllables using U+00A0 (no-break space) and inserts
U+2060 (word joiner) after held notes and spelling hyphens. Copied text retains both.
For search, replace U+00A0 with a space and remove U+2060. Also remove U+2060 when
drawing individual glyphs without shaping to avoid a missing-glyph box.

## Pointed text

One verse per line, in the marks a hand-pointed psalter prints:

| Mark | Meaning |
|---|---|
| `*` | The mediant: the end of the first half-verse. |
| `†` | The flex, before the mediant in a long first half. |
| `·` | The cadence starts at the next syllable. Inside a word it also splits it (`e·ver`). |
| acute (`á`) | An accented syllable: it takes one of the cadence's accents. |
| `–` (en dash) | A cadence note with no syllable of its own: the syllable before is held (`thou · árt – mý God`, `re·member Dávid, – – *`). Before a half's first syllable it leaves a note out instead (`* – · – – práise the Lord`). |
| `-` in a word | A sung syllable split (`judg-ed`). `\-` is a hyphen that is only spelling. |
| `[…]` | A rubric such as a posture cue: kept, never sung. |
| a leading number | The verse number. |

The `·` and accents place the cadence; everything before it is sung on the tenor, after the
intonation on the first verse. Unmarked words are split into sung syllables by an English
syllabifier ("e-ver", "peo-ple", "wick-ed-ness"); mark a split with `-` where a psalter sings
one the spelling hides ("sin-ned"). The syllabifier sings “bless-ed” and “learn-ed” by default.

Problems are diagnostics with spans in the pointed text, such as a cadence with fewer
preparatory syllables than the tone, or a two-accent cadence with one accent marked.

## Tones

`Tone::builtin()` returns **66 built-in tones**. The 32 Solesmes settings (`1.D` … `8.c`)
each have a `.solemn` variant for Gospel canticles, with a different mediant and the
same tenor, flex and ending. The remaining two are tonus peregrinus (`per`) and monastic
tonus in directum (`dir`), whose termination has no accent. For `6.F` the
one-accent mediant follows alternate B on [page 116 of the Liber Usualis](https://media.musicasacra.com/pdf/liberusualis.pdf#page=228).
Any syllables after the accent stay on A. `Tone::named` also takes `VIII.G`, `T8g`
and `tone 8 G`. A tone of your own is a short block:

```text
name: 8.G
clef: c4
mediant: g h jr 'k jr j.
termination: jr i j 'h gr g.
flex: jr 'j hr h.
```

Each formula lists one GABC neume per syllable. The first neume ending `r` is the tenor;
neumes before it are the intonation, and the fixed neumes after it, up to the first accent,
take the preparatory syllables. A neume after `'` takes an accented syllable. A neume ending
`r` takes any number of unaccented syllables, and the neumes after the last accent take the
last syllables. When the accent is the last syllable, its ending is sung on it (`súre(kj.)`).
Final dots carry their GABC meaning. A single dot lengthens the last note, and two dots
lengthen both notes of a final pair. A cadence without accents recites on the tenor
until its fixed ending, as in `hr h.`. A clef may carry a key flat (`cb3` or `cb4`).
Without a `flex:` line, the flex drops a step from the tenor, or a minor third from do or fa.
