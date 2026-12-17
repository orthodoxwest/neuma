//! Engraving: turns a [`Score`] into width-independent segments. Each segment is a stretch of
//! notation (and the lyric under it) with geometry relative to its own origin, plus what may
//! happen at the break after it. Line breaking places segments on lines (`layout`).

mod cache;
mod initial;
mod lyric_top;
pub(crate) mod neume;

pub(crate) use cache::EngraveCache;
pub use initial::Initial;
pub(crate) use initial::{CAP_HEIGHT, strip_tex};
pub(crate) use lyric_top::HYPHEN_TOP;

use crate::diag::{Diagnostic, Sink};
use crate::glyphs::GlyphId as G;
use crate::notes::PauseKind;
use crate::score::{
    AlterationKind, BarKind, Clef, ClefKind, CustosRule, Figure, Lyric, LyricRun, Note, NoteShape, Score, Space, StaffPosition, TextStyle,
};
use crate::text::TextMeasure;
use crate::vowel::VowelRules;
use neume::INTRA;
pub(crate) use neume::{LEDGER_GAP, STEM};
use std::sync::Arc;

/// What a piece of ink is, so themes can color staff, notes and rubrics separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Ink {
    /// A staff line.
    Staff,
    /// A ledger line above or below the staff.
    Ledger,
    /// A notehead, or a neume glyph that draws several notes.
    Note,
    /// A stem or a line joining two notes.
    Stem,
    /// A bar (divisio).
    Bar,
    /// A horizontal or vertical episema.
    Episema,
    /// A mora (dot).
    Mora,
    /// An ictus mark.
    Ictus,
    /// A sign above the staff: an accent, circle or semicircle (`r1`–`r5`), or a musica
    /// ficta flat, natural or sharp (`r6`–`r8`).
    Accent,
    /// A flat, natural or sharp.
    Accidental,
    /// A clef, and a `cb` clef's flat.
    Clef,
    /// A custos at the end of a line.
    Custos,
}

impl Ink {
    /// The CSS class the SVG writer uses for this role.
    #[must_use]
    pub fn class(self) -> &'static str {
        match self {
            Ink::Staff => "staff",
            Ink::Ledger => "ledger",
            Ink::Note => "note",
            Ink::Stem => "stem",
            Ink::Bar => "bar",
            Ink::Episema => "episema",
            Ink::Mora => "mora",
            Ink::Ictus => "ictus",
            Ink::Accent => "accent",
            Ink::Accidental => "accidental",
            Ink::Clef => "clef",
            Ink::Custos => "custos",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mark {
    /// A glyph drawn with its anchor at (x, y).
    Glyph {
        glyph: G,
        x: f32,
        y: f32,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub mark: Mark,
    pub role: Ink,
    /// Score-wide index of the note this ink belongs to.
    pub note: Option<u32>,
    /// For ink that draws several notes at once (a porrectus swash), the last of them.
    pub through: Option<u32>,
}

impl Piece {
    pub(crate) fn shifted(mut self, dx: f32) -> Piece {
        match &mut self.mark {
            Mark::Glyph { x, .. } | Mark::Rect { x, .. } => *x += dx,
        }
        self
    }

    /// The ink's box: left, top, right, bottom.
    pub(crate) fn ink_box(&self) -> [f32; 4] {
        match self.mark {
            Mark::Glyph { glyph, x, y } => {
                let (a, b, c, d) = glyph.ink();
                [x + a, y + b, x + c, y + d]
            }
            Mark::Rect { x, y, w, h } => [x, y, x + w, y + h],
        }
    }

    /// Vertical ink extent.
    pub(crate) fn y_extent(&self) -> (f32, f32) {
        match self.mark {
            Mark::Glyph { glyph, y, .. } => {
                let (_, a, _, b) = glyph.ink();
                (y + a, y + b)
            }
            Mark::Rect { y, h, .. } => (y, y + h),
        }
    }
}

/// How long an alteration lasts (docs/DESIGN.md, "Alteration scope").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AlterationScope {
    /// Until the next clef or written line break. Engraving doesn't know where layout will
    /// break lines, so an alteration carries past a line break that layout chose.
    Line,
    /// Until the end of the word.
    Word,
    /// Until the next bar.
    Bar,
    /// Until the end of the word or the next bar, whichever comes first, as in the Solesmes
    /// books; the default.
    #[default]
    WordOrBar,
    /// For its own note only.
    Note,
}

/// Whether lines end with a custos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CustosPolicy {
    /// Where the score and GregorioTeX's defaults put one.
    #[default]
    Auto,
    /// Never, whatever the score asks for.
    Never,
}

/// Where a hyphen goes between two syllables of a word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Hyphens {
    /// As GregorioTeX sets them: wherever the notes hold two syllables' texts apart, right
    /// after the first; syllables whose texts touch run on as one word.
    #[default]
    GregorioTeX,
    /// Between every two syllables, the texts held apart for it if need be, and centred in
    /// the gap, as English chant books mark each syllable a reader follows.
    EverySyllable,
}

/// Case of the Roman numeral generated for a numeric `mode` header (1 through 8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModeCase {
    /// Lowercase, as in GregorioTeX (viii).
    #[default]
    Lower,
    /// Uppercase (VIII).
    Upper,
}

/// How to engrave a score: everything that doesn't depend on the width. Build it with the
/// `with_*` setters: `StyleOptions::default().with_initial(Initial::Lines(2))`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StyleOptions {
    /// Lyric font size, in staff spaces. The default, 2.45, is GregorioTeX's: 10 pt lyrics on
    /// its default staff.
    pub lyric_size: f32,
    /// The drop-cap initial. By default the score's `initial-style` applies.
    pub initial: Initial,
    /// Show the `annotation` headers (or the mode) above the initial.
    pub annotation: bool,
    /// Case of generated mode numerals. Explicit annotations and mode suffixes keep their spelling.
    pub mode_case: ModeCase,
    /// Overrides the rules the `language:` header picks.
    pub vowels: Option<VowelRules>,
    /// How long a flat or natural lasts.
    pub alterations: AlterationScope,
    /// Whether lines end with a custos.
    pub custos: CustosPolicy,
    /// Where hyphens go between a word's syllables.
    pub hyphens: Hyphens,
    /// The initial's size as a share of the height it spans: 1 (the default) runs a one-staff
    /// initial from the staff's top line down to the lyrics, as Solesmes books set it; less
    /// keeps it standing on the same baseline, smaller, as a page whose other initials are
    /// smaller may want. Values outside 0.25 to 1 are clamped; one that isn't finite keeps 1.
    pub initial_scale: f32,
    /// Space before the initial, in staff spaces: GregorioTeX's `beforeinitialshift`, 1.39
    /// (0.2 cm), by default; 0 sets it flush with the margin, as text initials are. Negative or
    /// non-finite values keep the default.
    pub initial_margin: f32,
    /// End the last line's staff at its last ink (the final bar), where the line is set
    /// ragged, rather than running it on to the column's edge as GregorioTeX does.
    pub short_last_staff: bool,
    /// Set each phrase on a line of its own, as hymnals set each line of a verse: a line ends
    /// at every half, full or double bar where it can; every line is set ragged, stretched
    /// toward the column's edge by at most a quarter of its width, its staff ending at its
    /// ink; a phrase too long for the column breaks at a light bar where possible,
    /// otherwise as evenly as it can; a word is
    /// broken only when nothing else fits; and a first phrase that a one-staff initial's
    /// column alone would part is kept whole with that column a little narrower.
    pub phrase_lines: bool,
    /// How far the lyric baseline drops below the staff's bottom line, in staff spaces:
    /// GregorioTeX's `spacelinestext`, 3.3, by default. Less sets the lyrics nearer their
    /// staff and leaves the room between one line's lyrics and the next staff, as a page
    /// that wants each staff read with its words may; the lines stay as far apart. A score
    /// that goes below the staff drops its lyrics farther still. Negative or non-finite
    /// values keep the default.
    pub lyric_drop: f32,
}

crate::setters!(StyleOptions {
    lyric_size: f32 => with_lyric_size,
    initial: Initial => with_initial,
    annotation: bool => with_annotation,
    mode_case: ModeCase => with_mode_case,
    vowels: Option<VowelRules> => with_vowels,
    alterations: AlterationScope => with_alterations,
    custos: CustosPolicy => with_custos,
    hyphens: Hyphens => with_hyphens,
    initial_scale: f32 => with_initial_scale,
    initial_margin: f32 => with_initial_margin,
    short_last_staff: bool => with_short_last_staff,
    phrase_lines: bool => with_phrase_lines,
    lyric_drop: f32 => with_lyric_drop,
});

impl Default for StyleOptions {
    fn default() -> StyleOptions {
        StyleOptions {
            lyric_size: 2.45,
            initial: Initial::default(),
            annotation: true,
            mode_case: ModeCase::default(),
            vowels: None,
            alterations: AlterationScope::default(),
            custos: CustosPolicy::default(),
            hyphens: Hyphens::default(),
            initial_scale: 1.0,
            initial_margin: crate::layout::INITIAL_BEFORE,
            short_last_staff: false,
            phrase_lines: false,
            lyric_drop: crate::layout::TEXT_DROP,
        }
    }
}

impl StyleOptions {
    pub(crate) fn sanitized_initial_scale(&self) -> f32 {
        if self.initial_scale.is_finite() {
            self.initial_scale.clamp(0.25, 1.0)
        } else {
            1.0
        }
    }

    pub(crate) fn sanitized_initial_margin(&self) -> f32 {
        if self.initial_margin.is_finite() && self.initial_margin >= 0.0 {
            self.initial_margin
        } else {
            crate::layout::INITIAL_BEFORE
        }
    }

    /// The lyric drop as laid out: the default for a negative or non-finite one.
    pub(crate) fn sanitized_lyric_drop(&self) -> f32 {
        if self.lyric_drop.is_finite() && self.lyric_drop >= 0.0 {
            self.lyric_drop
        } else {
            crate::layout::TEXT_DROP
        }
    }
}

/// What may happen at the boundary after a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Break {
    Allowed,
    /// Between two note groups of a long melisma, as Gregorio allows.
    InMelisma,
    Forbidden,
    Forced {
        justify: bool,
        custos: CustosRule,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LyricBox {
    pub runs: Vec<LyricRun>,
    /// Left edge relative to the segment origin, and width, in staff spaces.
    pub left: f32,
    pub width: f32,
    /// How far the text's ink runs past its advance on the left and on the right (the hook
    /// of an `f`): syllables of a word may touch by their advances, but a hyphen, a word
    /// space or the line's end keeps clear of the ink.
    pub lead: f32,
    pub tail: f32,
    /// The syllable ends its word, so no hyphen follows it.
    pub word_end: bool,
    /// The text ends with a hyphen of its own (`Giê-(f)su(g)`), so none is added after it.
    pub hyphenated: bool,
    /// Not the syllable's text but the hyphen GregorioTeX sets under a first syllable the
    /// initial took whole.
    pub lead_hyphen: bool,
    /// How high the letters reach: `(left, right, top)` in staff spaces, from the text's left
    /// edge and above its baseline (see `lyric_top::profile`).
    pub tops: Vec<(f32, f32, f32)>,
}

impl LyricBox {
    /// The left edge of the text's ink.
    pub fn ink_left(&self) -> f32 {
        self.left - self.lead
    }

    /// The right edge of the text's ink.
    pub fn ink_right(&self) -> f32 {
        self.left + self.width + self.tail
    }
}

/// Above-lines text, measured in staff spaces from the segment origin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AltBox {
    pub runs: Vec<LyricRun>,
    pub left: f32,
    /// Includes any overhang that must clear the initial's tail.
    pub ink_left: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// A notehead in a segment, for the note map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeadBox {
    pub note: u32,
    /// The notehead's center and size.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The box hit testing uses (left, top, right, bottom), in the same coordinates.
    pub hit: [f32; 4],
}

/// A bar in a segment, for the source map: its score-wide index and ink box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarBox {
    pub bar: u32,
    pub x: f32,
    pub w: f32,
    pub top: f32,
    pub bottom: f32,
}

/// A stretch of notation and the lyric under it, as the line breaker places it. What doesn't
/// move with the segment's place in the score (its ink, measured from its own origin, and its
/// text) is shared behind an [`Arc`], so engravings that differ only elsewhere share it: an
/// edit copies the segments it touches, and moves the rest by their numbers here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub syllable: u32,
    /// What the note numbers in the ink count from: a piece's or head's note is this plus
    /// its own (see [`Segment::note`]).
    pub note_base: u32,
    /// What the bar numbers in the ink count from.
    pub bar_base: u32,
    pub after: Break,
    /// The clef in force after this segment.
    pub clef: Clef,
    pub suppress_custos: bool,
    pub body: Arc<SegmentInk>,
}

/// The part of a [`Segment`] that is the same wherever it stands in the score: its ink and
/// text. Note and bar
/// numbers count from the segment's `note_base` and `bar_base`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SegmentInk {
    /// The first segment of its syllable (only it carries the lyric).
    pub first: bool,
    pub word_start: bool,
    pub pieces: Vec<Piece>,
    pub heads: Vec<HeadBox>,
    pub bars: Vec<BarBox>,
    /// Horizontal extent of the notation, if there is any.
    pub ink: Option<(f32, f32)>,
    /// The extent notes are spaced by: the ink without its ledger lines, which may reach
    /// toward the next notes' as GregorioTeX's do. None for a segment with a bar, a clef or a
    /// custos, which keeps clear of ledger lines too.
    pub spacing: Option<(f32, f32)>,
    pub lyric: Option<LyricBox>,
    pub alt: Option<AltBox>,
    pub euouae: bool,
    /// Space written before this segment inside its syllable (for segments after the first).
    pub space_before: f32,
    pub starts_with_clef: bool,
    /// It has a bar before any note (after a custos or a clef at most), so a line that starts
    /// with it starts with a bar, which GregorioTeX never sets and the line breaker avoids.
    pub starts_with_bar: bool,
    /// It has bars, and all of them are virgulae, minimis bars or quarter bars, which
    /// GregorioTeX spaces closer than the others when they stand without text.
    pub light_bars: bool,
    /// A clef change at the segment start needs this only mid-line.
    pub clef_custos: Option<Piece>,
}

impl std::ops::Deref for Segment {
    type Target = SegmentInk;

    fn deref(&self) -> &SegmentInk {
        &self.body
    }
}

impl Segment {
    /// The body, to change: copied first if another engraving shares it.
    pub(crate) fn body_mut(&mut self) -> &mut SegmentInk {
        Arc::make_mut(&mut self.body)
    }

    /// A note number of the ink, score-wide.
    pub(crate) fn note(&self, n: u32) -> u32 {
        self.note_base + n
    }

    /// A bar number of the ink, score-wide.
    pub(crate) fn bar(&self, b: u32) -> u32 {
        self.bar_base + b
    }
}

/// Include a clef-change custos only after the first ink on the line,
/// matching the space reserved by the layout cursor's `ink_right`.
pub(crate) fn line_segments(segments: &[Segment]) -> impl Iterator<Item = (&Segment, impl Iterator<Item = &Piece>)> {
    let mut has_ink = false;
    segments.iter().map(move |seg| {
        let prefix = if has_ink { seg.clef_custos.as_ref() } else { None };
        has_ink |= seg.ink.is_some();
        (seg, prefix.into_iter().chain(&seg.pieces))
    })
}

impl SegmentInk {
    /// A bar standing in a syllable of its own, its text (`*(;)`) or none.
    pub(crate) fn is_bar(&self) -> bool {
        !self.pieces.is_empty() && self.pieces.iter().all(|p| p.role == Ink::Bar)
    }

    pub(crate) fn right(&self) -> f32 {
        let r = self.ink.map_or(0.0, |(_, r)| r);
        match &self.lyric {
            Some(t) => r.max(t.ink_right()),
            None => r,
        }
    }

    /// Whether any piece or head belongs to a note.
    pub(crate) fn has_notes(&self) -> bool {
        !self.heads.is_empty() || self.pieces.iter().any(|p| p.note.is_some())
    }
}

/// Information about each note in the score, by score-wide index.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoteInfo {
    pub syllable: u32,
    pub position: StaffPosition,
    pub shape: NoteShape,
    pub liquescent: bool,
    pub morae: u8,
    pub episema: bool,
    pub span: std::ops::Range<usize>,
    pub clef: Clef,
    /// Semitone shift from alterations in force: −1 flat, +1 sharp.
    pub alteration: i8,
    pub vowel: Option<char>,
}

/// The drop cap and its annotations, sized at engrave time; layout indents the first
/// `lines` staves to make room.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InitialBox {
    pub text: String,
    /// The syllable the letter came from.
    pub syllable: u32,
    /// Font size and width of the initial at its nominal height, in staff spaces. They size
    /// the column; layout scales the capital to the staves it spans.
    pub size: f32,
    pub width: f32,
    /// The initial's width in ems: its advance, and its ink beyond it (see `initial::overhang`).
    pub advance_em: f32,
    /// How far its ink reaches left of where it is set, and below its baseline, in ems.
    pub lead_em: f32,
    pub depth_em: f32,
    /// How far the capital's ink rises above its cap height, and so above the first staff's
    /// top line (an accent, an ascender, the apex of an A), in staff spaces.
    pub above: f32,
    /// The face's descent in ems, for a capital with a tail.
    pub descent: f32,
    pub lines: usize,
    /// Annotation lines, top first, with their widths.
    pub annotations: Vec<(String, f32)>,
    pub annotation_size: f32,
    pub annotation_ascent: f32,
    /// Its size as a share of the height it spans ([`StyleOptions::initial_scale`]).
    pub scale: f32,
    /// Space before its column ([`StyleOptions::initial_margin`]).
    pub before: f32,
}

impl InitialBox {
    /// Width of the column the initial and its annotations share.
    pub fn column(&self) -> f32 {
        self.annotations.iter().map(|a| a.1).fold(self.width, f32::max)
    }

    /// A one-staff initial smaller than the staff and its lyrics ([`StyleOptions::initial_scale`]
    /// below 1): its top stands below the staff's top line, and its annotations just above it.
    pub fn lowered(&self) -> bool {
        self.lines == 1 && self.scale < 1.0
    }
}

/// A score engraved independently of width. Lay it out with [`Engraving::layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct Engraving {
    pub(crate) fits: crate::layout::Fits,
    pub(crate) segments: Vec<Segment>,
    pub(crate) initial: Option<InitialBox>,
    pub(crate) clef: Clef,
    pub(crate) notes: Vec<NoteInfo>,
    pub(crate) syllable_text: Vec<Arc<str>>,
    pub(crate) syllable_word: Vec<u32>,
    /// Each syllable's source span, and each bar's, in source order.
    pub(crate) syllable_spans: Vec<std::ops::Range<usize>>,
    pub(crate) bar_spans: Vec<std::ops::Range<usize>>,
    pub(crate) lyric_size: f32,
    pub(crate) hyphen: f32,
    /// A hyphen between every two syllables of a word ([`Hyphens::EverySyllable`]).
    pub(crate) every_hyphen: bool,
    /// The last line's staff ends at its ink ([`StyleOptions::short_last_staff`]).
    pub(crate) short_last_staff: bool,
    /// Each phrase on a line of its own ([`StyleOptions::phrase_lines`]).
    pub(crate) phrase_lines: bool,
    /// The lyric baseline's drop below the staff ([`StyleOptions::lyric_drop`]).
    pub(crate) lyric_drop: f32,
    pub(crate) word_space: f32,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    pub(crate) alt_text: String,
    pub(crate) pauses: Vec<(u32, PauseKind)>,
    /// The segment each pause is drawn in, parallel to `pauses`.
    pub(crate) pause_segments: Vec<usize>,
    pub(crate) custos_never: bool,
    /// The lowest note's staff position, or 0 for a score without notes.
    pub(crate) lowest: StaffPosition,
    /// The first note after each segment, for its custos (so layout needn't scan ahead).
    pub(crate) next_note: Vec<Option<StaffPosition>>,
    /// The segments from here on have no ink, only text, so a line of them alone draws no
    /// staff; the segments' count when every segment has ink or none has.
    pub(crate) inkless_from: usize,
    /// What engraving found: the `engrave::` and `text::` codes in docs/diagnostics.md.
    pub diagnostics: Vec<Diagnostic>,
}

/// Gap between a clef, bar or accidental and the notes beside it in one syllable (exsurge's
/// `interSyllabicMultiplier`). Layout sets the gaps between syllables.
pub(crate) const SYLLABLE_GAP: f32 = INTRA * 2.5;
const ACCIDENTAL_GAP: f32 = INTRA * 2.0;
/// Least room between a mora and a notehead of the next neume level with it: the room the
/// mora leaves after its own note.
const MORA_CLEARANCE: f32 = 0.26;
/// GregorioTeX's default `\gresetunbreakablesyllablenotes{10}{4}{4}`: a syllable of at least
/// this many notes may break between its note groups, but not within this many of either end.
const MELISMA_NOTES: usize = 10;
const MELISMA_END_NOTES: usize = 4;
/// The least space between the texts of two words, in ems of the lyrics: GregorioTeX's
/// `interwordspacetext` (0.17 cm against 10 pt lyrics). The font's own space is narrower, and
/// set words ran together.
const WORD_SPACE: f32 = 0.48;
/// A staff's height from its top line to its bottom line, in staff spaces.
pub(crate) const STAFF_HEIGHT: f32 = 6.0;
/// Annotation size relative to the lyrics.
pub(crate) const ANNOTATION_RATIO: f32 = 0.75;
const DEFAULT_CLEF: Clef = Clef {
    kind: ClefKind::Do,
    line: 4,
    flat: false,
    span: 0..0,
};

/// `/` in the notes: GregorioTeX's `interelementspace` (0.069 cm) on its default staff, whose
/// interline is 0.288 cm.
const SMALL_SPACE: f32 = 0.48;
/// `//` in the notes: GregorioTeX's `largerspace` (0.109 cm).
const MEDIUM_SPACE: f32 = 0.76;
/// A space in the notes: GregorioTeX's `glyphspace` (0.219 cm).
const LARGE_SPACE: f32 = 1.52;

/// The spaces written inside notes.
fn space_width(s: Space) -> f32 {
    match s {
        Space::Zero => 0.0,
        Space::Tiny => INTRA * 0.5,
        Space::Half => INTRA * 0.5,
        Space::Small => SMALL_SPACE,
        Space::Medium => MEDIUM_SPACE,
        Space::Large | Space::LargeNoBreak => LARGE_SPACE,
        Space::Scaled(f) => INTRA * f,
    }
}

/// Places a glyph so its ink starts at `left`.
fn ink_at(glyph: G, left: f32, y: f32, role: Ink, note: Option<u32>) -> (Piece, f32) {
    let (a, _, c, _) = glyph.ink();
    (
        Piece {
            mark: Mark::Glyph { glyph, x: left - a, y },
            role,
            note,
            through: None,
        },
        c - a,
    )
}

fn rect(x: f32, top: StaffPosition, bottom: StaffPosition, role: Ink) -> Piece {
    let y = -(top as f32);
    Piece {
        mark: Mark::Rect {
            x,
            y,
            w: STEM,
            h: (top - bottom) as f32,
        },
        role,
        note: None,
        through: None,
    }
}

/// How much wider than the regular face a style without a face of its own is measured: a
/// synthesized bold is about this much wider.
const SYNTHETIC_WIDENING: f32 = 0.03;

/// The width to add to run `r` measured with the regular face, where the measure has no face
/// for its style; warns of it once.
#[cold]
fn synthetic_face(
    measure: &dyn TextMeasure,
    r: &LyricRun,
    size: f32,
    sink: &mut Sink,
    warned: &mut bool,
    syl: &crate::score::Syllable,
) -> f32 {
    if !*warned {
        sink.info(
            syl.span.clone(),
            "text::synthetic-face",
            "no face for this style; measured with the regular face widened 3%",
        );
        *warned = true;
    }
    measure.advance(&r.text, TextStyle::REGULAR) * size * SYNTHETIC_WIDENING
}

/// The gap between a `cb` clef and its key flat, in staff spaces.
const KEY_FLAT_GAP: f32 = 0.2;

pub(crate) fn clef_pieces(clef: &Clef, left: f32) -> (Vec<Piece>, f32) {
    let glyph = if clef.kind == ClefKind::Do { G::DoClef } else { G::FaClef };
    let p = clef.position();
    let (piece, w) = ink_at(glyph, left, -(p as f32), Ink::Clef, None);
    let mut out = vec![piece];
    let mut right = left + w;
    if clef.flat {
        // The key flat sits on B: a step below do, or three steps above fa.
        let mut b = if clef.kind == ClefKind::Do { p - 1 } else { p + 3 };
        if b > 4 {
            b -= 7;
        }
        if b < -4 {
            b += 7;
        }
        let (piece, w) = ink_at(G::Flat, right + KEY_FLAT_GAP, -(b as f32), Ink::Clef, None);
        out.push(piece);
        right += KEY_FLAT_GAP + w;
    }
    (out, right)
}

/// How wide a clef is drawn, its key flat included: [`clef_pieces`]'s width, without the
/// pieces.
pub(crate) fn clef_width(clef: &Clef) -> f32 {
    let ink = |g: G| {
        let (a, _, c, _) = g.ink();
        c - a
    };
    let w = ink(if clef.kind == ClefKind::Do { G::DoClef } else { G::FaClef });
    if clef.flat { w + (KEY_FLAT_GAP + ink(G::Flat)) } else { w }
}

pub(crate) fn custos_piece(position: StaffPosition, left: f32) -> (Piece, f32) {
    let glyph = match (position <= 2, position.rem_euclid(2) == 1) {
        (true, true) => G::CustosLong,
        (true, false) => G::CustosShort,
        (false, true) => G::CustosDescLong,
        (false, false) => G::CustosDescShort,
    };
    ink_at(glyph, left, -(position as f32), Ink::Custos, None)
}

/// The distance between the centres of the two bars of a `::`: GregorioTeX's
/// `divisiofinalissep` (0.109 cm, 0.76 staff spaces) between them, plus a bar's width.
const FINALIS_SEP: f32 = 0.76 + STEM;

/// The dotted full bar `:?`: a dash this long at every staff position from the top line down.
const DOTTED_BAR_DASH: f32 = 0.6;

fn bar_pieces(kind: BarKind, high: bool, left: f32) -> (Vec<Piece>, f32) {
    let shift = if high { 2 } else { 0 };
    let bar = |top: StaffPosition, bottom: StaffPosition| rect(left, top + shift, bottom + shift, Ink::Bar);
    match kind {
        BarKind::Virgula => {
            let (p, w) = ink_at(G::Virgula, left, -(3 + shift) as f32, Ink::Bar, None);
            (vec![p], w)
        }
        BarKind::Minimis => (vec![bar(4, 3)], STEM),
        BarKind::Quarter => (vec![bar(4, 2)], STEM),
        BarKind::Half => (vec![bar(2, -2)], STEM),
        BarKind::Full => (vec![bar(3, -3)], STEM),
        BarKind::DottedFull => {
            let mut out = Vec::new();
            let mut y = -3.0;
            while y < 3.0 {
                out.push(Piece {
                    mark: Mark::Rect {
                        x: left,
                        y,
                        w: STEM,
                        h: DOTTED_BAR_DASH,
                    },
                    role: Ink::Bar,
                    note: None,
                    through: None,
                });
                y += 1.0;
            }
            (out, STEM)
        }
        BarKind::Double => {
            // Two thin bars, as GregorioTeX draws `::`.
            let second = left + FINALIS_SEP;
            (vec![bar(3, -3), rect(second, 3 + shift, -3 + shift, Ink::Bar)], FINALIS_SEP + STEM)
        }
        BarKind::Dominican(n) => {
            // `;1`–`;8`: a bar an interline and a half long, as GregorioTeX draws them. An odd
            // one rises from line (n+1)/2; an even one hangs from line n/2+1. Lines count from
            // the bottom, so `;7` and `;8` reach above the staff.
            let n = n as StaffPosition;
            let (top, bottom) = if n % 2 == 1 { (n - 1, n - 4) } else { (n - 3, n - 6) };
            (vec![bar(top, bottom)], STEM)
        }
    }
}

struct Run {
    notes: Vec<Note>,
    ids: Vec<u32>,
}

struct Engraver<'a> {
    style: &'a StyleOptions,
    rules: &'a VowelRules,
    sink: Sink,
    segments: Vec<Segment>,
    notes: Vec<NoteInfo>,
    pitch: PitchState,
    initial_clef: Option<Clef>,
    pauses: Vec<(u32, PauseKind)>,
    pause_segments: Vec<usize>,
    /// Staff position and diatonic steps from C4 in source order. A custos looks
    /// through clef changes to the next note, even in a later syllable.
    note_positions: Vec<(StaffPosition, i8)>,
}

/// The segment being built.
struct Open {
    pieces: Vec<Piece>,
    signs: Vec<neume::Sign>,
    heads: Vec<HeadBox>,
    bars: Vec<BarBox>,
    x: f32,
    gap: Option<f32>,
    starts_with_clef: bool,
    starts_with_bar: bool,
    light_bars: bool,
    clef_custos: Option<Piece>,
    empty: bool,
}

impl Open {
    fn new() -> Open {
        Open {
            pieces: Vec::new(),
            signs: Vec::new(),
            heads: Vec::new(),
            bars: Vec::new(),
            x: 0.0,
            gap: None,
            starts_with_clef: false,
            starts_with_bar: false,
            light_bars: true,
            clef_custos: None,
            empty: true,
        }
    }

    /// Where the next item starts: after the gap written before it, or `default`.
    fn advance(&mut self, default: f32) -> f32 {
        if !self.empty {
            self.x += self.gap.take().unwrap_or(default);
        } else {
            self.gap = None;
        }
        self.empty = false;
        self.x
    }
}

/// Split contiguous notes and distribute any double mora in both the drawing and timing.
pub(crate) fn split_run(notes: &mut [Note], infos: &mut [NoteInfo]) -> Vec<neume::Split> {
    let splits = neume::split(notes);
    // A double mora after a neume ending on two pitches (`hg..`) is one mora for each of
    // its last two notes, as Gregorio reads it: a dot after the neume at each note's height.
    for s in &splits {
        if s.end - s.start >= 2 {
            let (a, b) = (s.end - 2, s.end - 1);
            if notes[b].morae == 2 && notes[a].morae == 0 && notes[a].position != notes[b].position {
                if let Some(side) = notes[b].first_mora.take() {
                    notes[a].mora_placement = side;
                }
                notes[a].morae = 1;
                notes[b].morae = 1;
                for k in [a, b] {
                    infos[k].morae = 1;
                }
            }
        }
    }
    splits
}

impl Engraver<'_> {
    fn announce(&self, index: usize, clef: &Clef) -> Option<i8> {
        let p = self.note_positions.get(index)?.1 + clef.c4_position();
        (-6..=6).contains(&p).then_some(p)
    }

    fn flush(&mut self, run: &mut Run, open: &mut Open, syllable: u32) {
        if run.notes.is_empty() {
            return;
        }
        let next_note = self.note_positions.get(*run.ids.last().unwrap_or(&0) as usize + 1).map(|n| n.0);
        let splits = split_run(&mut run.notes, &mut self.notes[run.ids[0] as usize..]);
        let mut x = open.advance(SYLLABLE_GAP);
        // The ink boxes (right, top, bottom) of the last neume's morae, which hang past its
        // last note into the gap after it.
        let mut morae: Vec<(f32, f32, f32)> = Vec::new();
        for (k, s) in splits.iter().enumerate() {
            let notes = &run.notes[s.start..s.end];
            let next = run.notes.get(s.end).map(|n| n.position).or(next_note);
            let base = run.ids[s.start];
            if s.kind == neume::Kind::Porrectus || s.kind == neume::Kind::PorrectusFlexus {
                let d = notes[0].position - notes[1].position;
                if d > 4 {
                    self.sink.info(
                        notes[0].span.start..notes[1].span.end,
                        "engrave::wide-porrectus",
                        "no porrectus glyph spans more than a fifth; drawn as two puncta",
                    );
                }
            }
            let mut built = neume::build(s.kind, notes, next, base);
            let fused = notes[0].fused && s.start > 0;
            let seam = x;
            if fused {
                x -= neume::extent(&built.pieces).map_or(0.0, |p| p.0);
            }
            neume::add_markings(&mut built, s.kind, notes, base);
            // A neume that follows a dotted note with no space, or only the narrow space within
            // a syllable, can cover the dot (`h.iv` with the `h` on a line, its dot raised into
            // the space the `i` sits in): push it on until its noteheads clear the dot.
            let push = built
                .heads
                .iter()
                .flat_map(|h| {
                    morae
                        .iter()
                        .filter(|&&(_, top, bottom)| top < h.bottom && bottom > h.top)
                        .map(move |&(right, _, _)| right + MORA_CLEARANCE - (x + h.x))
                })
                .fold(0.0f32, f32::max);
            // Only heads still touching after mora clearance share a connector.
            if fused && push == 0.0 {
                let a = run.notes[s.start - 1].position;
                let b = notes[0].position;
                if a != b {
                    let mut join = rect(seam - STEM / 2.0, a.max(b), a.min(b), Ink::Stem);
                    join.note = Some(base);
                    open.pieces.push(join);
                }
            }
            x += push;
            morae.clear();
            for p in &built.pieces {
                if p.role == Ink::Mora
                    && let Mark::Glyph { glyph, x: mx, y } = p.mark
                {
                    let (_, top, right, bottom) = glyph.ink();
                    morae.push((x + mx + right, y + top, y + bottom));
                }
                open.pieces.push(p.shifted(x));
            }
            open.signs.extend(built.signs.iter().map(|s| s.shifted(x)));
            for h in &built.heads {
                let (cx, y, w, height) = h.hit_box();
                let [l, t, r, b] = h.hit_rect();
                open.heads.push(HeadBox {
                    note: base + h.index as u32,
                    x: cx + x,
                    y,
                    w,
                    h: height,
                    hit: [l + x, t, r + x, b],
                });
            }
            if k + 1 < splits.len() && !run.notes[s.end].fused {
                x += built.width + s.trailing.unwrap_or(INTRA);
            } else {
                x += built.width;
            }
        }
        open.x = x;
        for (i, n) in run.notes.iter().enumerate() {
            let id = run.ids[i] as usize;
            if let Some(info) = self.notes.get_mut(id) {
                info.syllable = syllable;
            }
            let _ = n;
        }
        run.notes.clear();
        run.ids.clear();
    }

    fn close(&mut self, open: Open, syllable: u32, first: bool, word_start: bool, space_before: f32) -> Option<usize> {
        if open.pieces.is_empty() && !first {
            return None;
        }
        let mut open = open;
        neume::clear_ledgers(&mut open.pieces);
        let ink = neume::extent(&open.pieces);
        let walled = open.pieces.iter().any(|p| matches!(p.role, Ink::Bar | Ink::Clef | Ink::Custos));
        let spacing = if walled {
            None
        } else {
            neume::extent(open.pieces.iter().filter(|p| p.role != Ink::Ledger))
        };
        // Signs above the staff go in last, clear of everything else and out of the spacing.
        let heads: Vec<[f32; 4]> = open
            .heads
            .iter()
            .map(|h| [h.x - h.w / 2.0, h.y - h.h / 2.0, h.x + h.w / 2.0, h.y + h.h / 2.0])
            .collect();
        neume::place_signs(&open.signs, &heads, &mut open.pieces);
        // Numbers count from the segment's first note and bar, so the body reads the same
        // wherever the segment stands.
        let note_base = open
            .pieces
            .iter()
            .flat_map(|p| p.note)
            .chain(open.heads.iter().map(|h| h.note))
            .min()
            .unwrap_or(0);
        let bar_base = open.bars.iter().map(|b| b.bar).min().unwrap_or(0);
        for p in &mut open.pieces {
            p.note = p.note.map(|n| n - note_base);
            p.through = p.through.map(|n| n - note_base);
        }
        for h in &mut open.heads {
            h.note -= note_base;
        }
        for b in &mut open.bars {
            b.bar -= bar_base;
        }
        // The score's opening clef is drawn at the start of the first line even when a clef
        // change follows it at once, as in `(c4) (c3)`: Gregorio shows both.
        let starts_with_clef = open.starts_with_clef && !(self.segments.is_empty() && self.initial_clef.is_some());
        let light_bars = open.light_bars && !open.bars.is_empty();
        self.segments.push(Segment {
            syllable,
            note_base,
            bar_base,
            after: Break::Allowed,
            clef: self.pitch.clef.clone(),
            suppress_custos: false,
            body: Arc::new(SegmentInk {
                first,
                word_start,
                pieces: open.pieces,
                heads: open.heads,
                bars: open.bars,
                ink,
                spacing,
                lyric: None,
                alt: None,
                euouae: false,
                space_before,
                starts_with_clef,
                starts_with_bar: open.starts_with_bar,
                light_bars,
                clef_custos: open.clef_custos,
            }),
        });
        Some(self.segments.len() - 1)
    }
}

/// Pitch information needed by both engraving and a library summary.
pub(crate) struct PitchState {
    clef: Clef,
    alteration: Vec<(StaffPosition, i8)>,
    scope: AlterationScope,
}

impl PitchState {
    pub(crate) fn new(scope: AlterationScope) -> Self {
        Self {
            clef: DEFAULT_CLEF,
            alteration: Vec::new(),
            scope,
        }
    }

    pub(crate) fn set_clef(&mut self, clef: &Clef) {
        self.alteration.clear();
        self.clef = clef.clone();
    }

    pub(crate) fn note(&mut self, syllable: u32, n: &Note) -> NoteInfo {
        let alteration = self.alteration_of(n.position);
        if self.scope == AlterationScope::Note {
            self.alteration.retain(|(p, _)| *p != n.position);
        }
        NoteInfo {
            syllable,
            position: n.position,
            shape: n.shape,
            liquescent: n.is_liquescent(),
            morae: n.morae,
            episema: n.episema.is_some(),
            span: n.span.clone(),
            clef: self.clef.clone(),
            alteration,
            vowel: None,
        }
    }

    /// Apply an accidental and say whether it changed the pitch.
    pub(crate) fn alter(&mut self, a: &crate::score::Alteration) -> bool {
        let delta = match a.kind {
            AlterationKind::Flat => -1,
            AlterationKind::Natural => 0,
            AlterationKind::Sharp => 1,
        };
        let changed = self.alteration_of(a.position) != delta;
        self.alteration.push((a.position, delta));
        changed
    }

    fn alteration_of(&self, position: StaffPosition) -> i8 {
        let clef = &self.clef;
        if let Some((_, a)) = self.alteration.iter().rev().find(|(p, _)| *p == position) {
            return *a;
        }
        if clef.flat {
            let b = if clef.kind == ClefKind::Do {
                clef.position() - 1
            } else {
                clef.position() + 3
            };
            if (position - b).rem_euclid(7) == 0 {
                return -1;
            }
        }
        0
    }

    pub(crate) fn reset_alterations(&mut self, word: bool, bar: bool) {
        let clear = match self.scope {
            AlterationScope::Line => false,
            AlterationScope::Word => word,
            AlterationScope::Bar => bar,
            AlterationScope::WordOrBar | AlterationScope::Note => word || bar,
        };
        if clear {
            self.alteration.clear();
        }
    }
}

/// Psalm marks follow the syllable's notes but precede its trailing bars.
pub(crate) fn add_psalm_marks(
    text: &str,
    end: u32,
    before: usize,
    pauses: &mut Vec<(u32, PauseKind)>,
    mut segments: Option<&mut Vec<usize>>,
) {
    let mut at = before + pauses[before..].partition_point(|p| p.0 < end);
    for c in text.chars() {
        let kind = match c {
            '*' => PauseKind::Mediant,
            '†' => PauseKind::Flex,
            _ => continue,
        };
        pauses.insert(at, (end, kind));
        if let Some(segments) = &mut segments {
            segments.insert(at, usize::MAX);
        }
        at += 1;
    }
}

impl Score {
    /// Engraves the score: neumes, signs and lyric boxes, independent of width. The
    /// engraving comes shared, as the layouts made from it share it.
    #[must_use]
    pub fn engrave(&self, measure: &dyn TextMeasure, style: &StyleOptions) -> Arc<Engraving> {
        let mut pass = self.pass(measure, style, false);
        for (si, syl) in self.syllables.iter().enumerate() {
            pass.syllable(self, si, syl);
        }
        Arc::new(pass.finish(self).0)
    }

    /// Sets up engraving: the vowel rules, the text metrics and the initial.
    fn pass<'a>(&self, measure: &'a dyn TextMeasure, style: &'a StyleOptions, marks: bool) -> Pass<'a> {
        let language = self.header.get("language");
        let rules = style.vowels.as_ref().or_else(|| language.and_then(VowelRules::builtin_ref));
        let mut e = Engraver {
            style,
            rules: rules.unwrap_or_else(|| VowelRules::builtin_ref("la").unwrap()),
            sink: Sink::default(),
            segments: Vec::new(),
            notes: Vec::new(),
            pitch: PitchState::new(style.alterations),
            initial_clef: None,
            pauses: Vec::new(),
            pause_segments: Vec::new(),
            note_positions: Vec::new(),
        };
        if let Some(lang) = language
            && rules.is_none()
        {
            e.sink.info(
                self.header.span("language").unwrap_or(0..0),
                "engrave::vowel-rules",
                format!("no vowel rules for `{lang}`; centering with the Latin rules"),
            );
        }
        let mut origin = DEFAULT_CLEF.c4_position();
        for syl in &self.syllables {
            for f in &syl.notation {
                match f {
                    Figure::Clef(c) => origin = c.c4_position(),
                    Figure::Note(n) => e.note_positions.push((n.position, n.position - origin)),
                    _ => {}
                }
            }
        }

        let size = style.lyric_size;
        let hyphen = measure.advance("-", TextStyle::REGULAR) * size;
        let word_space = measure.advance(" ", TextStyle::REGULAR).max(WORD_SPACE) * size;
        let (ascent, descent) = measure.vertical(TextStyle::REGULAR);

        // The drop cap comes off the first syllable with text; the rest of it is the lyric.
        let mut initial = None;
        let mut first_lyric: Option<(usize, Lyric)> = None;
        // Only a syllable with no notes before it: the initial is drawn on the first line.
        let first_texted = self.syllables.iter().position(|s| !s.text.is_empty()).filter(|&si| {
            self.syllables[..si]
                .iter()
                .all(|s| !s.notation.iter().any(|f| matches!(f, Figure::Note(_))))
        });
        let setting = match style.initial {
            Initial::Auto => match self.header.get("initial-style").map(str::trim) {
                Some("0") => Initial::None,
                Some("2") => Initial::Lines(2),
                _ => Initial::Lines(1),
            },
            explicit => explicit,
        };
        if let Initial::Lines(n) = setting
            && n > 0
            && let Some(si) = first_texted
            && let Some((text, rest)) = initial::split_initial(&self.syllables[si].text)
        {
            // A nominal staff-to-staff distance (the staff, lyrics below it, and the gaps)
            // sizes the column the breaker indents for; layout sizes the capital itself to
            // the staves it actually spans. A one-staff initial runs from the staff's top line
            // down to the lyrics. Only layout knows which low notes fall on that first line.
            let line_pitch = crate::layout::BASELINE_PITCH;
            let lines = n.min(initial::MAX_LINES) as usize;
            let scale = style.sanitized_initial_scale();
            let cap = if lines == 1 {
                let drop = if scale < 1.0 {
                    style.sanitized_lyric_drop()
                } else {
                    let lowest = e.note_positions.iter().map(|n| n.0).min().unwrap_or(0);
                    crate::layout::text_drop(style.sanitized_lyric_drop(), lowest)
                };
                STAFF_HEIGHT + drop
            } else {
                STAFF_HEIGHT + line_pitch * (lines - 1) as f32
            };
            let initial_size = cap / CAP_HEIGHT * scale;
            let annotation_size = size * ANNOTATION_RATIO;
            let annotations = if style.annotation {
                initial::annotations(&self.header, style.mode_case)
                    .into_iter()
                    .map(|a| {
                        let w = measure.advance(&a, TextStyle::REGULAR) * annotation_size;
                        (a, w)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            // The column holds the capital's ink, which for a few letters runs past its advance.
            let (lead, tail) = initial::overhang(&text);
            let advance_em = initial::advance(&text, |t| measure.advance(t, TextStyle::REGULAR)) + lead + tail;
            initial = Some(InitialBox {
                width: advance_em * initial_size,
                advance_em,
                lead_em: lead,
                depth_em: initial::depth(&text),
                above: initial::rise(&text) * initial_size,
                descent,
                text,
                syllable: si as u32,
                size: initial_size,
                lines,
                annotations,
                annotation_size,
                annotation_ascent: ascent * annotation_size,
                scale,
                before: style.sanitized_initial_margin(),
            });
            first_lyric = Some((si, rest));
        }
        Pass {
            e,
            measure,
            size,
            hyphen,
            word_space,
            ascent,
            descent,
            initial,
            first_lyric,
            syllable_text: Vec::new(),
            syllable_spans: Vec::with_capacity(self.syllables.len()),
            bar_spans: Vec::new(),
            syllable_word: Vec::new(),
            alt_text: String::new(),
            word: 0,
            warned_face: false,
            pending_break: None,
            nocustos: false,
            can_announce: false,
            marks: marks.then(|| Vec::with_capacity(self.syllables.len() + 1)),
        }
    }
}

/// Engraving under way: the engraver and what it has carried from one syllable to the next.
struct Pass<'a> {
    e: Engraver<'a>,
    measure: &'a dyn TextMeasure,
    size: f32,
    hyphen: f32,
    word_space: f32,
    ascent: f32,
    descent: f32,
    initial: Option<InitialBox>,
    /// The syllable the initial came from, and the rest of its text.
    first_lyric: Option<(usize, Lyric)>,
    syllable_text: Vec<Arc<str>>,
    syllable_spans: Vec<std::ops::Range<usize>>,
    bar_spans: Vec<std::ops::Range<usize>>,
    syllable_word: Vec<u32>,
    alt_text: String,
    word: u32,
    warned_face: bool,
    /// A break written in a syllable of its own, for the next segment.
    pending_break: Option<Break>,
    nocustos: bool,
    /// A note since the last break, custos or clef.
    can_announce: bool,
    /// The state before each syllable and after the last, when kept for an [`EngraveCache`].
    marks: Option<Vec<Resume>>,
}

/// What engraving carries into a syllable, and how much it has made by then. A syllable
/// engraves the same from the same mark.
#[derive(Clone, Debug, PartialEq)]
struct Resume {
    segments: usize,
    notes: usize,
    pauses: usize,
    bars: usize,
    diagnostics: usize,
    alt_text: usize,
    word: u32,
    alt_empty: bool,
    clef: Clef,
    initial_clef: Option<Clef>,
    alteration: Vec<(StaffPosition, i8)>,
    pending_break: Option<Break>,
    nocustos: bool,
    can_announce: bool,
    warned_face: bool,
    /// What may happen after the last segment so far, which a later syllable may change.
    last_after: Option<Break>,
}

impl Pass<'_> {
    fn mark(&self) -> Resume {
        Resume {
            segments: self.e.segments.len(),
            notes: self.e.notes.len(),
            pauses: self.e.pauses.len(),
            bars: self.bar_spans.len(),
            diagnostics: self.e.sink.items.len(),
            alt_text: self.alt_text.len(),
            word: self.word,
            alt_empty: self.alt_text.is_empty(),
            clef: self.e.pitch.clef.clone(),
            initial_clef: self.e.initial_clef.clone(),
            alteration: self.e.pitch.alteration.clone(),
            pending_break: self.pending_break,
            nocustos: self.nocustos,
            can_announce: self.can_announce,
            warned_face: self.warned_face,
            last_after: self.e.segments.last().map(|s| s.after),
        }
    }

    /// Engraves syllable `si` of `score`.
    fn syllable(&mut self, score: &Score, si: usize, syl: &crate::score::Syllable) {
        let mark = self.marks.is_some().then(|| self.mark());
        if let (Some(marks), Some(m)) = (&mut self.marks, mark) {
            marks.push(m);
        }
        let si = si as u32;
        if syl.word_start && si > 0 {
            self.word += 1;
        }
        self.syllable_word.push(self.word);
        let plain = syl.text.plain();
        if !plain.is_empty() {
            if syl.word_start && !self.alt_text.is_empty() {
                self.alt_text.push(' ');
            }
            self.alt_text.push_str(&plain);
        }
        self.syllable_text.push(plain.into());
        self.syllable_spans.push(syl.span.clone());
        self.e.pitch.reset_alterations(syl.word_start, false);
        let pauses_before = self.e.pauses.len();
        // This syllable's notes are the ones pushed from here on.
        let notes_from = self.e.notes.len();

        let mut open = Open::new();
        let mut run = Run {
            notes: Vec::new(),
            ids: Vec::new(),
        };
        let mut first_seg = true;
        let mut space_before = 0.0;
        let mut seg_ids: Vec<usize> = Vec::new();
        let only_clef =
            syl.alt.is_empty() && syl.text.is_empty() && syl.notation.iter().all(|f| matches!(f, Figure::Clef(_) | Figure::Space(_)));
        let total_notes = syl.notation.iter().filter(|f| matches!(f, Figure::Note(_))).count();
        let glued = syl.euouae
            || syl.no_break_within
            || syl.no_break_before
            || score.syllables.get(si as usize + 1).is_some_and(|s| s.no_break_before);
        let mut notes_before = 0usize;
        // A break between note groups is allowed only inside a long melisma, away from its ends.
        let melisma_break = |notes_before: usize| {
            !glued && total_notes >= MELISMA_NOTES && notes_before >= MELISMA_END_NOTES && total_notes - notes_before >= MELISMA_END_NOTES
        };

        for f in &syl.notation {
            match f {
                Figure::Note(n) => {
                    let id = self.e.notes.len() as u32;
                    self.e.notes.push(self.e.pitch.note(si, n));
                    run.notes.push(n.clone());
                    run.ids.push(id);
                    self.can_announce = true;
                    notes_before += 1;
                }
                Figure::Space(s) => {
                    self.e.flush(&mut run, &mut open, si);
                    let cut = match *s {
                        Space::Small | Space::Medium | Space::Half => true,
                        Space::Scaled(f) => f > 0.0,
                        _ => false,
                    };
                    if !open.empty && (*s == Space::Large || cut && melisma_break(notes_before)) {
                        let o = std::mem::replace(&mut open, Open::new());
                        if let Some(k) = self.e.close(o, si, first_seg, syl.word_start, space_before) {
                            if *s != Space::Large {
                                self.e.segments[k].after = Break::InMelisma;
                            }
                            seg_ids.push(k);
                            first_seg = false;
                        }
                        space_before = space_width(*s);
                    } else {
                        open.gap = Some(open.gap.unwrap_or(0.0) + space_width(*s));
                    }
                }
                Figure::Clef(c) => {
                    self.e.flush(&mut run, &mut open, si);
                    let old = &self.e.pitch.clef;
                    if std::mem::take(&mut self.can_announce)
                        && (old.kind, old.line, old.flat) != (c.kind, c.line, c.flat)
                        && self.e.style.custos != CustosPolicy::Never
                        && let Some(pos) = self.e.announce(self.e.notes.len(), old)
                    {
                        let (piece, w) = custos_piece(pos, 0.0);
                        if open.empty {
                            // The line breaker decides whether the clef opens a line.
                            open.clef_custos = Some(piece.shifted(-w - SYLLABLE_GAP));
                        } else {
                            let x = open.advance(SYLLABLE_GAP);
                            open.pieces.push(piece.shifted(x));
                            open.x = x + w;
                        }
                    }
                    self.e.pitch.set_clef(c);
                    if self.e.initial_clef.is_none() && self.e.segments.is_empty() && only_clef {
                        self.e.initial_clef = Some(c.clone());
                        continue;
                    }
                    if open.empty {
                        open.starts_with_clef = true;
                    }
                    let x = open.advance(SYLLABLE_GAP);
                    let (pieces, right) = clef_pieces(c, x);
                    open.pieces.extend(pieces);
                    open.x = right;
                    open.gap.get_or_insert(SYLLABLE_GAP);
                }
                Figure::Alteration(a) => {
                    self.e.flush(&mut run, &mut open, si);
                    let changed = self.e.pitch.alter(a);
                    if a.soft && !changed {
                        continue;
                    }
                    let glyph = match a.kind {
                        AlterationKind::Flat => G::Flat,
                        AlterationKind::Natural => G::Natural,
                        AlterationKind::Sharp => G::Sharp,
                    };
                    let x = open.advance(SYLLABLE_GAP);
                    let y = -(a.position as f32);
                    let (_, top, _, bottom) = glyph.ink();
                    let center = y + f32::midpoint(top, bottom);
                    let mut left = x;
                    if a.parenthesized {
                        let (piece, w) = ink_at(G::ParenLeft, left, center, Ink::Accidental, None);
                        open.pieces.push(piece);
                        left += w + KEY_FLAT_GAP;
                    }
                    let (piece, w) = ink_at(glyph, left, y, Ink::Accidental, None);
                    open.pieces.push(piece);
                    open.x = left + w;
                    if a.parenthesized {
                        let (piece, w) = ink_at(G::ParenRight, open.x + KEY_FLAT_GAP, center, Ink::Accidental, None);
                        open.pieces.push(piece);
                        open.x += KEY_FLAT_GAP + w;
                    }
                    open.gap.get_or_insert(ACCIDENTAL_GAP * 0.5);
                }
                Figure::Bar(b) => {
                    self.e.flush(&mut run, &mut open, si);
                    self.e.pitch.reset_alterations(false, true);
                    // GregorioTeX reads past a custos or a clef to the bar, and so does this.
                    if open.pieces.iter().all(|p| matches!(p.role, Ink::Custos | Ink::Clef)) {
                        open.starts_with_bar = true;
                    }
                    open.light_bars &= matches!(b.kind, BarKind::Virgula | BarKind::Minimis | BarKind::Quarter);
                    let x = open.advance(SYLLABLE_GAP);
                    let (pieces, w) = bar_pieces(b.kind, b.high, x);
                    let (top, bottom) = pieces
                        .iter()
                        .map(Piece::y_extent)
                        .fold((f32::MAX, f32::MIN), |(t, b), (pt, pb)| (t.min(pt), b.max(pb)));
                    open.bars.push(BarBox {
                        bar: self.bar_spans.len() as u32,
                        x,
                        w,
                        top,
                        bottom,
                    });
                    self.bar_spans.push(b.span.clone());
                    open.pieces.extend(pieces);
                    open.x = x + w;
                    self.e.pauses.push((self.e.notes.len() as u32, PauseKind::Bar(b.kind)));
                    // The bar's ink is in the open segment, which closes next.
                    self.e.pause_segments.push(self.e.segments.len());
                    if melisma_break(notes_before) {
                        let o = std::mem::replace(&mut open, Open::new());
                        if let Some(k) = self.e.close(o, si, first_seg, syl.word_start, space_before) {
                            self.e.segments[k].after = Break::InMelisma;
                            seg_ids.push(k);
                            first_seg = false;
                        }
                        space_before = SYLLABLE_GAP;
                    }
                }
                Figure::Custos { position, .. } => {
                    self.e.flush(&mut run, &mut open, si);
                    self.can_announce = false;
                    let pos = position.or_else(|| self.e.announce(self.e.notes.len(), &self.e.pitch.clef));
                    if let Some(p) = pos {
                        let x = open.advance(SYLLABLE_GAP);
                        let (piece, w) = custos_piece(p, x);
                        open.pieces.push(piece);
                        open.x = x + w;
                    }
                }
                Figure::Break(b) => {
                    self.e.flush(&mut run, &mut open, si);
                    self.can_announce = false;
                    let brk = Break::Forced {
                        justify: b.justify,
                        custos: b.custos,
                    };
                    if open.empty {
                        self.pending_break = Some(brk);
                    } else {
                        let o = std::mem::replace(&mut open, Open::new());
                        if let Some(k) = self.e.close(o, si, first_seg, syl.word_start, space_before) {
                            self.e.segments[k].after = brk;
                            seg_ids.push(k);
                            first_seg = false;
                        }
                        space_before = 0.0;
                    }
                }
                Figure::NoCustos => self.nocustos = true,
            }
        }
        add_psalm_marks(
            &self.syllable_text[si as usize],
            self.e.notes.len() as u32,
            pauses_before,
            &mut self.e.pauses,
            Some(&mut self.e.pause_segments),
        );
        self.e.flush(&mut run, &mut open, si);
        if only_clef && self.e.initial_clef.as_ref().is_some_and(|c| *c == self.e.pitch.clef) && self.e.segments.is_empty() {
            return;
        }
        if let Some(k) = self.e.close(open, si, first_seg, syl.word_start, space_before) {
            seg_ids.push(k);
        }
        // A psalm mark belongs to its syllable's last segment.
        let last_seg = self.e.segments.len().saturating_sub(1);
        for s in self.e.pause_segments.iter_mut().skip(pauses_before).filter(|s| **s == usize::MAX) {
            *s = last_seg;
        }
        if seg_ids.is_empty() {
            return;
        }
        // A break written in its own syllable applies after the previous segment.
        if let Some(brk) = self.pending_break.take() {
            let k = seg_ids[0];
            // A syllable with text keeps its segment, and the break follows it.
            let break_only = syl.alt.is_empty()
                && syl.text.is_empty()
                && syl
                    .notation
                    .iter()
                    .all(|f| matches!(f, Figure::Break(_) | Figure::Space(_) | Figure::NoCustos));
            if break_only && k > 0 {
                self.e.segments[k - 1].after = brk;
                self.e.segments.truncate(k);
                return;
            }
            self.e.segments[*seg_ids.last().unwrap_or(&k)].after = brk;
        }
        if self.nocustos {
            if let Some(k) = seg_ids.last() {
                self.e.segments[*k].suppress_custos = true;
            }
            self.nocustos = false;
        }
        if syl.no_break_before {
            let k = seg_ids[0];
            if k > 0 && !matches!(self.e.segments[k - 1].after, Break::Forced { .. }) {
                self.e.segments[k - 1].after = Break::Forbidden;
            }
        }

        // The lyric goes under the first segment, its vowel over the first note.
        self.lyric(score, si, syl, seg_ids[0], notes_from);
        if syl.euouae {
            for &k in &seg_ids {
                self.e.segments[k].body_mut().euouae = true;
            }
        }
        if !syl.alt.is_empty() {
            self.above_lines(seg_ids[0], syl);
        }
    }

    /// Reserve the annotation's width along with the notes. Its baseline
    /// depends on the highest ink anywhere on the line, determined at layout.
    fn above_lines(&mut self, k: usize, syl: &crate::score::Syllable) {
        let runs = &syl.alt.runs;
        let size = self.size * ANNOTATION_RATIO;
        let mut width = 0.0;
        let (mut ascent, mut descent) = (0.9f32, 0.25f32);
        for r in runs {
            let (a, d) = self.measure.vertical(r.style);
            ascent = ascent.max(a);
            descent = descent.max(d);
            width += self.measure.advance(&r.text, r.style) * size;
            if !self.measure.has_face(r.style) {
                width += synthetic_face(self.measure, r, size, &mut self.e.sink, &mut self.warned_face, syl);
            }
        }
        let seg = self.e.segments[k].body_mut();
        let anchor = seg
            .heads
            .first()
            .map_or_else(|| seg.ink.map_or(0.0, |(l, r)| (l + r) / 2.0), |h| h.x);
        let left = anchor - width / 2.0;
        let (lead, tail) = lyric_top::overhang(runs, size);
        let widen = |(l, r): (f32, f32)| (l.min(left - lead), r.max(left + width + tail));
        seg.ink = Some(widen(seg.ink.unwrap_or_default()));
        seg.spacing = seg.spacing.map(widen);
        seg.alt = Some(AltBox {
            runs: runs.clone(),
            left,
            ink_left: left - lead,
            ascent: ascent * size,
            descent: descent * size,
        });
    }

    /// Sets a syllable's lyric under segment `k`, its first, and gives its vowel to its notes
    /// (`notes_from` on). Kept apart from [`Self::syllable`], as is what it calls, so that the
    /// loop over the notation stays small.
    #[inline(never)]
    fn lyric(&mut self, score: &Score, si: u32, syl: &crate::score::Syllable, k: usize, notes_from: usize) {
        let text = match &self.first_lyric {
            Some((i, rest)) if *i == si as usize => rest,
            _ => &syl.text,
        };
        if !text.is_empty() {
            let runs = text.runs.clone();
            // Each run's advance up to the end of each of its characters, measured once for
            // the width, the vowel's place and the letters' tops.
            let mut advances = Vec::with_capacity(runs.iter().map(|r| r.text.len()).sum());
            let mut starts = Vec::with_capacity(runs.len() + 1);
            for r in &runs {
                starts.push(advances.len());
                self.measure.prefix_advances(&r.text, r.style, &mut advances);
            }
            starts.push(advances.len());
            // A run's advance: the last of its prefixes'.
            let full = |i: usize| match advances[starts[i]..starts[i + 1]].last() {
                Some(&a) => a,
                None => self.measure.advance(&runs[i].text, runs[i].style),
            };
            // The advance of the first `chars` characters of the runs, in ems.
            let prefix = |chars: usize| {
                let mut left = chars;
                let mut w = 0.0;
                for (i, r) in runs.iter().enumerate() {
                    let n = starts[i + 1] - starts[i];
                    if left >= n {
                        w += full(i);
                        left -= n;
                    } else {
                        w += match left {
                            0 => self.measure.advance("", r.style),
                            _ => advances[starts[i] + left - 1],
                        };
                        break;
                    }
                }
                w
            };
            let mut width = 0.0;
            for (i, r) in runs.iter().enumerate() {
                width += full(i) * self.size;
                if !self.measure.has_face(r.style) {
                    width += synthetic_face(self.measure, r, self.size, &mut self.e.sink, &mut self.warned_face, syl);
                }
            }
            // The text's characters, those of runs marked consonantal masked out for the
            // vowel's search.
            let mut masked: Vec<char> = Vec::with_capacity(advances.len());
            for r in &runs {
                masked.extend(r.text.chars().map(|c| if r.consonant { '\u{0}' } else { c }));
            }
            let nucleus = text.center.clone().or_else(|| self.e.rules.nucleus(&masked));
            let seg = &self.e.segments[k];
            let anchor = match seg.heads.first() {
                Some(h) => h.x,
                None => seg.ink.map_or(0.0, |(l, r)| (l + r) / 2.0),
            };
            let center = match &nucleus {
                Some(r) => {
                    let before = prefix(r.start) * self.size;
                    let upto = prefix(r.end) * self.size;
                    (before + upto) / 2.0
                }
                None => width / 2.0,
            };
            if let Some(r) = &nucleus
                && let Some(c) = runs.iter().flat_map(|r| r.text.chars()).nth(r.start)
            {
                for n in &mut self.e.notes[notes_from..] {
                    n.vowel = Some(c);
                }
            }
            let next_word = score.syllables.get(si as usize + 1).is_none_or(|s| s.word_start);
            let tops = lyric_top::profile(&runs, &advances, &starts, self.size);
            // The box holds the text's ink, which a letter at either end (the hook of an `f`)
            // can carry past its advance.
            let (lead, tail) = lyric_top::overhang(&runs, self.size);
            self.e.segments[k].body_mut().lyric = Some(LyricBox {
                tops,
                runs,
                lead,
                tail,
                left: anchor - center,
                width,
                word_end: next_word,
                hyphenated: text
                    .runs
                    .iter()
                    .rev()
                    .find_map(|r| r.text.chars().next_back())
                    .is_some_and(|c| matches!(c, '-' | '\u{2010}')),
                lead_hyphen: false,
            });
        } else if self.first_lyric.as_ref().is_some_and(|(i, _)| *i == si as usize)
            && score.syllables.get(si as usize + 1).is_some_and(|s| !s.word_start)
        {
            self.initial_hyphen(k);
        }
    }

    /// The initial took the whole first syllable of a longer word (`E(f)o(g)dem`): GregorioTeX
    /// sets a hyphen under its notes, so the line doesn't seem to start a new word.
    #[cold]
    fn initial_hyphen(&mut self, k: usize) {
        let width = self.hyphen;
        let seg = &self.e.segments[k];
        let anchor = match seg.heads.first() {
            Some(h) => h.x,
            None => seg.ink.map_or(0.0, |(l, r)| (l + r) / 2.0),
        };
        self.e.segments[k].body_mut().lyric = Some(LyricBox {
            runs: vec![LyricRun {
                text: "-".into(),
                style: TextStyle::REGULAR,
                consonant: true,
            }],
            left: anchor - width / 2.0,
            width,
            word_end: false,
            hyphenated: true,
            lead_hyphen: true,
            lead: 0.0,
            tail: 0.0,
            tops: vec![(0.0, width, lyric_top::HYPHEN_TOP * self.size)],
        });
    }

    /// Ends the score, and puts the engraving together.
    fn finish(mut self, score: &Score) -> (Engraving, Option<Vec<Resume>>) {
        let mark = self.marks.is_some().then(|| self.mark());
        if let (Some(marks), Some(m)) = (&mut self.marks, mark) {
            marks.push(m);
        }
        let e = &mut self.e;
        // A score of only a clef still draws its staff and clef, as Gregorio does.
        if e.segments.is_empty() && e.initial_clef.is_some() {
            let last = score.syllables.len().saturating_sub(1) as u32;
            e.close(Open::new(), last, true, true, 0.0);
        }
        // A break pending here would have come from a syllable of its own at the end; but
        // that syllable's empty segment takes it (and is dropped), so none is left.
        debug_assert!(self.pending_break.is_none());

        // The initial is drawn on the first line, so its syllable must start there: a bar or
        // clef written before it (`(c4) (::) A(g)`) can't take a line of its own.
        if let Some(init) = &self.initial {
            for seg in e.segments.iter_mut().filter(|s| s.syllable < init.syllable) {
                if !matches!(seg.after, Break::Forced { .. }) {
                    seg.after = Break::Forbidden;
                }
            }
        }
        let e = self.e;
        let lowest = e.notes.iter().map(|n| n.position).min().unwrap_or(0);
        // Text after the last ink (a rubric after the final bar) draws no staff of its own.
        let inkless_from = match e.segments.iter().rposition(|s| !s.pieces.is_empty() || s.alt.is_some()) {
            Some(k) => k + 1,
            None => e.segments.len(),
        };
        let mut next_note = vec![None; e.segments.len()];
        let mut next = e.notes.len();
        for k in (0..e.segments.len().saturating_sub(1)).rev() {
            let following = &e.segments[k + 1];
            if following.has_notes() {
                next = following.note_base as usize;
            }
            next_note[k] = e.announce(next, &e.segments[k].clef);
        }
        let engraving = Engraving {
            fits: Default::default(),
            inkless_from,
            next_note,
            segments: e.segments,
            initial: self.initial,
            clef: e.initial_clef.unwrap_or(DEFAULT_CLEF),
            notes: e.notes,
            syllable_text: self.syllable_text,
            syllable_spans: self.syllable_spans,
            bar_spans: self.bar_spans,
            syllable_word: self.syllable_word,
            lyric_size: self.size,
            hyphen: self.hyphen,
            every_hyphen: e.style.hyphens == Hyphens::EverySyllable,
            short_last_staff: e.style.short_last_staff,
            phrase_lines: e.style.phrase_lines,
            lyric_drop: e.style.sanitized_lyric_drop(),
            word_space: self.word_space,
            ascent: self.ascent,
            descent: self.descent,
            alt_text: self.alt_text,
            pauses: e.pauses,
            pause_segments: e.pause_segments,
            custos_never: e.style.custos == CustosPolicy::Never,
            lowest,
            diagnostics: e.sink.items,
        };
        (engraving, self.marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The staff positions a bar spans, top first.
    fn span(kind: BarKind) -> (f32, f32) {
        let (pieces, _) = bar_pieces(kind, false, 0.0);
        let (top, bottom) = pieces[0].y_extent();
        (-top, -bottom)
    }

    #[test]
    fn a_note_accidental_expires_but_the_key_flat_remains() {
        let style = StyleOptions::default().with_alterations(AlterationScope::Note);
        let shifts = |src| {
            let eng = crate::parse(src).score.engrave(&crate::ApproxMeasure, &style);
            eng.notes.iter().map(|n| n.alteration).collect::<Vec<_>>()
        };
        assert_eq!(shifts("(c4) a(ixii)"), [-1, 0]);
        assert_eq!(shifts("(cb4) a(iiyii)"), [-1, 0, -1]);
        // An accidental preceding a multi-note neume applies to its target pitch once, and an
        // unused accidental does not leak across a bar or word boundary.
        assert_eq!(shifts("(c4) a(ixhi)"), [0, -1]);
        assert_eq!(shifts("(c4) a(ixhii)"), [0, -1, 0]);
        assert_eq!(shifts("(c4) a(ix) (;) b(i)"), [0]);
    }

    #[test]
    fn high_bars_rise_to_the_first_ledger() {
        for bar in [",", "`", "^"] {
            let top = |suffix: &str| ink(&format!("(c4) a(g) ({bar}{suffix})"), Ink::Bar)[0].1;
            assert!((top("0") - (top("") - 2.0)).abs() < 1e-6, "{bar}");
        }
    }

    #[test]
    fn special_ligatures_center_like_their_written_vowels() {
        let style = StyleOptions::default().with_initial(Initial::None);
        for (text, centered, vowel) in [
            ("c<sp>ae</sp>li", "c{æ}li", 'æ'),
            ("qu<sp>ae</sp>", "qu{æ}", 'æ'),
            ("c<sp>oe</sp>li", "c{œ}li", 'œ'),
            ("c<sp>'ae</sp>li", "c{ǽ}li", 'ǽ'),
            ("c<sp>'oe</sp>li", "c{œ́}li", 'œ'),
            ("c<sp>AE</sp>li", "c{Æ}li", 'Æ'),
            ("c<sp>OE</sp>li", "c{Œ}li", 'Œ'),
            ("c<sp>'AE</sp>li", "c{Ǽ}li", 'Ǽ'),
            ("c<sp>'OE</sp>li", "c{Œ́}li", 'Œ'),
        ] {
            let engrave = |s: &str| crate::parse(&format!("(c4) {s}(g)")).score.engrave(&crate::ApproxMeasure, &style);
            let eng = engrave(text);
            assert_eq!(eng.notes[0].vowel, Some(vowel), "{text}");
            assert_eq!(eng.segments[0].lyric, engrave(centered).segments[0].lyric, "{text}");
        }
    }

    fn last_glyph(notes: &str) -> G {
        let eng = crate::parse(&format!("(c4) a({notes})"))
            .score
            .engrave(&crate::ApproxMeasure, &StyleOptions::default());
        eng.segments
            .iter()
            .flat_map(|s| &s.pieces)
            .rev()
            .find_map(|p| match p.mark {
                Mark::Glyph { glyph, .. } if p.role == Ink::Note => Some(glyph),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn torculus_resupinus_takes_its_liquescence_from_the_fourth_note() {
        assert_eq!(last_glyph("ghgh>"), G::PunctumQuadratumDesLiquescent);
        assert_eq!(last_glyph("ghg>h"), G::PodatusUpper);
    }

    #[test]
    fn compounds_keep_distinct_noteheads() {
        assert_eq!(last_glyph("fgH"), G::PunctumInclinatum);
        assert_eq!(last_glyph("fgeo"), G::OriscusDes);
        for notes in ["fgr", "gfr", "fger", "fghr", "fgfgr"] {
            assert_eq!(last_glyph(notes), G::PunctumCavum, "{notes}");
        }
    }

    #[test]
    fn markings_clear_the_second_ledger_like_the_first() {
        for (mark, role) in [("'0", Ink::Ictus), ("_0", Ink::Episema)] {
            let top = |pitch: char| ink(&format!("(c4) a({pitch}{mark})"), role)[0].1;
            assert!((top('p') - (top('m') - 2.0)).abs() < 1e-6, "{mark}");
        }
    }

    #[test]
    fn a_double_bar_is_two_thin_bars() {
        let (pieces, w) = bar_pieces(BarKind::Double, false, 0.0);
        let rects: Vec<(f32, f32)> = pieces
            .iter()
            .filter_map(|p| match p.mark {
                Mark::Rect { x, w, .. } => Some((x, w)),
                _ => None,
            })
            .collect();
        assert_eq!(rects, [(0.0, STEM), (FINALIS_SEP, STEM)]);
        assert_eq!(w, FINALIS_SEP + STEM);
        for p in &pieces {
            assert_eq!(p.y_extent(), (-3.0, 3.0));
        }
    }

    #[test]
    fn next_note_looks_past_segments_without_notes() {
        let src = "(c4) A(g) b() c() (,) d(hi) e(j) (::) f() g()";
        let eng = crate::parse(src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
        for k in 0..eng.segments.len() {
            let scanned = eng.segments[k + 1..]
                .iter()
                .find_map(|s| s.heads.first().map(|h| eng.notes[s.note(h.note) as usize].position));
            assert_eq!(eng.next_note[k], scanned, "segment {k}");
        }
        assert!(eng.next_note.iter().any(Option::is_some) && eng.next_note.last() == Some(&None));
    }

    /// The pieces of `role` in the engraving of `src`: each one's note, its top, and its left
    /// and right edges, in the order drawn.
    fn ink(src: &str, role: Ink) -> Vec<(u32, f32, f32, f32)> {
        let eng = crate::parse(src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
        eng.segments
            .iter()
            .flat_map(|s| s.body.pieces.iter().map(move |p| (s, p)))
            .filter(|(_, p)| p.role == role)
            .map(|(s, p)| {
                let [l, top, r, _] = p.ink_box();
                (s.note_base + p.note.unwrap_or(0), top, l, r)
            })
            .collect()
    }

    #[test]
    fn fused_heads_meet_at_the_connector() {
        for (notes, joins) in [("g@g", 0), ("g@h", 1), ("i@f", 1), ("@[ghig]", 3), ("go@g", 0), ("f@hr", 1)] {
            let src = format!("(c4) a({notes})");
            let heads = ink(&src, Ink::Note);
            assert!(heads.len() >= 2);
            for pair in heads.windows(2) {
                assert!((pair[0].3 - pair[1].2).abs() < 0.001, "{notes}: {heads:?}");
            }
            let stems = ink(&src, Ink::Stem);
            assert_eq!(stems.len(), joins, "{notes}");
            for (id, _, l, r) in stems {
                let edge = heads[id as usize].2;
                assert!(l < edge && r > edge);
            }
        }
    }

    #[test]
    fn a_mora_separating_fused_heads_leaves_no_connector() {
        for notes in ["h.@i", "g.1@h", "h.0@g"] {
            let src = format!("(c4) a({notes})");
            let heads = ink(&src, Ink::Note);
            let dot = ink(&src, Ink::Mora)[0];
            assert!(heads[0].3 < dot.2 && dot.3 < heads[1].2, "{notes}");
            assert!(ink(&src, Ink::Stem).is_empty(), "{notes}");
        }
    }

    #[test]
    fn quadratum_uses_a_stepped_square_pes() {
        for (src, foot) in [("gqh", G::PunctumQuadratum), ("gWi", G::Quilisma)] {
            let score = crate::parse(&format!("(c4) a({src})")).score;
            let eng = score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
            let seg = &eng.segments[0];
            assert!(matches!(seg.pieces[0].mark, Mark::Glyph { glyph, .. } if glyph == foot));
            assert_eq!(last_glyph(src), G::PunctumQuadratum);
            assert!(seg.heads[1].x > seg.heads[0].x + 0.8);
            assert!(seg.pieces.iter().any(|p| p.role == Ink::Stem));
        }
        assert_eq!(last_glyph("gh"), G::PodatusUpperShort);
    }

    #[test]
    fn scapus_adds_a_stem_in_both_orientations() {
        for (notes, glyph) in [("gO0", G::OriscusDes), ("gO1", G::OriscusAsc)] {
            assert_eq!(last_glyph(notes), glyph);
            assert_eq!(ink(&format!("(c4) a({notes})"), Ink::Stem).len(), 1);
        }
        assert!(ink("(c4) a(go)", Ink::Stem).is_empty());
    }

    #[test]
    fn small_episemata_align_and_do_not_join() {
        for (digit, left) in [(3, 0.0), (4, 0.25), (5, 0.5)] {
            let src = format!("(c4) a(g_{digit})");
            let (_, _, l, r) = ink(&src, Ink::Episema)[0];
            assert_eq!((l, r), (left, left + 0.5));
            for pair in [format!("h_{digit}g_"), format!("h_g_{digit}")] {
                let bars = ink(&format!("(c4) a({pair})"), Ink::Episema);
                assert_ne!(bars[0].1, bars[1].1);
            }
        }
    }

    #[test]
    fn both_sides_retain_their_marks() {
        for src in ["(c4) a(g_0_1.0.1)", "(c4) a(g_1_0.1.0)"] {
            for role in [Ink::Episema, Ink::Mora] {
                let pair = ink(src, role);
                assert_eq!(pair.len(), 2);
                assert!(pair[0].1 * pair[1].1 < 0.0);
                assert_eq!(pair[0].2, pair[1].2);
            }
        }
    }

    #[test]
    fn cautionary_parentheses_clear_the_accidental_and_notes() {
        for sign in ["x", "y", "#"] {
            let src = format!("(c4) a(gg{sign}?g)");
            let marks = ink(&src, Ink::Accidental);
            let heads = ink(&src, Ink::Note);
            assert_eq!(marks.len(), 3);
            assert!(heads[0].3 < marks[0].2 && marks[2].3 < heads[1].2);
            assert!(marks.windows(2).all(|w| w[0].3 < w[1].2));
        }
    }

    #[test]
    fn above_lines_text_centers_on_the_ink_without_noteheads() {
        for notation in ["::", "c3"] {
            let src = format!("(c4) <alt>Verse</alt>({notation})");
            let eng = crate::parse(&src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
            let seg = &eng.segments[0];
            let (l, r) = neume::extent(&seg.pieces).unwrap();
            let left = seg.alt.as_ref().unwrap().left;
            let width = crate::ApproxMeasure.advance("Verse", TextStyle::REGULAR) * eng.lyric_size * ANNOTATION_RATIO;
            assert!((left + width / 2.0 - (l + r) / 2.0).abs() < 1e-5, "{notation}");
        }
    }

    #[test]
    fn initial_header_is_a_default() {
        let lines = |value, style| {
            let src = format!("initial-style: {value};\n%%\n(c4) A(g) (z) B(h)");
            crate::parse(&src)
                .score
                .engrave(&crate::ApproxMeasure, &style)
                .initial
                .as_ref()
                .map(|i| i.lines)
        };
        let mut score = crate::parse("(c4) A(g) (z) B(h)").score;
        score.header.push("initial-style", " 2 ");
        assert_eq!(
            score
                .engrave(&crate::ApproxMeasure, &StyleOptions::default())
                .initial
                .as_ref()
                .unwrap()
                .lines,
            2
        );
        assert_eq!(lines(0, StyleOptions::default()), None);
        assert_eq!(lines(1, StyleOptions::default()), Some(1));
        assert_eq!(lines(2, StyleOptions::default()), Some(2));
        assert_eq!(lines(0, StyleOptions::default().with_initial(Initial::Lines(1))), Some(1));
        assert_eq!(lines(2, StyleOptions::default().with_initial(Initial::None)), None);
    }

    #[test]
    fn double_episemata_bridge_each_side_independently() {
        for (notes, above, below) in [("h_0_1g_0_1", 2, 2), ("h_0_1g_0", 1, 2), ("h_0_1g_1", 2, 1)] {
            let bars = ink(&format!("(c4) a({notes})"), Ink::Episema);
            for (under, count) in [(false, above), (true, below)] {
                let side: Vec<_> = bars.iter().filter(|b| (b.1 > 0.0) == under).collect();
                assert_eq!(side.len(), count, "{notes}: {bars:?}");
                if count == 2 {
                    assert_eq!(side[0].1, side[1].1, "{notes}");
                    assert!(side[0].3 >= side[1].2, "{notes}");
                }
            }
        }
    }

    #[test]
    fn episemata_on_neighbouring_notes_join() {
        // As GregorioTeX draws them: one line over the clivis and the torculus, at the height
        // of their top note, with no gap between the notes' pieces.
        for src in ["(c4) a(h_g_)", "(c4) a(hg__)", "(c4) a(f_g_f_)"] {
            let bars = ink(src, Ink::Episema);
            assert!(bars.len() >= 2, "{src}: {bars:?}");
            assert!(bars.iter().all(|b| b.1 == bars[0].1), "{src}: one height, {bars:?}");
            for w in bars.windows(2) {
                assert!(w[0].3 >= w[1].2, "{src}: no gap, {bars:?}");
            }
        }
        // A pes keeps one below and one above, and separate neumes keep their own.
        let pes = ink("(c4) a(f_g_)", Ink::Episema);
        assert_ne!(pes[0].1, pes[1].1);
        let apart = ink("(c4) a(g_ h_)", Ink::Episema);
        assert_ne!(apart[0].1, apart[1].1);
        // `_2` keeps a note's episema from joining the next.
        let unbridged = ink("(c4) a(h_2g_)", Ink::Episema);
        assert_ne!(unbridged[0].1, unbridged[1].1);
        // An ictus beside a joined line moves out with it, keeping the clearance it has from
        // a lone note's episema rather than sitting in the line.
        let clearance = |src: &str| {
            let bar = ink(src, Ink::Episema).last().unwrap().1;
            let ictus = ink(src, Ink::Ictus)[0].1;
            bar - ictus
        };
        let lone = clearance("(c4) a(g'1_)");
        for src in ["(c4) a(h_g'1_)", "(c4) a(f_h_g'1_)"] {
            assert!((clearance(src) - lone).abs() < 1e-4, "{src}: {} vs {lone}", clearance(src));
        }
    }

    #[test]
    fn signs_above_the_staff_sit_over_it_or_clear_of_a_high_note() {
        // GregorioTeX sets `r1`–`r8` in the space above the staff (k in c4), whatever the
        // note's pitch below it; a note that high pushes its sign up clear of it.
        let low: Vec<_> = ["(c4) a(dr1)", "(c4) a(gr2)", "(c4) a(jr3)"]
            .iter()
            .map(|src| {
                let t = ink(src, Ink::Accent);
                assert_eq!(t.len(), 1, "{src}");
                t[0].1
            })
            .collect();
        assert!(low.windows(2).all(|w| (w[0] - w[1]).abs() < 0.3), "{low:?}");
        assert!(low[0] < -3.0, "above the top line: {low:?}");
        for src in ["(c4) a(kr1)", "(c4) a(lr4)", "(c4) a(gkr1)"] {
            let sign = ink(src, Ink::Accent);
            let note = ink(src, Ink::Note);
            let top = note.iter().map(|n| n.1).fold(f32::INFINITY, f32::min);
            assert_eq!(sign.len(), 1, "{src}");
            let eng = crate::parse(src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
            let bottom = eng.segments[0]
                .body
                .pieces
                .iter()
                .find(|p| p.role == Ink::Accent)
                .map(|p| p.ink_box()[3])
                .unwrap();
            assert!(bottom < top, "{src}: sign {bottom} into the note at {top}");
        }
        // Musica ficta draws its accidental above the note as a sign, not as an alteration.
        for src in ["(c4) a(gr6)", "(c4) a(gr7)", "(c4) a(gr8)"] {
            assert_eq!(ink(src, Ink::Accent).len(), 1, "{src}");
            assert!(ink(src, Ink::Accidental).is_empty(), "{src}");
        }
    }

    #[test]
    fn a_sign_clears_the_episema_and_the_notes_beside_it() {
        let bottom_of = |src: &str, role: Ink| -> Vec<(f32, f32, f32, f32)> {
            let eng = crate::parse(src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
            eng.segments
                .iter()
                .flat_map(|s| s.body.pieces.iter())
                .filter(|p| p.role == role)
                .map(|p| {
                    let [l, t, r, b] = p.ink_box();
                    (l, t, r, b)
                })
                .collect()
        };
        // Its own note's episema, and a high note of the next neume in the syllable.
        for src in ["(c4) a(j_r1)", "(c4) a(k_r1)", "(c4) a(gr1!l)", "(c4) a(gr1/l)", "(c4) a(hr1!kr1)"] {
            let signs = bottom_of(src, Ink::Accent);
            let others: Vec<_> = [Ink::Note, Ink::Episema, Ink::Ledger, Ink::Stem]
                .into_iter()
                .flat_map(|r| bottom_of(src, r))
                .collect();
            for s in &signs {
                for o in &others {
                    let overlaps = s.0 < o.2 && s.2 > o.0 && s.1 < o.3 && s.3 > o.1;
                    assert!(!overlaps, "{src}: sign {s:?} runs into {o:?}");
                }
            }
        }
        // Signs on the notes of one neume don't push each other up: below k they stay level.
        for src in ["(c4) a(fr1gr1hr1ir1)", "(c4) a(gr1hr1)", "(c4) a(hr1gr1)"] {
            let signs = bottom_of(src, Ink::Accent);
            assert!(signs.len() >= 2, "{src}");
            assert!(signs.iter().all(|s| (s.3 - signs[0].3).abs() < 1e-4), "{src}: {signs:?}");
        }
    }

    #[test]
    fn a_sign_takes_no_part_in_spacing() {
        // GregorioTeX's rare signs take no width: the notes stand where they would without.
        let xs = |src: &str| -> Vec<f32> { crate::Chant::new(src).layout(700.0).timeline().notes.iter().map(|n| n.cx).collect() };
        let plain = xs("(c4) (g) (h) (j) (k) (j) (j) *(:) (j) (i) (j) (h) (g) (g) (::)");
        let signed = xs("(c4) (g) (h) (j) (kr1) (j) (j) *(:) (j) (i) (j) (hr1) (g) (g) (::)");
        assert_eq!(plain, signed);
        assert_eq!(xs("(c4) a(gh) b(g)"), xs("(c4) a(gr1hr3) b(gr6)"));
    }

    #[test]
    fn an_ictus_goes_below_unless_a_note_is_under_it() {
        // GregorioTeX's defaults: the upper note of a pes, and of the pes ending a porrectus or
        // a scandicus, takes its ictus above; every other note below, the first of a clivis
        // and the middle of a torculus and a scandicus included.
        let above = |src: &str| {
            let t = ink(src, Ink::Ictus);
            assert_eq!(t.len(), 1, "{src}");
            let heads = crate::parse(src).score.engrave(&crate::ApproxMeasure, &StyleOptions::default());
            let head = heads
                .segments
                .iter()
                .flat_map(|s| s.body.heads.iter().map(move |h| (s.note_base + h.note, h)))
                .find(|(n, _)| *n == t[0].0)
                .map(|(_, h)| h.y)
                .unwrap();
            t[0].1 < head
        };
        for src in ["(c4) a(gh')", "(c4) a(hgh')", "(c4) a(fgh')", "(c4) a(ghgh')", "(c4) a(f!gh')"] {
            assert!(above(src), "{src} above");
        }
        for src in [
            "(c4) a(h'g)",
            "(c4) a(gh'g)",
            "(c4) a(h'gh)",
            "(c4) a(fg'h)",
            "(c4) a(g'h)",
            "(c4) a(g')",
        ] {
            assert!(!above(src), "{src} below");
        }
        // A placement written in the source stands.
        assert!(above("(c4) a(h'1g)"));
    }

    #[test]
    fn dominican_bars_match_gregoriotex() {
        // Measured from GregorioTeX's output on a four-line staff (lines at -3, -1, 1, 3).
        assert_eq!(span(BarKind::Dominican(1)), (0.0, -3.0));
        assert_eq!(span(BarKind::Dominican(2)), (-1.0, -4.0));
        assert_eq!(span(BarKind::Dominican(3)), (2.0, -1.0));
        assert_eq!(span(BarKind::Dominican(4)), (1.0, -2.0));
        assert_eq!(span(BarKind::Dominican(5)), (4.0, 1.0));
        assert_eq!(span(BarKind::Dominican(6)), (3.0, 0.0));
    }
}
