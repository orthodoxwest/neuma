//! Line breaking and justification: the only width-dependent stage.
//!
//! Segments are packed left to right with minimum gaps (notation to notation, lyric to lyric),
//! and an optimal-fit breaker picks the breaks with the least total demerits. It breaks before
//! a bar only to save a line from extreme looseness (docs/DESIGN.md, "Line breaking").
//! Arithmetic is limited to add, subtract, multiply, divide and comparison (docs/DESIGN.md,
//! "Determinism").

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::engrave::neume::STAFF_LINE;
use crate::engrave::{
    Break, CAP_HEIGHT, Engraving, HYPHEN_TOP, InitialBox, Ink, LEDGER_GAP, Mark, Piece, STEM, Segment, SegmentInk, clef_pieces, clef_width,
    custos_piece, line_segments,
};
use crate::score::{Clef, CustosRule};
use crate::source::{SourceMap, Utf16Index};

/// How the last line of a layout is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LastLine {
    /// At its natural width, as GregorioTeX sets it.
    #[default]
    Ragged,
    /// Stretched to the full width, as the other lines are.
    Justified,
}

/// How to lay an engraving out at a width. Build it with the `with_*` setters:
/// `LayoutOptions::default().with_scale(8.0).with_max_lines(1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LayoutOptions {
    /// Output units (px or pt) per staff space; default 6. A value that isn't positive and
    /// finite falls back to the default.
    pub scale: f32,
    /// How the last line is set; default ragged.
    pub last_line: LastLine,
    /// Keep only the first this many lines, as broken for the whole score (for previews such
    /// as an incipit); 0 keeps them all. An initial spanning more lines keeps its full size,
    /// and the height includes it. The timeline ends with the kept lines.
    pub max_lines: usize,
}

impl Default for LayoutOptions {
    fn default() -> LayoutOptions {
        LayoutOptions {
            scale: 6.0,
            last_line: LastLine::Ragged,
            max_lines: 0,
        }
    }
}

crate::setters!(LayoutOptions {
    scale: f32 => with_scale,
    last_line: LastLine => with_last_line,
    max_lines: usize => with_max_lines,
});

impl LayoutOptions {
    /// These options as a layout uses them: a scale that isn't positive and finite replaced
    /// by the default.
    pub(crate) fn sanitized(self) -> LayoutOptions {
        LayoutOptions {
            scale: if self.scale > 0.0 && self.scale.is_finite() {
                self.scale
            } else {
                LayoutOptions::default().scale
            },
            ..self
        }
    }
}

/// A width as a layout uses it: a non-finite or negative width can't be laid out, so it is
/// treated as the narrowest or the widest column, and the output stays finite.
pub(crate) fn usable_width(width: f32) -> f32 {
    if width.is_nan() { 0.0 } else { width.clamp(0.0, MAX_WIDTH) }
}

/// From the staff's middle to its top or bottom line: the lines are at −3, −1, 1 and 3.
const HALF_STAFF: f32 = crate::engrave::STAFF_HEIGHT / 2.0;

/// The least space between the notes of two syllables, and of two words: GregorioTeX's
/// `intersyllablespacenotes` (0.24 cm) and `interwordspacenotes` (0.29 cm) on its default
/// staff, whose interline is 0.288 cm.
const NOTES_SYLLABLE_GAP: f32 = 1.67;
const NOTES_WORD_GAP: f32 = 2.0;
/// The space either side of a bar standing in a syllable of its own: GregorioTeX's
/// `bar@minor@standalone@notext` and the like (0.2323 cm), for a half, full or double bar, or
/// any bar with text under it.
const BAR_GAP: f32 = 1.61;
/// The same for a virgula, a minimis bar or a quarter bar with no text:
/// `bar@minima@standalone@notext` and the like (0.2 cm).
const LIGHT_BAR_GAP: f32 = 1.39;
/// How far the gap either side of a bar may shrink: GregorioTeX's `bar@rubber` (0.025 cm).
/// Only the notes come nearer: the texts either side of a bar keep their word space, as
/// GregorioTeX's `interwordspacetext@bars` has no shrink.
const BAR_SHRINK: f32 = 0.17;
/// Gap after the line-start clef: GregorioTeX's `spaceafterlineclef` is 0.23 cm, and its
/// output shows 1.5 staff spaces from the clef's ink to the first note.
const CLEF_GAP: f32 = 1.5;
/// Gap between the first staff line and the lowest annotation's baseline.
const ANNOTATION_GAP: f32 = 1.0;
/// Space before the initial's column: GregorioTeX's `beforeinitialshift` (0.2 cm).
pub(crate) const INITIAL_BEFORE: f32 = 1.39;
/// Gap between the initial's column and the staff: GregorioTeX's `afterinitialshift` (0.2 cm).
const INITIAL_GAP: f32 = 1.39;
/// How much wider than its column a one-staff initial may grow, half into the space before
/// it and half into the gap after: the column is sized for the lyrics' usual drop, and ink
/// hanging low over the first line's text lowers them a little in about a quarter of
/// scores. Only a capital wider still breaks the lines again with a wider column.
const INITIAL_SLACK: f32 = 0.8;
/// Gap between the tail of an initial and the ink of the line under it.
const INITIAL_TAIL_GAP: f32 = 0.5;
/// Gap before an end-of-line custos: GregorioTeX's `spacebeforeeolcustos` (0.23 cm).
const CUSTOS_GAP: f32 = 1.6;
/// Two syllables of a word whose texts are closer than this touch, and no hyphen goes between
/// them; any wider gap gets one, set right after the first syllable's text (GregorioTeX's
/// `maximumspacewithoutdash` is zero).
const HYPHEN_MIN_GAP: f32 = 0.01;
/// With a hyphen between every two syllables, the least space either side of it, as a share
/// of its advance: centred between texts that would otherwise touch it, it reads as a mark
/// between syllables rather than a join, and every hyphen of a line looks alike.
const HYPHEN_CLEAR: f32 = 0.4;
/// How much a gap stretches when a line is justified, relative to a gap between words: a gap
/// inside a syllable (between note groups of a melisma) barely stretches, and syllables whose
/// texts touch stay together, as in GregorioTeX, where only those gaps lack stretchable glue.
const STRETCH_IN_SYLLABLE: f32 = 0.25;
/// How far the space between two words may shrink to fit a line: GregorioTeX's
/// interwordspacetext and interwordspacenotes give 0.05 cm.
const SHRINK: f32 = 0.35;
/// The most of the space between two words' texts that shrinking may take, so that small
/// lyrics, whose word space is narrower than [`SHRINK`] allows for, never meet.
const SHRINK_OF_WORD_SPACE: f32 = 0.3;
/// How far each gap may stretch before a line counts as loose, in staff spaces.
const STRETCH: f32 = 1.5;
/// How far past its notes a ledger line counts when a bar, a clef or a custos is spaced from
/// them: GregorioTeX spaces these from the notes alone, and its gaps beside them are wider
/// than its ledger lines' overhang, so a ledger line may reach nearer it than the gap, though
/// never to it.
const LEDGER_NEAR: f32 = 0.25;
/// The lyric baseline's drop below the staff's bottom line, for a score whose lowest note is
/// at `lowest`.
pub(crate) fn text_drop(drop: f32, lowest: crate::score::StaffPosition) -> f32 {
    drop + LOW_NOTE_DROP * (BELOW_STAFF - lowest).max(0) as f32
}

/// The widest column laid out, in output units and in staff spaces; wider requests are
/// clamped to it.
const MAX_WIDTH: f32 = 1.0e6;
/// The lyric baseline's drop below the staff's bottom line: GregorioTeX's `spacelinestext`
/// (3.48 ex of its lyrics), as measured from its output.
pub(crate) const TEXT_DROP: f32 = 3.3;
/// GregorioTeX lowers the lyrics by `noteadditionalspacelinestext` (0.144 cm, about a staff
/// space) for each step the score's lowest note lies below this position (`c` on a four-line
/// staff).
const BELOW_STAFF: i8 = -4;
const LOW_NOTE_DROP: f32 = 1.0;
/// The least gap between ink hanging below the staff and the tops of the letters under it
/// (an accent, a capital, an ascender), in staff spaces.
const LYRIC_CLEARANCE: f32 = 0.25;
/// The same gap where the lyrics are set nearer the staff than GregorioTeX sets them
/// ([`StyleOptions::lyric_drop`](crate::StyleOptions::lyric_drop)): a note hanging below the
/// staff then stands close over its letters, and a little more air keeps the two apart.
const RAISED_LYRIC_CLEARANCE: f32 = 0.6;
/// How far to either side of ink a letter still counts as under it.
const LYRIC_SIDE: f32 = 0.2;
/// Distance between the lyric baselines of consecutive lines: GregorioTeX's `baselineskip`
/// (55 pt on its default staff).
pub(crate) const BASELINE_PITCH: f32 = 13.43;
/// The extra space above a line of text with no staff.
const TEXT_LINE_GAP: f32 = 1.5;
/// Space between stacked lines, in staff spaces.
const LINE_GAP: f32 = 1.0;
/// Demerits for each line, which outweigh any line's own within the tolerance, so a score
/// takes as few lines as it can, as GregorioTeX's `\looseness=-1` asks.
const LINE_PENALTY: f64 = 1.0e6;
/// Demerits for a break on the wrong side of a bar: ten lines' worth. That is before a bar, so
/// that the next line starts with it, which GregorioTeX never does; or after a bar whose text
/// leads into what follows (see [`text_leads`]), which would leave the text behind, so a line
/// may start with that bar instead. The breaker takes such a break only when every other way
/// sets a line looser than about three staff spaces a gap, as a line of one syllable too
/// narrow to hold its bar may be.
const BAR_SIDE_DEMERITS: f64 = 10.0 * LINE_PENALTY;
/// The loosest line taken to save a line: GregorioTeX's tolerance of 9000 lets its word
/// gaps stretch about 4.5 times their 0.05 cm glue, 1.6 staff spaces, which is badness 115
/// here.
const TOLERANCE: f32 = 115.0;
/// Demerits for each point of badness past the tolerance: a line that loose is taken only
/// to avoid one looser still, so lines before a written break share the slack.
const TOO_LOOSE: f64 = 1.0e4;
/// Extra demerits for a break inside a melisma: about a moderately loose line's worth.
const MELISMA_DEMERITS: f64 = 2500.0;
/// Demerits for a break at a word's end and after a bar, against one between syllables of a
/// word: GregorioTeX's break penalties (`endofwordpenalty` -100, `endafterbarpenalty` -200),
/// at [`BREAK_WEIGHT`] a point.
const WORD_END_DEMERITS: f64 = -BREAK_WEIGHT * 100.0;
const AFTER_BAR_DEMERITS: f64 = -BREAK_WEIGHT * 200.0;
/// With [`StyleOptions::phrase_lines`](crate::StyleOptions::phrase_lines), a break at a
/// phrase's end (after a half, full or double bar) earns a little more than a line costs, so a
/// line ends at every one where the lines either side of it can be set.
const PHRASE_END_DEMERITS: f64 = -1.05 * LINE_PENALTY;
/// Two ragged lines cost at most 2 × (10 + 100)² in unevenness. Prefer a light
/// bar to balancing them across a verse, but never buy another line for one.
const LIGHT_PHRASE_DEMERITS: f64 = -25000.0;
/// A last line with only one or two syllables and less than a quarter
/// column of chant (excluding the clef) looks stranded. Charge about the
/// cost of stretching the preceding line by 1–1.25 staff spaces per gap.
const ORPHAN_FILL: f32 = 0.25;
const ORPHAN_BADNESS: f32 = 30.0;
/// With phrase lines, the extra demerits for a break inside a word: more than an uneven
/// parting of a phrase costs, so a phrase too long for the column runs on at a word's end
/// where it can.
const IN_WORD_DEMERITS: f64 = 20000.0;
/// With phrase lines, how far a line is stretched toward the column's edge, as a share of
/// its natural width: enough to bring most of a hymn's lines to the edge, never so far that a
/// short one ("of us all,") falls apart.
const PHRASE_STRETCH: f32 = 0.25;
/// With phrase lines, the narrowest a one-staff initial's column may be made, as a share of
/// its own, to keep the first phrase on the first line.
const MIN_FIT_COLUMN: f32 = 0.6;
/// TeX weighs those penalties against badness in the thousands; badness here is about a
/// 79th of TeX's for the same line (see [`TOLERANCE`]). Against GregorioTeX 6.0's own breaks
/// on 240 GregoBase scores at two widths, half a demerit a point matches best: more often a
/// word's end than a cut inside one, but never at the price of a loose line. TeX squares a
/// negative penalty; squared, a bar outweighed a word's end five to one, and lines ended at a
/// bar by splitting a two-syllable word ("pa- / cem") where GregorioTeX keeps it whole.
const BREAK_WEIGHT: f64 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlacedLine {
    pub first: usize,
    pub last: usize,
    pub clef: Option<Clef>,
    /// Top of the line box and the staff's center, in staff spaces from the layout's top.
    pub top: f32,
    pub staff: f32,
    pub baseline: f32,
    pub bottom: f32,
    /// How the line is set across, shared with the lines of other layouts set the same.
    pub shape: Arc<LineShape>,
}

impl PlacedLine {
    pub(crate) fn staff_top(&self, scale: f32) -> Option<f32> {
        (!self.staffless).then_some((self.staff - HALF_STAFF) * scale)
    }
}

impl std::ops::Deref for PlacedLine {
    type Target = LineShape;

    fn deref(&self) -> &LineShape {
        &self.shape
    }
}

/// How a line is set across the page, and what its height on the page is worked out from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LineShape {
    /// x of each segment origin, in staff spaces from the line's left edge.
    pub xs: Vec<f32>,
    /// Where the staff starts: past the initial's column on the first lines, else 0.
    pub indent: f32,
    pub custos: Option<(i8, f32)>,
    /// x of a hyphen after the last syllable, when its word continues on the next line.
    pub hyphen: Option<f32>,
    /// Hyphens between syllables of a word on this line: (x of the hyphen's center).
    pub hyphens: Vec<f32>,
    /// The line has text and no ink, so it draws no staff (and `staff` is its top).
    pub staffless: bool,
    /// Where the staff ends, when not at the column's edge: the score's last, ragged line
    /// with [`StyleOptions::short_last_staff`](crate::StyleOptions::short_last_staff).
    pub staff_end: Option<f32>,
    /// How far a gap between words stretched to fill the column, in staff spaces.
    pub stretch: f32,
    /// Ledger lines drawn across the gap between neighbouring notes' own, as `(y, left,
    /// right)` from the staff's center and the line's left edge.
    pub bridges: Vec<(f32, f32, f32)>,
    /// The ink's top and bottom from the staff's center, the clef's and custos's counted.
    ink_top: f32,
    /// Baseline of above-lines text relative to the staff center.
    pub alt_baseline: f32,
    ink_bottom: f32,
    has_lyrics: bool,
    /// On a staffless line, the tallest letter's top above the baseline.
    tops: f32,
    /// How far below the staff's center the baseline must be to clear the ink.
    clear: f32,
    /// The line's right end, as set.
    right: f32,
}

/// What setting a line across hangs on beyond its segments' ink.
struct LineSet<'a> {
    first: usize,
    last: usize,
    indent: f32,
    /// The column's width less the indent.
    target: f32,
    ragged: bool,
    clef: Option<&'a Clef>,
    /// Where the notes start, after the clef.
    start: f32,
    /// The custos's pitch, if the line ends with one.
    custos: Option<i8>,
}

/// Which line a [`LineShape`] is of: its segments' ink, and the numbers it was set with.
/// The ink is held, so none of it is freed and its address taken by other ink while the key
/// is kept.
#[derive(Clone, Debug)]
struct ShapeKey {
    hash: u64,
    words: Vec<u32>,
    ink: Vec<Arc<SegmentInk>>,
}

impl PartialEq for ShapeKey {
    fn eq(&self, other: &ShapeKey) -> bool {
        self.hash == other.hash
            && self.words == other.words
            && self.ink.len() == other.ink.len()
            && self.ink.iter().zip(&other.ink).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// The shapes of a layout's lines, by key.
#[derive(Clone, Debug, Default)]
struct Shapes {
    by_hash: HashMap<u64, Vec<(ShapeKey, Arc<LineShape>)>>,
}

impl Shapes {
    fn get(&self, key: &ShapeKey) -> Option<&Arc<LineShape>> {
        self.by_hash.get(&key.hash)?.iter().find(|(k, _)| k == key).map(|(_, s)| s)
    }

    fn insert(&mut self, key: ShapeKey, shape: Arc<LineShape>) {
        self.by_hash.entry(key.hash).or_default().push((key, shape));
    }
}

/// Dimensions of a one-staff initial once the first line is known.
#[derive(Clone, Copy)]
struct InitialSize {
    size: f32,
    natural: f32,
    above: f32,
}

/// Where the initial's capital goes, in staff spaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedInitial {
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    /// Width of the column the initial and annotations share.
    pub column: f32,
    /// Width the capital would take to span its staves, before narrowing to the column.
    pub natural_width: f32,
    /// Baseline of the lowest annotation line.
    pub annotation_baseline: f32,
}

/// A layout's lines, shared by its clones.
#[derive(Clone, Debug)]
pub(crate) struct Lines(Arc<[PlacedLine]>);

impl Lines {
    pub(crate) fn new(lines: Vec<PlacedLine>) -> Lines {
        Lines(lines.into())
    }
}

impl std::ops::Deref for Lines {
    type Target = [PlacedLine];
    fn deref(&self) -> &[PlacedLine] {
        &self.0
    }
}

impl<'a> IntoIterator for &'a Lines {
    type Item = &'a PlacedLine;
    type IntoIter = std::slice::Iter<'a, PlacedLine>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A layout at one width: the input to every output (SVG, display list, timeline), and the
/// answer to hit tests. Coordinates in all of them have their origin at the layout's top
/// left, with y growing downward, in output units: staff spaces times
/// [`LayoutOptions::scale`].
///
/// A layout owns what it needs (it shares its engraving), so it can be kept, sent to another
/// thread and cloned cheaply, and it keeps answering for the score it was laid out from
/// after its [`Chant`](crate::Chant) is edited. While any layout is held, the chant's next
/// edit copies the engraving instead of changing it in place (see
/// [`Chant::update`](crate::Chant::update)), and each layout kept past an edit keeps a whole
/// engraving alive. Drop a layout once nothing shows it, to bound memory.
#[derive(Clone)]
pub struct Layout {
    pub(crate) eng: Arc<Engraving>,
    pub(crate) lines: Lines,
    pub(crate) initial: Option<PlacedInitial>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) scale: f32,
    /// The UTF-16 index of the source the spans count, for a layout a `Chant` made.
    pub(crate) utf16: Option<Arc<Utf16Index>>,
    /// The source map, made when first asked for and shared by clones.
    pub(crate) sources: Arc<OnceLock<SourceMap>>,
}

impl fmt::Debug for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Layout")
            .field("width", &(self.width * self.scale))
            .field("height", &(self.height * self.scale))
            .field("scale", &self.scale)
            .field("lines", &self.lines.len())
            .finish_non_exhaustive()
    }
}

impl Layout {
    pub(crate) fn new(
        eng: Arc<Engraving>,
        lines: Vec<PlacedLine>,
        initial: Option<PlacedInitial>,
        width: f32,
        height: f32,
        scale: f32,
    ) -> Layout {
        Layout {
            eng,
            lines: Lines::new(lines),
            initial,
            width,
            height,
            scale,
            utf16: None,
            sources: Arc::default(),
        }
    }

    /// Width and height in output units. The width is the one asked for, unless a line
    /// couldn't fit it (see [`Engraving::layout_with`]).
    #[must_use]
    pub fn size(&self) -> (f32, f32) {
        (self.width * self.scale, self.height * self.scale)
    }

    /// Y of the center of the top staff line, in output units from the layout's top.
    /// Returns `None` for an empty layout or a first line of text without a staff.
    #[must_use]
    pub fn first_staff_top(&self) -> Option<f32> {
        self.lines.first()?.staff_top(self.scale)
    }

    /// How many lines (staves) the layout has.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// For a layout a [`Chant`](crate::Chant) made, the UTF-16 index of the source its spans
    /// count, to convert offsets for editors that count UTF-16 units.
    #[must_use]
    pub fn utf16(&self) -> Option<&Utf16Index> {
        self.utf16.as_deref()
    }
}

/// Packing state after placing a segment.
#[derive(Clone, Copy)]
struct Cursor {
    ink_right: Option<f32>,
    /// The right end of the last ink's [`Segment::spacing`], if it has one.
    spacing_right: Option<f32>,
    lyric_right: Option<f32>,
    /// How far the last text's ink runs past `lyric_right`.
    lyric_tail: f32,
    word_continues: bool,
    /// The last text ends with a hyphen of its own.
    own_hyphen: bool,
    /// The last segment is a bar standing alone.
    after_bar: bool,
    /// The gap after that bar.
    bar_gap: f32,
    /// How far the gaps at bars since the last text may shrink together: the next text may
    /// take it back (see [`BAR_SHRINK`]).
    bar_shrink: f32,
    x: f32,
}

impl Cursor {
    /// Before a line's first segment, which starts at `x`.
    fn at(x: f32) -> Cursor {
        Cursor {
            ink_right: None,
            spacing_right: None,
            lyric_right: None,
            lyric_tail: 0.0,
            word_continues: false,
            own_hyphen: false,
            after_bar: false,
            bar_gap: 0.0,
            bar_shrink: 0.0,
            x,
        }
    }
}

/// Where a segment goes after the cursor.
#[derive(Clone, Copy)]
struct Spot {
    x: f32,
    /// How much the gap before this segment stretches (see [`STRETCH_IN_SYLLABLE`]).
    weight: f32,
    /// How far the gap before this segment may shrink, in staff spaces.
    shrink: f32,
    /// This text stays with the previous syllable, either touching it or just
    /// clear of its written hyphen. No gap since that syllable may stretch.
    touching: bool,
}

#[inline(always)]
fn place(cur: &Cursor, seg: &Space, hyphen: f32, every_hyphen: bool, word_space: f32, line_start: f32) -> Spot {
    let mut x = cur.x;
    match (cur.ink_right, seg.ink()) {
        (Some(r), Some((l, _))) => {
            // Notes are spaced by their heads, their ledger lines left to reach toward each
            // other. A bar, a clef or a custos is spaced from the notes beside it as from
            // ledger lines that reach [`LEDGER_NEAR`] past them, so a longer one may come nearer
            // it than the gap, but stay clear of it.
            let (r, l) = match (cur.spacing_right, seg.spacing()) {
                (Some(r), Some((l, _))) => (r, l),
                (Some(sr), None) => (r.min(sr + LEDGER_NEAR), l),
                (None, Some((sl, _))) => (r, l.max(sl - LEDGER_NEAR)),
                (None, None) => (r, l),
            };
            let gap = if seg.first() {
                if seg.is_bar() || cur.after_bar {
                    seg.bar_gap.max(if cur.after_bar { cur.bar_gap } else { 0.0 })
                } else if seg.word_start() {
                    NOTES_WORD_GAP
                } else {
                    NOTES_SYLLABLE_GAP
                }
            } else {
                seg.space_before
            };
            x = x.max(r + gap - l.min(seg.clef_left));
        }
        // The notes that start a line after a clef keep the same distance from it, whether
        // they have ledger lines or not; with no clef, their ledger lines start the line.
        (None, Some((l, _))) => {
            let l = match seg.spacing() {
                Some((sl, _)) if line_start > 0.0 => l.max(sl - LEDGER_NEAR),
                _ => l,
            };
            x = x.max(line_start - l);
        }
        _ => {}
    }
    let mut touching = false;
    // Where the text alone would put the segment.
    let mut text_need = None;
    if let Some(t) = &seg.lyric() {
        // A word ending in a syllable with no text (`quam(e)(/) *()`) leaves the text before
        // it unended; the next word's text still keeps a word space from it.
        let word_continues = cur.word_continues && !seg.word_start();
        match cur.lyric_right {
            // A written hyphen already belongs to the first text. Give it the same
            // clearance on the right as a centred one, without stretching that
            // side alone when the line is justified.
            Some(r) if word_continues && cur.own_hyphen => {
                let need = if every_hyphen {
                    r + cur.lyric_tail + hyphen * HYPHEN_CLEAR - t.ink_left()
                } else {
                    r - t.left
                };
                text_need = Some(need);
                x = x.max(need);
                touching = every_hyphen || x + t.left - r <= HYPHEN_MIN_GAP;
            }
            Some(r) if word_continues => {
                // Within a word the texts may touch. If the notes hold them apart, or every
                // syllable is marked, a hyphen follows the first text's ink, and the second's
                // ink must clear it.
                text_need = Some(r - t.left);
                x = x.max(r - t.left);
                if every_hyphen || x + t.left - r > HYPHEN_MIN_GAP {
                    let gap = if every_hyphen {
                        hyphen * (1.0 + 2.0 * HYPHEN_CLEAR)
                    } else {
                        hyphen
                    };
                    let need = r + cur.lyric_tail + gap - t.ink_left();
                    text_need = Some((r - t.left).max(need));
                    x = x.max(need);
                } else {
                    touching = true;
                }
            }
            // A word space, and the two words' inks apart.
            Some(r) => {
                let need = (r + word_space - t.left).max(r + cur.lyric_tail - t.ink_left());
                text_need = Some(need);
                x = x.max(need);
            }
            None => {
                text_need = Some(-t.ink_left());
                x = x.max(-t.ink_left());
            }
        }
    }
    let weight = if seg.fixed {
        0.0
    } else if !seg.first() {
        STRETCH_IN_SYLLABLE
    } else if touching {
        0.0
    } else {
        1.0
    };
    // Nothing shrinks before a line's first text, which may sit right at the line's start.
    let at_bar = seg.first() && (seg.is_bar() || cur.after_bar) && cur.ink_right.is_some() && seg.ink().is_some();
    let mut shrink = if seg.fixed {
        0.0
    } else if seg.first() && seg.word_start() && !seg.is_bar() && !cur.after_bar && cur.lyric_right.is_some() {
        SHRINK.min(word_space * SHRINK_OF_WORD_SPACE)
    } else if at_bar {
        BAR_SHRINK
    } else {
        0.0
    };
    // Shrinking at bars takes only the room the notes leave the text: past the bars since the
    // last text, a text takes back what they would take from it.
    if let Some(need) = text_need
        && (at_bar || cur.bar_shrink > 0.0)
    {
        shrink = shrink.min((x - need).max(0.0) - cur.bar_shrink);
    }
    Spot {
        x,
        touching,
        weight,
        shrink,
    }
}

/// The cursor after placing `seg` at `x`, the gap before it shrinking up to `shrink`.
fn advance(cur: &Cursor, seg: &Space, x: f32, shrink: f32) -> Cursor {
    let mut next = *cur;
    next.x = x;
    if seg.ink().is_some() {
        next.after_bar = seg.is_bar();
        next.bar_gap = seg.bar_gap;
    }
    next.bar_shrink = if seg.lyric().is_some() { 0.0 } else { cur.bar_shrink + shrink };
    if let Some((_, r)) = seg.ink() {
        next.ink_right = Some(x + r);
        next.spacing_right = seg.spacing().map(|(_, r)| x + r);
    }
    if let Some(t) = &seg.lyric() {
        next.lyric_right = Some(x + t.left + t.width);
        next.lyric_tail = t.tail;
        next.word_continues = !t.word_end;
        next.own_hyphen = t.hyphenated;
    }
    next
}

/// Whether the text under a bar leads into what follows it rather than closing what came
/// before: a ℣, ℟ or A̸ before its verse, response or antiphon, a verse number (`2.`), or a rubric before
/// a chant (`Ps.`, `Ant.`, `T. P.`). A line may start with such a bar, as in the chant
/// books, and one ending after it would leave the text behind. A `*` doesn't lead: it marks
/// the end of an intonation or a psalm verse's mediant, and stays with what it ends, as
/// GregorioTeX and the pointed psalters keep it.
fn text_leads(seg: &Segment) -> bool {
    let Some(t) = &seg.lyric else { return false };
    let mut text = t.runs.iter().flat_map(|r| r.text.chars()).skip_while(|c| c.is_whitespace());
    if text.clone().next().is_some_and(|c| c.is_ascii_digit()) {
        return text.find(|c| !c.is_ascii_digit()) == Some('.');
    }
    ["℣", "℟", "A\u{0338}", "Ps.", "Ant.", "T. P.", "T.P."]
        .iter()
        .any(|prefix| text.clone().take(prefix.chars().count()).eq(prefix.chars()))
}

struct Trial {
    xs: Vec<f32>,
    /// Per segment: how much the gap before it stretches.
    weights: Vec<f32>,
    /// Per segment: its text touches the previous syllable's, so no hyphen goes between them
    /// unless the whole line is spread evenly (see [`Spot::touching`]).
    touching: Vec<bool>,
    shrinks: Vec<f32>,
    natural: f32,
    /// The width with every gap shrunk all it may. It is less than `natural` by less than the
    /// shrinks' sum when the line's right end isn't its last segment's (a text running on
    /// past an empty syllable's).
    shrunk: f32,
}

/// What a line adds at its end beyond its segments: the custos's width, if it has one, and
/// whether its last word goes on to the next line (so it may end with a hyphen).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Closing {
    custos: Option<f32>,
    word_goes_on: bool,
}

/// What spacing reads of a segment, gathered so the breaker's inner loop needn't reach into
/// the segment for it, packed: what is absent reads as zero, and flags say what is present.
#[derive(Clone, Copy, Debug)]
struct Space {
    ink: [f32; 2],
    spacing: [f32; 2],
    space_before: f32,
    right: f32,
    /// The text's left, width, lead and tail (see [`Text`]).
    text: [f32; 4],
    flags: u8,
    /// An internal gap of an EUOUAE block.
    fixed: bool,
    /// Left edge including a leading custos when the clef is mid-line.
    clef_left: f32,
    /// For a bar standing alone, the gap either side of it; else 0.
    bar_gap: f32,
}

/// What spacing reads of a segment's text (see [`LyricBox`](crate::engrave::LyricBox)).
#[derive(Clone, Copy, Debug)]
struct Text {
    left: f32,
    width: f32,
    lead: f32,
    tail: f32,
    word_end: bool,
    hyphenated: bool,
}

impl Text {
    fn ink_left(&self) -> f32 {
        self.left - self.lead
    }
}

const FIRST: u8 = 1;
const WORD_START: u8 = 2;
const IS_BAR: u8 = 4;
const HAS_INK: u8 = 8;
const HAS_SPACING: u8 = 16;
const HAS_TEXT: u8 = 32;
const WORD_END: u8 = 64;
const HYPHENATED: u8 = 128;

impl Space {
    #[inline(always)]
    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    #[inline(always)]
    fn first(&self) -> bool {
        self.has(FIRST)
    }

    #[inline(always)]
    fn word_start(&self) -> bool {
        self.has(WORD_START)
    }

    #[inline(always)]
    fn is_bar(&self) -> bool {
        self.has(IS_BAR)
    }

    #[inline(always)]
    fn ink(&self) -> Option<(f32, f32)> {
        self.has(HAS_INK).then_some((self.ink[0], self.ink[1]))
    }

    #[inline(always)]
    fn spacing(&self) -> Option<(f32, f32)> {
        self.has(HAS_SPACING).then_some((self.spacing[0], self.spacing[1]))
    }

    #[inline(always)]
    fn lyric(&self) -> Option<Text> {
        self.has(HAS_TEXT).then_some(Text {
            left: self.text[0],
            width: self.text[1],
            lead: self.text[2],
            tail: self.text[3],
            word_end: self.has(WORD_END),
            hyphenated: self.has(HYPHENATED),
        })
    }

    /// Where a custos after it is spaced from: the right end of its ink, its ledger lines
    /// counted only [`LEDGER_NEAR`] past its notes.
    fn wall_right(&self) -> Option<f32> {
        let (_, r) = self.ink()?;
        Some(self.spacing().map_or(r, |(_, s)| r.min(s + LEDGER_NEAR)))
    }

    fn of(seg: &Segment) -> Space {
        let flag = |on: bool, f: u8| if on { f } else { 0 };
        let pair = |p: Option<(f32, f32)>| p.map_or([0.0; 2], |(a, b)| [a, b]);
        let t = seg.lyric.as_ref();
        Space {
            fixed: false,
            clef_left: seg.clef_custos.map_or(f32::INFINITY, |p| p.ink_box()[0]),
            ink: pair(seg.ink),
            spacing: pair(seg.spacing),
            space_before: seg.space_before,
            right: seg.right(),
            text: t.map_or([0.0; 4], |t| [t.left, t.width, t.lead, t.tail]),
            flags: flag(seg.first, FIRST)
                | flag(seg.word_start, WORD_START)
                | flag(seg.is_bar(), IS_BAR)
                | flag(seg.ink.is_some(), HAS_INK)
                | flag(seg.spacing.is_some(), HAS_SPACING)
                | flag(t.is_some(), HAS_TEXT)
                | flag(t.is_some_and(|t| t.word_end), WORD_END)
                | flag(t.is_some_and(|t| t.hyphenated), HYPHENATED),
            bar_gap: if !seg.is_bar() {
                0.0
            } else if seg.light_bars && t.is_none() {
                LIGHT_BAR_GAP
            } else {
                BAR_GAP
            },
        }
    }
}

impl PartialEq for Space {
    /// Floats compare by their bits; what is absent is zero in both.
    fn eq(&self, o: &Space) -> bool {
        let b = f32::to_bits;
        self.flags == o.flags
            && self.fixed == o.fixed
            && b(self.clef_left) == b(o.clef_left)
            && self.ink.map(b) == o.ink.map(b)
            && self.spacing.map(b) == o.spacing.map(b)
            && b(self.space_before) == b(o.space_before)
            && self.text.map(b) == o.text.map(b)
            && b(self.right) == b(o.right)
            && b(self.bar_gap) == b(o.bar_gap)
    }
}

/// Width-independent, derived entirely from the engraving. Warming the cache does
/// not change equality between engravings.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fits(OnceLock<Arc<[Fit]>>);

impl PartialEq for Fits {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What the line breaker reads of a segment, so a line whose segments all read the same
/// breaks the same way. Floats compare by their bits.
#[derive(Clone, Copy, Debug)]
struct Fit {
    space: Space,
    after: Break,
    /// Where a line starting here starts, after its clef.
    start: f32,
    /// The custos's width, for a line ending here, or 0 if it has none.
    custos: f32,
    /// The extra demerits for a break after the segment, which hang on the next one too
    /// (each a whole number, so as exact in an f32 as in the f64 they are added in).
    cost: f32,
    flags: u8,
}

const END_OF_SCORE: u8 = 1;
/// The segment starts the initial's syllable.
const INITIAL: u8 = 2;
const HAS_CUSTOS: u8 = 4;
/// A line ending here ends inside a word that goes on.
const WORD_GOES_ON: u8 = 8;
/// A final line starting here continues a phrase or a paragraph. Keep this in
/// the fit so an edit to the preceding break invalidates cached candidates.
const CONTINUATION: u8 = 16;

impl Fit {
    fn closing(&self) -> Closing {
        Closing {
            custos: (self.flags & HAS_CUSTOS != 0).then_some(self.custos),
            word_goes_on: self.flags & WORD_GOES_ON != 0,
        }
    }

    fn initial(&self) -> bool {
        self.flags & INITIAL != 0
    }

    #[cfg(test)]
    fn cost(&self) -> f64 {
        f64::from(self.cost)
    }
}

impl PartialEq for Fit {
    fn eq(&self, o: &Fit) -> bool {
        let b = f32::to_bits;
        self.space == o.space
            && self.after == o.after
            && b(self.start) == b(o.start)
            && b(self.custos) == b(o.custos)
            && b(self.cost) == b(o.cost)
            && self.flags == o.flags
    }
}

/// What every line's candidates depend on beyond their own segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BreakKey {
    target: u32,
    indent: u32,
    hyphen: u32,
    word_space: u32,
    every_hyphen: bool,
    phrase_lines: bool,
    last_line: LastLine,
}

/// A break a line may take (see `Engraving::line_candidates`).
#[derive(Clone, Copy, Debug)]
struct Candidate {
    /// The segment the line ends after, counted from the line's first, so a line moved by
    /// an edit before it keeps its candidates as they are.
    end: u32,
    demerits: f64,
    break_cost: f32,
}

/// One line start's candidates in `BreakTable::cands`, and the last segment they read.
#[derive(Clone, Copy, Debug)]
struct Span {
    from: u32,
    to: u32,
    reach: u32,
}

/// The candidates of every line start the breaker has needed, for one column and indent,
/// with the fits they were worked out from.
#[derive(Clone, Debug)]
struct BreakTable {
    key: Option<BreakKey>,
    fits: Arc<[Fit]>,
    /// By line start, then whether the line is indented for the initial.
    lines: Vec<[Option<Span>; 2]>,
    cands: Vec<Candidate>,
    /// The breaker's least demerits (see `Engraving::lay_out`), `width` to a segment.
    best: Vec<Option<Best>>,
    width: usize,
    /// The previous layout's table, while this one takes what it can from it.
    old: Option<Box<BreakTable>>,
    /// How many leading fits the old table shares, and how many trailing ones.
    same_head: usize,
    same_tail: usize,
}

impl BreakTable {
    fn empty() -> BreakTable {
        BreakTable {
            key: None,
            fits: Arc::default(),
            lines: Vec::new(),
            cands: Vec::new(),
            best: Vec::new(),
            width: 0,
            old: None,
            same_head: 0,
            same_tail: 0,
        }
    }

    /// Starts a table for `eng`, keeping this one as the old table to reuse from when it was
    /// made for the same key.
    fn refit(&mut self, eng: &Engraving, key: BreakKey) {
        let fits = eng.fits();
        let mut old = std::mem::replace(self, BreakTable::empty());
        old.old = None;
        let n = fits.len();
        self.lines = vec![[None, None]; n];
        if old.key == Some(key) {
            let m = old.fits.len();
            let same_head = fits.iter().zip(old.fits.iter()).take_while(|(a, b)| a == b).count();
            let same_tail = fits.iter().rev().zip(old.fits.iter().rev()).take_while(|(a, b)| a == b).count();
            self.same_head = same_head;
            self.same_tail = same_tail.min(n).min(m);
            self.cands.reserve(old.cands.len());
            self.old = Some(Box::new(old));
        }
        self.key = Some(key);
        self.fits = fits;
    }

    /// The candidates of a line starting at `first`, from the old table if its segments are
    /// unchanged there, else worked out now, and the last segment they read.
    fn candidates(&mut self, eng: &Engraving, first: usize, indented: bool, target: f32, opts: &LayoutOptions) -> Span {
        let c = usize::from(indented);
        if let Some(sp) = self.lines[first][c] {
            return sp;
        }
        let n = self.fits.len();
        let from = self.cands.len();
        let mut reach = None;
        if let Some(old) = &self.old {
            let m = old.fits.len();
            // Unchanged before the edit: the same segments at the same place.
            let head = (first < m)
                .then(|| old.lines[first][c])
                .flatten()
                .filter(|sp| (sp.reach as usize) < self.same_head)
                .map(|sp| (sp, 0isize));
            // Unchanged after it: the same segments, moved by what the edit added or removed.
            let tail = || {
                let moved = first + self.same_tail >= n && first + m >= n;
                moved
                    .then(|| old.lines[first + m - n][c])
                    .flatten()
                    .map(|sp| (sp, n as isize - m as isize))
            };
            if let Some((sp, shift)) = head.or_else(tail) {
                self.cands.extend_from_slice(&old.cands[sp.from as usize..sp.to as usize]);
                reach = Some((sp.reach as isize + shift) as usize);
            }
        }
        let reach = match reach {
            Some(r) => r,
            None => eng.line_candidates(first, target, opts, &self.fits, &mut |c| self.cands.push(c)),
        };
        let to = self.cands.len();
        let sp = Span {
            from: from as u32,
            to: to as u32,
            reach: reach as u32,
        };
        self.lines[first][c] = Some(sp);
        sp
    }

    /// How many rows of the old table's `best`, for lines ending before each segment, hold
    /// for this one: those before the first segment whose fit changed, since a line's
    /// candidates ending there read only the fits up to it.
    fn same_best(&self, width: usize) -> usize {
        match &self.old {
            Some(old) if old.width == width && old.best.len() == (old.fits.len() + 1) * width => {
                self.same_head.min(old.fits.len() + 1).min(self.fits.len() + 1)
            }
            _ => 0,
        }
    }
}

/// The least demerits for the lines up to a segment, and where the last of them started and
/// how many lines came before it (see `Engraving::lay_out`).
type Best = (f64, u32, u32);

/// What [`Engraving::layout_cached`] keeps between layouts: the line breaker's work, so a
/// layout after a small edit redoes only the lines the edit touched.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayoutCache {
    /// Most recent last; one per column and indent the breaker has run with lately.
    tables: Vec<BreakTable>,
    /// How the last layout's lines were set across.
    shapes: Shapes,
    /// For one layout only, with nothing to keep for the next.
    once: bool,
}

impl LayoutCache {
    /// Takes the table for `key`, or the most recent one to start over in.
    fn take(&mut self, key: &BreakKey) -> BreakTable {
        match self.tables.iter().rposition(|t| t.key.as_ref() == Some(key)) {
            Some(i) => self.tables.remove(i),
            None => BreakTable::empty(),
        }
    }

    fn put(&mut self, mut table: BreakTable) {
        table.old = None;
        // A layout with a wide initial breaks up to three times, at different indents; tables
        // for another width wait for a layout at that width, which seldom comes.
        let target = table.key.map(|k| k.target);
        self.tables.retain(|t| t.key.map(|k| k.target) == target);
        if self.tables.len() >= 3 {
            self.tables.remove(0);
        }
        self.tables.push(table);
    }
}

impl Engraving {
    fn clef_before(&self, first: usize) -> Clef {
        if first == 0 {
            self.clef.clone()
        } else {
            self.segments[first - 1].clef.clone()
        }
    }

    fn line_start(&self, first: usize) -> (Option<Clef>, f32) {
        if !self.starts_with_clef(first) {
            return (None, 0.0);
        }
        let clef = self.clef_before(first);
        let start = clef_width(&clef) + CLEF_GAP;
        debug_assert_eq!(start, clef_pieces(&clef, 0.0).1 + CLEF_GAP);
        (Some(clef), start)
    }

    /// Whether a line starting at segment `first` opens with the clef in force.
    fn starts_with_clef(&self, first: usize) -> bool {
        !self.segments[first].starts_with_clef && first < self.inkless_from
    }

    /// Where the notes of a line starting at segment `first` may start: [`Self::line_start`]'s
    /// x, without the clef.
    fn start_x(&self, first: usize) -> f32 {
        if !self.starts_with_clef(first) {
            return 0.0;
        }
        let clef = if first == 0 { &self.clef } else { &self.segments[first - 1].clef };
        clef_width(clef) + CLEF_GAP
    }

    fn custos_for(&self, last: usize) -> Option<i8> {
        let seg = &self.segments[last];
        let rule = match seg.after {
            Break::Forced { custos, .. } => custos,
            _ => CustosRule::Default,
        };
        if !seg.euouae && self.segments.get(last + 1).is_some_and(|s| s.euouae) && rule != CustosRule::Force {
            return None;
        }
        if seg.suppress_custos || rule == CustosRule::Suppress {
            return None;
        }
        if self.custos_never {
            return None;
        }
        self.next_note.get(last).copied().flatten()
    }

    fn trial(&self, fits: &[Fit], first: usize, last: usize, start: f32) -> Trial {
        let mut cur = Cursor::at(start);
        let mut xs = Vec::with_capacity(last - first + 1);
        let mut weights = Vec::with_capacity(last - first + 1);
        let mut shrinks = Vec::with_capacity(last - first + 1);
        let mut touching = Vec::with_capacity(last - first + 1);
        let mut right = 0.0f32;
        let mut ink_end = start;
        let mut last_lyric = 0;
        // The same with every gap shrunk all it may: the segments shift left by the shrink
        // of all the gaps before them.
        let mut gone = 0.0f32;
        let mut cur_shrunk = cur;
        let mut right_shrunk = 0.0f32;
        let mut ink_end_shrunk = start;
        for fit in &fits[first..=last] {
            let seg = &fit.space;
            let spot = place(&cur, seg, self.hyphen, self.every_hyphen, self.word_space, start);
            let x = spot.x;
            xs.push(x);
            touching.push(spot.touching);
            if spot.touching {
                for w in &mut weights[last_lyric + 1..] {
                    *w = 0.0;
                }
            }
            weights.push(if xs.len() == 1 { 0.0 } else { spot.weight });
            if seg.lyric().is_some() {
                last_lyric = xs.len() - 1;
            }
            shrinks.push(if xs.len() == 1 { 0.0 } else { spot.shrink });
            let shrink = shrinks[shrinks.len() - 1];
            gone += shrink;
            cur = advance(&cur, seg, x, shrink);
            cur_shrunk = advance(&cur_shrunk, seg, x - gone, shrink);
            right = right.max(x + seg.right);
            right_shrunk = right_shrunk.max(x - gone + seg.right);
            if let Some(r) = seg.wall_right() {
                ink_end = ink_end.max(x + r);
                ink_end_shrunk = ink_end_shrunk.max(x - gone + r);
            }
        }
        Trial {
            xs,
            weights,
            touching,
            shrinks,
            natural: self.natural(&cur, right, ink_end, fits[last].closing()),
            shrunk: self.natural(&cur_shrunk, right_shrunk, ink_end_shrunk, fits[last].closing()),
        }
    }

    /// The width of the line `first..=last` set at `xs`, and its ink's right end.
    fn extent(&self, fits: &[Fit], first: usize, last: usize, xs: &[f32], start: f32) -> (f32, f32) {
        let mut cur = Cursor::at(start);
        let mut right = 0.0f32;
        let mut ink_end = start;
        for (fit, &x) in fits[first..=last].iter().zip(xs) {
            let seg = &fit.space;
            cur = advance(&cur, seg, x, 0.0);
            right = right.max(x + seg.right);
            if let Some(r) = seg.wall_right() {
                ink_end = ink_end.max(x + r);
            }
        }
        (self.natural(&cur, right, ink_end, fits[last].closing()), ink_end)
    }

    /// Whether the next text after segment `last` is in the same word, so a line ending there
    /// ends with a hyphen when its last text's word goes on.
    fn continues_past(&self, last: usize) -> bool {
        self.segments[last + 1..]
            .iter()
            .find(|s| s.lyric.is_some())
            .is_some_and(|s| !s.word_start)
    }

    /// The width a line ending at `last` needs: its segments, plus a trailing hyphen and the
    /// custos.
    fn natural(&self, cur: &Cursor, mut right: f32, ink_end: f32, close: Closing) -> f32 {
        if cur.word_continues
            && !cur.own_hyphen
            && close.word_goes_on
            && let Some(r) = cur.lyric_right
        {
            let gap = if self.every_hyphen { self.hyphen * HYPHEN_CLEAR } else { 0.0 };
            right = right.max(r + cur.lyric_tail + gap + self.hyphen);
        }
        if let Some(w) = close.custos {
            right = right.max(ink_end + CUSTOS_GAP + w);
        }
        right
    }

    /// How a line ending after segment `last` closes, for its width: what
    /// [`closings`](Self::closings) works out for every segment at once.
    #[cfg(test)]
    fn closing(&self, last: usize) -> Closing {
        Closing {
            custos: self.custos_width(last),
            word_goes_on: self.continues_past(last),
        }
    }

    /// The width of the custos at the end of a line ending at `last`, if it has one.
    fn custos_width(&self, last: usize) -> Option<f32> {
        if last + 1 < self.segments.len() {
            self.custos_for(last).map(|p| custos_piece(p, 0.0).1)
        } else {
            None
        }
    }

    /// Whether a line starting at each segment would start with a bar whose text doesn't
    /// lead into what follows: the segment starts with one, or draws nothing a reader sees
    /// first (no text, and no ink or only a custos) and the next segment does.
    fn bar_first(&self) -> Vec<bool> {
        let mut out = vec![false; self.segments.len()];
        let mut next = false;
        for (k, seg) in self.segments.iter().enumerate().rev() {
            let unseen =
                seg.lyric.is_none() && seg.pieces.iter().all(|p| p.role == Ink::Custos) && !matches!(seg.after, Break::Forced { .. });
            next = seg.starts_with_bar && !text_leads(seg) || unseen && next;
            out[k] = next;
        }
        out
    }

    /// The breaker's view of every segment.
    fn fits(&self) -> Arc<[Fit]> {
        Arc::clone(self.fits.0.get_or_init(|| self.compute_fits()))
    }

    fn compute_fits(&self) -> Arc<[Fit]> {
        let n = self.segments.len();
        let bar_first = self.bar_first();
        self.closings()
            .into_iter()
            .zip(&self.segments)
            .enumerate()
            .map(|(k, (closing, seg))| {
                let bar_led = bar_first.get(k + 1) == Some(&true) && matches!(seg.after, Break::Allowed | Break::InMelisma);
                let cost = self.break_cost(k) + if bar_led { BAR_SIDE_DEMERITS } else { 0.0 };
                debug_assert_eq!(f64::from(cost as f32), cost);
                let continuation = match k.checked_sub(1) {
                    None => false,
                    Some(prev) if self.phrase_lines => !self.phrase_end(prev),
                    Some(prev) => !matches!(self.segments[prev].after, Break::Forced { .. }),
                };
                let flag = |on: bool, f: u8| if on { f } else { 0 };
                let mut space = Space::of(seg);
                space.fixed = seg.euouae && k > 0 && self.segments[k - 1].euouae;
                let inside = seg.euouae && self.segments.get(k + 1).is_some_and(|s| s.euouae);
                Fit {
                    space,
                    after: if inside && !matches!(seg.after, Break::Forced { .. }) {
                        Break::Forbidden
                    } else {
                        seg.after
                    },
                    start: self.start_x(k),
                    custos: closing.custos.unwrap_or(0.0),
                    cost: cost as f32,
                    flags: flag(k + 1 == n, END_OF_SCORE)
                        | flag(
                            self.initial.as_ref().is_some_and(|i| i.syllable == seg.syllable && seg.first),
                            INITIAL,
                        )
                        | flag(closing.custos.is_some(), HAS_CUSTOS)
                        | flag(closing.word_goes_on, WORD_GOES_ON)
                        | flag(continuation, CONTINUATION),
                }
            })
            .collect()
    }

    /// `closing` for every segment at once, in one pass from the end, so the line breaker
    /// neither measures a custos nor scans ahead for the next text at each step.
    fn closings(&self) -> Vec<Closing> {
        let mut out = vec![Closing::default(); self.segments.len()];
        // Whether the next text after the segment being looked at starts a word.
        let mut next_word_start = None;
        for k in (0..self.segments.len()).rev() {
            out[k] = Closing {
                custos: self.custos_width(k),
                word_goes_on: next_word_start == Some(false),
            };
            if self.segments[k].lyric.is_some() {
                next_word_start = Some(self.segments[k].word_start);
            }
        }
        out
    }

    /// How far below the staff's center a line's lyric baseline must lie for every letter
    /// (and hyphen) to clear the ink over it by [`LYRIC_CLEARANCE`] (or [`RAISED_LYRIC_CLEARANCE`]), where that is lower than
    /// its usual drop; 0 if no ink hangs low enough to matter. `xs` and the hyphens are the
    /// line's, as set; `others` is the ink not in its segments (the clef and the custos),
    /// placed on the line.
    fn text_clearance(&self, first: usize, xs: &[f32], hyphens: &[f32], hyphen: Option<f32>, others: &[Piece]) -> f32 {
        let segments = &self.segments[first..first + xs.len()];
        let hyphen_top = HYPHEN_TOP * self.lyric_size;
        // Ink no lower than this can't reach past the usual drop even over the tallest
        // letter, so need not be looked at; most lines have none lower.
        let tallest = segments
            .iter()
            .filter_map(|s| s.lyric.as_ref())
            .flat_map(|t| &t.tops)
            .map(|e| e.2)
            .chain((!hyphens.is_empty() || hyphen.is_some()).then_some(hyphen_top))
            .fold(0.0f32, f32::max);
        let clearance = if self.lyric_drop < TEXT_DROP {
            RAISED_LYRIC_CLEARANCE
        } else {
            LYRIC_CLEARANCE
        };
        // The initial needs this line's clearance even when a later low note
        // lowers the score's lyrics farther.
        let low = HALF_STAFF + self.lyric_drop - clearance - tallest;
        let segment_ink = line_segments(segments)
            .zip(xs)
            .flat_map(|((_, pieces), &x)| pieces.map(move |p| (p, x)));
        let inks: Vec<(f32, f32, f32)> = segment_ink
            .chain(others.iter().map(|p| (p, 0.0)))
            .filter_map(|(p, x)| {
                let [l, _, r, bottom] = p.ink_box();
                (bottom > low).then_some((l + x - LYRIC_SIDE, r + x + LYRIC_SIDE, bottom))
            })
            .collect();
        if inks.is_empty() {
            return 0.0;
        }
        let mut boxes: Vec<(f32, f32, f32)> = Vec::new();
        for (seg, &x) in segments.iter().zip(xs) {
            if let Some(t) = &seg.lyric {
                let left = x + t.left;
                boxes.extend(t.tops.iter().map(|&(l, r, top)| (left + l, left + r, top)));
            }
        }
        let h = self.hyphen / 2.0;
        boxes.extend(hyphens.iter().chain(hyphen.as_ref()).map(|&c| (c - h, c + h, hyphen_top)));
        // In order of left edge, so the letters under a piece of ink are a short run of them.
        boxes.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let widest = boxes.iter().fold(0.0f32, |a, e| a.max(e.1 - e.0));
        let mut need = 0.0f32;
        for (l, r, bottom) in inks {
            let from = boxes.partition_point(|e| e.0 < l - widest - 1.0);
            for &(_, _, top) in boxes[from..].iter().take_while(|e| e.0 < r).filter(|e| e.1 > l) {
                need = need.max(bottom + clearance + top);
            }
        }
        need
    }

    /// The ledger lines that join those of neighbouring notes on the line `first..=last`, set
    /// at `xs`: where, as the line is set, they would all but meet ([`LEDGER_GAP`]) with no
    /// bar, clef or custos between them. GregorioTeX's meet at its word space between notes
    /// and part as justifying opens the gap, so these do too.
    fn ledger_bridges(&self, first: usize, last: usize, xs: &[f32]) -> Vec<(f32, f32, f32)> {
        // (y, left, right)
        let mut ledgers: Vec<(f32, f32, f32)> = Vec::new();
        for (seg, &x) in self.segments[first..=last].iter().zip(xs) {
            for p in seg.pieces.iter().filter(|p| p.role == Ink::Ledger) {
                if let Mark::Rect { x: l, y, w, .. } = p.mark {
                    ledgers.push((y, x + l, x + l + w));
                }
            }
        }
        if ledgers.len() < 2 {
            return Vec::new();
        }
        // Bars, clefs and custodes part ledger lines at any height. Accidentals and
        // ictus only part the lines they touch, as in clear_ledgers.
        let mut walls = Vec::new();
        for (seg, &x) in self.segments[first..=last].iter().zip(xs) {
            for p in &seg.pieces {
                let every = match p.role {
                    Ink::Bar | Ink::Clef | Ink::Custos => true,
                    Ink::Accidental | Ink::Ictus => false,
                    _ => continue,
                };
                let [l, t, r, b] = p.ink_box();
                let (t, b) = if every { (f32::MIN, f32::MAX) } else { (t, b) };
                walls.push((x + l, t, x + r, b));
            }
        }
        ledgers.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        ledgers
            .windows(2)
            .filter(|w| {
                let ((y, _, r), (y2, l, _)) = (w[0], w[1]);
                y == y2
                    && l > r
                    && l - r < LEDGER_GAP
                    && !walls
                        .iter()
                        .any(|&(left, t, right, b)| right > r && left < l && t < y + STAFF_LINE && b > y)
            })
            .map(|w| (w[0].0, w[0].2, w[1].1))
            .collect()
    }

    /// How far the lyric baseline lies below the staff's bottom line.
    fn text_drop(&self) -> f32 {
        text_drop(self.lyric_drop, self.lowest)
    }

    /// How much wider than its column the initial may be drawn (see [`INITIAL_SLACK`]).
    fn initial_slack(&self) -> f32 {
        if self.initial.as_ref().is_some_and(|i| i.lines == 1) {
            INITIAL_SLACK
        } else {
            0.0
        }
    }

    /// The lyrics share a drop across the score, but only notes on the first
    /// staff should make its capital taller.
    fn opening_drop(&self, last: usize) -> f32 {
        if self.lowest >= BELOW_STAFF {
            return self.lyric_drop;
        }
        let lowest = self.segments[..=last]
            .iter()
            .flat_map(|s| s.heads.iter().map(|h| self.notes[s.note(h.note) as usize].position))
            .min()
            .unwrap_or(0);
        text_drop(self.lyric_drop, lowest)
    }

    /// Size the initial to the first staff, narrowing it if need be to the column
    /// the breaker left. Full-height capitals span from the first staff's top line
    /// to its shared lyric baseline; lowered capitals (`scale < 1.0`) grow only for
    /// low notes on the first staff itself.
    fn one_staff_initial(&self, init: &InitialBox, last: usize, clear: f32, column: f32) -> InitialSize {
        let drop = if init.lowered() {
            self.opening_drop(last)
        } else {
            self.text_drop()
        };
        let baseline = HALF_STAFF + drop;
        let natural = (baseline.max(clear) + HALF_STAFF) / CAP_HEIGHT * init.scale;
        let size = if init.advance_em > 0.0 {
            natural.min((column + INITIAL_SLACK) / init.advance_em)
        } else {
            natural
        };
        let above = if init.size > 0.0 { init.above * size / init.size } else { 0.0 };
        InitialSize { size, natural, above }
    }

    /// How a line ending after segment `end` closes: whether it is set ragged, and the extra
    /// demerits for the break it takes.
    #[cfg(test)]
    fn line_end(&self, end: usize, opts: &LayoutOptions) -> (bool, f64) {
        (self.ragged(end, opts), self.break_cost(end))
    }

    /// Whether a line ending after segment `end` is set ragged: with phrase lines, every line,
    /// as a hymnal sets its verse.
    fn ragged(&self, end: usize, opts: &LayoutOptions) -> bool {
        end + 1 == self.segments.len() && opts.last_line == LastLine::Ragged
            || matches!(self.segments[end].after, Break::Forced { justify: false, .. })
            || self.phrase_lines
    }

    /// Whether, with phrase lines, a line may end a phrase after segment `end`: after a half,
    /// full or double bar whose text doesn't lead into what follows.
    fn phrase_end(&self, end: usize) -> bool {
        let seg = &self.segments[end];
        self.phrase_lines && seg.after == Break::Allowed && !seg.bars.is_empty() && !seg.light_bars && !text_leads(seg)
    }

    /// A light bar can part a long phrase, but doesn't end a short one.
    fn light_phrase_end(&self, end: usize) -> bool {
        let seg = &self.segments[end];
        self.phrase_lines && seg.after == Break::Allowed && seg.light_bars && !text_leads(seg)
    }

    /// The extra demerits for a line break after segment `end`.
    fn break_cost(&self, end: usize) -> f64 {
        let after = self.segments[end].after;
        // A syllable's end is a better break than a cut inside its melisma, a word's end
        // better still, and a bar best, unless its text leads into what follows (a ℣ before
        // its verse), which a line ending there would leave behind.
        let seg = &self.segments[end];
        let in_word = if self.phrase_lines { IN_WORD_DEMERITS } else { 0.0 };
        match after {
            Break::Allowed if self.phrase_end(end) => PHRASE_END_DEMERITS,
            Break::Allowed if self.light_phrase_end(end) => LIGHT_PHRASE_DEMERITS,
            Break::InMelisma => MELISMA_DEMERITS + in_word,
            Break::Allowed if seg.is_bar() && text_leads(seg) && end + 1 < self.segments.len() => BAR_SIDE_DEMERITS,
            Break::Allowed if seg.is_bar() => AFTER_BAR_DEMERITS,
            Break::Allowed if self.segments.get(end + 1).is_none_or(|s| s.word_start) => WORD_END_DEMERITS,
            Break::Allowed => in_word,
            _ => 0.0,
        }
    }

    /// The breaks a line starting at segment `first` may take in a column `target` wide: for
    /// each, the segment it ends after, the line's demerits and the break's own, in the order
    /// the breaker tries them. Passed to `emit`; returns the last segment it looked at.
    fn line_candidates(&self, first: usize, target: f32, opts: &LayoutOptions, fits: &[Fit], emit: &mut dyn FnMut(Candidate)) -> usize {
        let n = self.segments.len();
        let start = fits[first].start;
        // Packs the line one segment at a time, as `trial` does, so each candidate costs
        // one step instead of a repack.
        let mut cur = Cursor::at(start);
        let mut right = 0.0f32;
        let mut ink_end = start;
        // How far the line's gaps stretch together, relative to a gap between words.
        let mut stretch_weight = 0.0f32;
        // The part of it since the last text, which a touching text takes back.
        let mut since_text = 0.0f32;
        // How far its word gaps may shrink together, and the line as packed with them
        // all shrunk (see `Trial::shrunk`).
        let mut gone = 0.0f32;
        let mut cur_shrunk = cur;
        let mut right_shrunk = 0.0f32;
        let mut ink_end_shrunk = start;
        // Whether this line has passed a boundary where it may end.
        let mut breakable_seen = false;
        for (last, fit) in fits.iter().enumerate().skip(first) {
            let seg = &fit.space;
            let end_of_score = last + 1 == n;
            let forced = matches!(fit.after, Break::Forced { .. });
            let breakable = end_of_score || forced || matches!(fit.after, Break::Allowed | Break::InMelisma);
            let spot = place(&cur, seg, self.hyphen, self.every_hyphen, self.word_space, start);
            let x = spot.x;
            if spot.touching {
                stretch_weight -= since_text;
                since_text = 0.0;
            }
            let shrink = if last > first { spot.shrink } else { 0.0 };
            if last > first {
                stretch_weight += spot.weight;
                since_text += spot.weight;
                gone += shrink;
            }
            if seg.lyric().is_some() {
                since_text = 0.0;
            }
            cur = advance(&cur, seg, x, shrink);
            cur_shrunk = advance(&cur_shrunk, seg, x - gone, shrink);
            right = right.max(x + seg.right);
            right_shrunk = right_shrunk.max(x - gone + seg.right);
            if let Some(r) = seg.wall_right() {
                ink_end = ink_end.max(x + r);
                ink_end_shrunk = ink_end_shrunk.max(x - gone + r);
            }
            let close = fit.closing();
            let natural = self.natural(&cur, right, ink_end, close);
            let shrink = natural - self.natural(&cur_shrunk, right_shrunk, ink_end_shrunk, close);
            // A line may be a little wider than the column: its word gaps shrink, as
            // GregorioTeX's glue does.
            let over = natural > target + shrink;
            let squeezed = natural > target && !over;
            // Past the width with only forbidden breaks behind it, as in an unclosed
            // `<nlba>`: the line ends at the last of them, or after this segment when it
            // alone is too wide, rather than nowhere, which left the walk back to set every
            // segment on a line of its own.
            let stuck = over && !breakable_seen;
            if breakable || stuck {
                // The initial's syllable keeps to the first line even when too wide for it:
                // ending before it would part it from the bar or clef written before it.
                let end = if stuck && last > first && !fit.initial() { last - 1 } else { last };
                let gaps = (last - first) as f32;
                // A stuck line ends before this segment, so the break it takes is `end`'s.
                let (ragged, break_cost) = (self.ragged(end, opts), fits[end].cost);
                let badness = if over {
                    if last == first || stuck { 10000.0 } else { f32::INFINITY }
                } else if squeezed {
                    let r = (natural - target) / shrink;
                    (100.0 * r * r * r).min(10000.0)
                } else if ragged && self.phrase_lines && (!end_of_score || fits[first].flags & CONTINUATION != 0) {
                    // A phrase too long for the column is parted evenly, rather than leaving
                    // a word or two on a staff of their own: the score's last line too, when
                    // it ends a phrase begun on the line before.
                    let r = (target - natural).max(0.0) / target;
                    100.0 * r * r
                } else if end_of_score && !self.phrase_lines && opts.last_line == LastLine::Ragged && fits[first].flags & CONTINUATION != 0
                {
                    let chant = (natural - start).max(0.0);
                    let short = target * ORPHAN_FILL;
                    if chant < short && matches!(fits[first..=last].iter().filter(|f| f.space.has(HAS_TEXT)).take(3).count(), 1 | 2) {
                        ORPHAN_BADNESS * (2.0 - chant / short)
                    } else {
                        0.0
                    }
                } else if ragged {
                    0.0
                } else if gaps == 0.0 {
                    // As bad as the loosest line with gaps, so splitting a loose line
                    // into one-segment lines never looks cheaper.
                    if target - natural > 0.5 { 10000.0 } else { 0.0 }
                } else {
                    // A line of one word whose syllables touch can only stretch evenly, if at all.
                    let capacity = if stretch_weight > 0.0 { stretch_weight } else { gaps };
                    let r = (target - natural) / (capacity * STRETCH);
                    (100.0 * r * r * r).min(10000.0)
                };
                if badness.is_finite() {
                    // As GregorioTeX (looseness -1, tolerance 9000): as few lines as can be
                    // set no looser than it allows, the best of those by demerits.
                    // In f64: a long score's sum of line penalties would swamp f32.
                    let b = f64::from(badness);
                    let d = (10.0 + b) * (10.0 + b) + LINE_PENALTY + TOO_LOOSE * (b - f64::from(TOLERANCE)).max(0.0);
                    // A syllable's end is a better break than a cut inside its melisma.
                    emit(Candidate {
                        end: (end - first) as u32,
                        demerits: d,
                        break_cost,
                    });
                }
            }
            if forced || over {
                return last;
            }
            breakable_seen |= breakable;
        }
        n - 1
    }

    /// The key of the line `set` describes: every number its shape is worked out from.
    fn shape_key(&self, set: &LineSet) -> ShapeKey {
        let segments = &self.segments[set.first..=set.last];
        let f = f32::to_bits;
        let mut words = Vec::with_capacity(16);
        words.extend([
            f(set.indent),
            f(set.target),
            u32::from(set.ragged) | u32::from(self.phrase_lines) << 1 | u32::from(self.short_last_staff) << 2,
            f(set.start),
            set.custos.map_or(u32::MAX, |p| p as u8 as u32),
            u32::from(set.first >= self.inkless_from),
            u32::from(self.continues_past(set.last)),
            f(self.hyphen),
            u32::from(self.every_hyphen),
            f(self.word_space),
            f(self.lyric_size),
            f(self.lyric_drop),
        ]);
        match set.clef {
            Some(c) => words.extend([1 + c.kind as u32, u32::from(c.line), u32::from(c.flat)]),
            None => words.push(0),
        }
        let ink: Vec<Arc<SegmentInk>> = segments.iter().map(|s| Arc::clone(&s.body)).collect();
        let mut h = words.len() as u64;
        let mut mix = |x: u64| h = (h.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
        for &w in &words {
            mix(u64::from(w));
        }
        for i in &ink {
            mix(Arc::as_ptr(i) as usize as u64);
        }
        ShapeKey { hash: h, words, ink }
    }

    /// Sets the line `set` describes across the page.
    fn shape(&self, fits: &[Fit], set: &LineSet) -> LineShape {
        let LineSet {
            first,
            last,
            indent: line_indent,
            target,
            ragged,
            start,
            ..
        } = *set;
        let trial = self.trial(fits, first, last, start);
        let mut xs = trial.xs.clone();
        let gaps = last - first;
        let mut stretch = 0.0;
        let mut word_gap_stretch = 0.0;
        // Whether the slack went evenly into every gap, touching ones included.
        let mut spread = false;
        // A phrase line is set toward the column's edge as far as its gaps may stretch
        // without looking sparse, so the right edge reads as a page's and not a staircase;
        // what is left over stays at the line's end, where its staff ends.
        let fill = if !ragged {
            target
        } else if self.phrase_lines {
            target.min(trial.natural * (1.0 + PHRASE_STRETCH))
        } else {
            0.0
        };
        if gaps > 0 && trial.natural < fill {
            let target = fill;
            // Each gap takes its share of the slack. A line whose gaps can't stretch (one
            // word, its syllables touching) spreads it evenly when that leaves room for a
            // hyphen in every gap; less slack stays at the line's end, as in GregorioTeX,
            // whose touching syllables have no glue.
            let total: f32 = trial.weights.iter().sum();
            let even = total <= 0.0;
            let per = (target - trial.natural) / if even { gaps as f32 } else { total };
            if !even || (per >= self.hyphen + HYPHEN_MIN_GAP && !fits[first + 1..=last].iter().any(|f| f.space.fixed)) {
                spread = even;
                word_gap_stretch = per;
                for (i, x) in xs.iter_mut().enumerate().skip(1) {
                    stretch += per * if even { 1.0 } else { trial.weights[i] };
                    *x += stretch;
                }
            }
        }
        let capacity = trial.natural - trial.shrunk;
        if gaps > 0 && trial.natural > target && capacity > 0.0 {
            // Too wide by no more than its word gaps can give: they shrink alike. The
            // line's width is the most of linear functions of how far they shrink, so
            // shrinking them by this part of their all narrows it at least as much.
            let part = ((trial.natural - target) / capacity).min(1.0);
            for (i, x) in xs.iter_mut().enumerate().skip(1) {
                stretch -= part * trial.shrinks[i];
                *x += stretch;
            }
        }
        // The line's extent as set.
        let (natural, ink_end) = self.extent(fits, first, last, &xs, start);
        let custos = set.custos.map(|p| (p, ink_end + CUSTOS_GAP));
        // Hyphens.
        let mut hyphens = Vec::new();
        let mut prev_lyric: Option<(f32, bool)> = None;
        for (i, s) in self.segments[first..=last].iter().enumerate() {
            if let Some(t) = &s.lyric {
                // Wherever a word's syllables are apart, right after the first text, as
                // GregorioTeX sets it, or centred between them with a hyphen in every gap. Placing them decided that, unless an even spread
                // parted touching ones, which leaves room for it between their advances
                // (so it keeps off the next text's ink); the final positions' floats
                // aren't tested again.
                if let Some((r, true)) = prev_lyric
                    && !s.word_start
                    && (!trial.touching[i] || spread)
                {
                    let next = xs[i] + t.ink_left();
                    hyphens.push(if self.every_hyphen {
                        // Centred between the two texts' inks.
                        f32::midpoint(r, next)
                    } else {
                        (r + self.hyphen / 2.0).min(next - self.hyphen / 2.0)
                    });
                }
                prev_lyric = Some((xs[i] + t.ink_right(), !t.word_end && !t.hyphenated));
            }
        }
        let hyphen = match prev_lyric {
            // Clear of its syllable as a hyphen within the line is, with one in every gap.
            Some((r, true)) if self.continues_past(last) => {
                Some(r + self.hyphen * if self.every_hyphen { 0.5 + HYPHEN_CLEAR } else { 0.5 })
            }
            _ => None,
        };
        for x in xs.iter_mut().chain(hyphens.iter_mut()) {
            *x += line_indent;
        }
        let hyphen = hyphen.map(|h| h + line_indent);
        let custos = custos.map(|(p, x)| (p, x + line_indent));
        let bridges = self.ledger_bridges(first, last, &xs);
        // Vertical extent.
        let custos_ink = custos.map(|(p, x)| custos_piece(p, x).0);
        let mut ink_top = -HALF_STAFF;
        let mut ink_bottom = HALF_STAFF;
        // A clef rises above the staff: on the top line it must not be clipped, and on a
        // later one it must clear the descenders of the lyrics above.
        let clef_ink = set.clef.map(|c| clef_pieces(c, 0.0).0).unwrap_or_default();
        let line_ink = line_segments(&self.segments[first..=last]).flat_map(|(_, pieces)| pieces);
        // The custos counts too: one announcing a high note rises above the staff.
        for p in clef_ink.iter().chain(line_ink).chain(&custos_ink) {
            let (a, b) = p.y_extent();
            ink_top = ink_top.min(a);
            ink_bottom = ink_bottom.max(b);
        }
        let mut ascent = 0.0f32;
        let mut descent = 0.0f32;
        for seg in &self.segments[first..=last] {
            if let Some(alt) = &seg.alt {
                ascent = ascent.max(alt.ascent);
                descent = descent.max(alt.descent);
            }
        }
        let alt_baseline = ink_top - ANNOTATION_GAP - descent;
        if ascent > 0.0 {
            ink_top = alt_baseline - ascent;
        }
        let has_lyrics = self.segments[first..=last].iter().any(|s| s.lyric.is_some());
        let staffless = has_lyrics && first >= self.inkless_from;
        let tops = if staffless {
            self.segments[first..=last]
                .iter()
                .filter_map(|s| s.lyric.as_ref())
                .flat_map(|t| &t.tops)
                .fold(0.0f32, |a, e| a.max(e.2))
        } else {
            0.0
        };
        let clear = if has_lyrics && !staffless {
            let others: Vec<Piece> = clef_ink.iter().map(|p| p.shifted(line_indent)).chain(custos_ink).collect();
            self.text_clearance(first, &xs, &hyphens, hyphen, &others)
        } else {
            0.0
        };
        // Shrinking to the column can land a rounding error past it; that is the column.
        let natural = if natural > target && natural < target + 1e-3 {
            target
        } else {
            natural
        };
        let right = line_indent + if ragged { natural } else { target.max(natural) };
        // A ragged line's staff ends at its ink, the custos's counted: the score's last line
        // with a short last staff, and with phrase lines every ragged line.
        let short = if last + 1 == self.segments.len() {
            self.short_last_staff || self.phrase_lines
        } else {
            self.phrase_lines
        };
        let staff_end = (short && ragged).then(|| custos.map_or(line_indent + ink_end, |(p, x)| x + custos_piece(p, 0.0).1));
        LineShape {
            xs,
            indent: line_indent,
            custos,
            hyphen,
            hyphens,
            staffless,
            staff_end,
            stretch: word_gap_stretch,
            bridges,
            ink_top,
            alt_baseline,
            ink_bottom,
            has_lyrics,
            tops,
            clear,
            right,
        }
    }

    /// Lays the engraving out at `width` output units, with the default [`LayoutOptions`]. The
    /// layout shares the engraving, so it is laid out from an `Arc`:
    /// `Arc::new(score.engrave(metrics, &style)).layout(600.0)`. A
    /// [`Chant`](crate::Chant) does this for you.
    #[must_use]
    pub fn layout(self: &Arc<Self>, width: f32) -> Layout {
        self.layout_with(width, &LayoutOptions::default())
    }

    /// Lays the engraving out at `width` output units.
    ///
    /// A stretch of notes too wide for the column with no break allowed in it (one long
    /// neume, or a column narrower than a clef and a syllable) still gets its line, which
    /// runs past `width`; the layout, and every staff, widen with it. That is the only
    /// way the layout comes out wider than asked: compare [`Layout::size`] with `width` to
    /// tell.
    #[must_use]
    pub fn layout_with(self: &Arc<Self>, width: f32, opts: &LayoutOptions) -> Layout {
        let mut once = LayoutCache {
            once: true,
            ..LayoutCache::default()
        };
        self.layout_cached(width, opts, &mut once)
    }

    /// Lays the engraving out as [`layout_with`](Self::layout_with) does, reusing the line breaker's
    /// work from the last layout made with `cache` wherever the engraving is unchanged. The
    /// layout is the same as without the cache; a small edit costs a few lines' breaking
    /// rather than the score's.
    pub(crate) fn layout_cached(self: &Arc<Self>, width: f32, opts: &LayoutOptions, cache: &mut LayoutCache) -> Layout {
        let mut layout = self.lay_out(width, opts, None, cache);
        // A capital spanning staves farther apart than the nominal pitch, or standing on
        // lyrics set lower than usual, is wider than the column the breaker left for it;
        // break again with room for it. A new break can change the span, so allow one more
        // try before narrowing the capital to fit.
        for _ in 0..2 {
            match layout.initial {
                Some(placed) if placed.natural_width > placed.column + self.initial_slack() + 0.01 => {
                    layout = self.lay_out(width, opts, Some(placed.natural_width), cache);
                }
                _ => break,
            }
        }
        // With phrase lines, a first phrase parted only because the initial's column narrows
        // its line is kept whole with a smaller one-staff initial, down to MIN_FIT_COLUMN of
        // its column but never narrower than its annotations: a phrase is sung as a line.
        if self.phrase_lines
            && let Some(placed) = layout.initial
            && let Some(init) = self.initial.as_ref().filter(|i| i.lines == 1)
            && layout
                .lines
                .first()
                .is_some_and(|l| l.last + 1 < self.segments.len() && !self.phrase_end(l.last))
        {
            let floor = init.annotations.iter().map(|a| a.1).fold(0.0f32, f32::max);
            let columns = [0.9, 0.8, 0.7, MIN_FIT_COLUMN].map(|share| placed.column * share);
            let columns = columns.into_iter().filter(|&c| c >= floor && c < placed.column);
            let target = (usable_width(width) / opts.sanitized().scale).min(MAX_WIDTH);
            // First try for the whole phrase. Only if that fails, try to keep
            // the opening verse up to its light bar, unless it already fits.
            let narrow = |ends: fn(&Self, usize) -> bool| {
                let mut columns = columns.clone();
                let fits = |&column: &f32| self.first_phrase_fits(target, init.before + column + INITIAL_GAP, opts, ends);
                let narrowest = columns.next_back().filter(fits)?;
                Some(columns.find(fits).unwrap_or(narrowest))
            };
            let column = narrow(Self::phrase_end).or_else(|| {
                let last = layout.lines[0].last;
                if (0..=last).any(|k| self.light_phrase_end(k)) {
                    return None;
                }
                narrow(Self::light_phrase_end)
            });
            if let Some(column) = column {
                let mut once = LayoutCache {
                    once: true,
                    ..LayoutCache::default()
                };
                return self.lay_out(width, opts, Some(-column), &mut once);
            }
        }
        layout
    }

    /// Try a one-line initial without setting any lines. If the first line can't reach a
    /// phrase end, the trial stops there. Reaching one isn't sufficient: e.g. a second
    /// bar immediately after it can make breaking there more expensive than splitting
    /// the phrase. In that case follow the same costs and tie order as `break_lines`,
    /// only until every remaining path agrees on whether line one ends a phrase.
    fn first_phrase_fits(&self, target: f32, indent: f32, opts: &LayoutOptions, ends: fn(&Self, usize) -> bool) -> bool {
        let fits = self.fits();
        // Cheapest path to each reachable segment and whether it kept the first phrase.
        let mut best = vec![Some((0.0, false))];
        let mut pending = [1usize, 0];
        for first in 0..fits.len() {
            let Some((base, whole)) = best[first] else { continue };
            pending[usize::from(whole)] -= 1;
            let width = if first == 0 { target - indent } else { target };
            self.line_candidates(first, width, opts, &fits, &mut |c| {
                let end = first + c.end as usize;
                let total = base + c.demerits + f64::from(c.break_cost);
                if best.len() <= end + 1 {
                    best.resize(end + 2, None);
                }
                if let Some((old, kept)) = best[end + 1] {
                    if total >= old {
                        return;
                    }
                    pending[usize::from(kept)] -= 1;
                }
                let kept = if first == 0 { ends(self, end) } else { whole };
                best[end + 1] = Some((total, kept));
                pending[usize::from(kept)] += 1;
            });
            if pending[0] == 0 || pending[1] == 0 {
                return pending[1] != 0;
            }
        }
        false
    }

    /// The optimal-fit breaks: the first and last segment of each line, from the cheapest
    /// way to end the score. The first `indented` lines make room for the initial and are
    /// `indent` narrower, so the breaker tracks how many lines came before, up to that count.
    /// The best rows end up in `table`, for the next layout after an edit to start from.
    fn break_lines(&self, table: &mut BreakTable, indented: usize, indent: f32, target: f32, opts: &LayoutOptions) -> Vec<(usize, usize)> {
        let n = self.segments.len();
        let w = indented + 1;
        // best[k * w + j]: least demerits for lines ending just before segment k, with j lines
        // so far (capped at `indented`), and where the last line started and its own j.
        // The rows before the edit come out as last time: lines ending there read only
        // segments before it.
        let same = table.same_best(w);
        let mut best: Vec<Option<Best>> = Vec::with_capacity((n + 1) * w);
        if let Some(old) = &mut table.old {
            best.extend_from_slice(&old.best[..same * w]);
            old.best = Vec::new();
        }
        best.resize((n + 1) * w, None);
        best[0] = Some((0.0, 0, 0));
        for first in 0..n {
            for j in 0..=indented {
                let Some((base, _, _)) = best[first * w + j] else { continue };
                let next = (j + 1).min(indented);
                let indented_line = j < indented;
                let line_target = if indented_line { target - indent } else { target };
                let mut consider = |c: Candidate| {
                    let end = first + c.end as usize;
                    if end + 1 < same {
                        return;
                    }
                    let total = base + c.demerits + f64::from(c.break_cost);
                    let row = &mut best[(end + 1) * w + next];
                    if row.is_none_or(|(b, _, _)| total < b) {
                        *row = Some((total, first as u32, j as u32));
                    }
                };
                if table.lines.is_empty() {
                    self.line_candidates(first, line_target, opts, &table.fits, &mut consider);
                } else {
                    let sp = table.candidates(self, first, indented_line, line_target, opts);
                    if (sp.reach as usize) + 1 >= same {
                        for &c in &table.cands[sp.from as usize..sp.to as usize] {
                            consider(c);
                        }
                    }
                }
            }
        }
        // Walk back from the end, from the cheapest final state.
        let mut ranges = Vec::new();
        let mut k = n;
        let last_row = &best[n * w..];
        let mut j = (0..=indented)
            .filter(|&j| last_row[j].is_some())
            .min_by(|&a, &b| last_row[a].unwrap().0.total_cmp(&last_row[b].unwrap().0))
            .unwrap_or(indented);
        while k > 0 {
            let (first, pj) = best[k * w + j].map_or((k - 1, j), |(_, f, pj)| (f as usize, pj as usize));
            ranges.push((first, k - 1));
            k = first;
            j = pj;
        }
        ranges.reverse();
        if !table.lines.is_empty() {
            table.best = best;
            table.width = w;
        }
        ranges
    }

    /// Where the initial goes beside the first `lines`, in a column `column` wide, and how
    /// big it is; with how far down its ink reaches.
    fn place_initial(&self, lines: &[PlacedLine], column: f32, opening: Option<InitialSize>) -> Option<(PlacedInitial, f32)> {
        let init = self.initial.as_ref()?;
        let first = lines.first()?;
        let (baseline, size, natural, above) = if let Some(cap) = opening {
            // Stand on the shared lyric baseline, sized to the first staff alone.
            let baseline = if first.has_lyrics {
                first.baseline
            } else {
                first.staff + HALF_STAFF + self.text_drop()
            };
            (baseline, cap.size, cap.natural, cap.above)
        } else {
            // From the first staff's top line to the bottom line of the last staff it spans.
            let last = &lines[init.lines.min(lines.len()) - 1];
            let cap = (last.staff + HALF_STAFF) - (first.staff - HALF_STAFF);
            let natural = cap / CAP_HEIGHT * init.scale;
            let mut size = natural;
            if init.advance_em > 0.0 {
                size = size.min(column / init.advance_em);
            }
            (last.staff + HALF_STAFF, size, natural, init.above)
        };
        let width = init.advance_em * size;
        let placed = PlacedInitial {
            // Flush initials stay at the margin even under a wider annotation.
            x: if init.before == 0.0 {
                0.0
            } else {
                (init.before + (column - width) / 2.0).max(0.0)
            },
            baseline,
            size,
            column,
            natural_width: init.advance_em * natural,
            annotation_baseline: if init.lowered() {
                // Over the capital's own top, which stands below the staff's top line.
                baseline - size * CAP_HEIGHT - above - ANNOTATION_GAP
            } else {
                first.staff - HALF_STAFF - above - ANNOTATION_GAP
            },
        };
        Some((placed, baseline + init.descent.max(init.depth_em) * size))
    }

    fn lay_out(self: &Arc<Self>, width: f32, opts: &LayoutOptions, column: Option<f32>, cache: &mut LayoutCache) -> Layout {
        let scale = opts.sanitized().scale;
        let width = usable_width(width);
        let target = (width / scale).min(MAX_WIDTH);
        let n = self.segments.len();
        if n == 0 {
            return Layout::new(Arc::clone(self), Vec::new(), None, target, 0.0, scale);
        }
        // The first `indented` lines make room for the initial.
        let indented = self.initial.as_ref().map_or(0, |i| i.lines);
        // A negative `column` is a column narrower than the initial's own, which narrows the
        // capital to it (see `layout_cached`); a positive one, a wider column.
        let column = self.initial.as_ref().map_or(0.0, |i| match column {
            Some(c) if c < 0.0 => -c,
            _ => column.unwrap_or(0.0).max(i.column()),
        });
        let before = self.initial.as_ref().map_or(0.0, |i| i.before);
        let indent = if indented > 0 { before + column + INITIAL_GAP } else { 0.0 };
        // Each line's candidate breaks depend only on its own segments, so they come from the
        // cache when those are unchanged (see `BreakTable`).
        let key = BreakKey {
            target: target.to_bits(),
            indent: indent.to_bits(),
            hyphen: self.hyphen.to_bits(),
            word_space: self.word_space.to_bits(),
            every_hyphen: self.every_hyphen,
            phrase_lines: self.phrase_lines,
            last_line: opts.last_line,
        };
        let mut table = if cache.once {
            // No next layout will read this table. Stream candidates straight into best.
            BreakTable {
                fits: self.fits(),
                ..BreakTable::empty()
            }
        } else {
            let mut table = cache.take(&key);
            table.refit(self, key);
            table
        };
        let ranges = self.break_lines(&mut table, indented, indent, target, opts);

        let size = self.lyric_size;
        let mut lines: Vec<PlacedLine> = Vec::new();
        let mut y = 0.0f32;
        let kept = if opts.max_lines == 0 {
            ranges.len()
        } else {
            opts.max_lines.min(ranges.len())
        };
        // Lines past `kept` that the initial spans are placed too, so it is sized as in the
        // whole score, then dropped.
        let placed = kept.max(indented).min(ranges.len());
        let mut rights = Vec::with_capacity(placed);
        let mut prev_baseline: Option<f32> = None;
        let mut opening = None;
        // A line set from the same segments as one of the last layout's, under the same
        // conditions, is set the same: only how far down the page it goes is worked out again.
        let old_shapes = std::mem::take(&mut cache.shapes);
        let mut shapes = Shapes::default();
        for (li, &(first, last)) in ranges.iter().take(placed).enumerate() {
            let line_indent = if li < indented { indent } else { 0.0 };
            let (clef, start) = self.line_start(first);
            let ragged = self.ragged(last, opts);
            let custos = if last + 1 < n { self.custos_for(last) } else { None };
            let set = LineSet {
                first,
                last,
                indent: line_indent,
                target: target - line_indent,
                ragged,
                clef: clef.as_ref(),
                start,
                custos,
            };
            let shape = if cache.once {
                Arc::new(self.shape(&table.fits, &set))
            } else {
                let key = self.shape_key(&set);
                let shape = match old_shapes.get(&key) {
                    Some(shape) => Arc::clone(shape),
                    None => Arc::new(self.shape(&table.fits, &set)),
                };
                shapes.insert(key, Arc::clone(&shape));
                shape
            };
            let has_lyrics = shape.has_lyrics;
            let staffless = shape.staffless;
            let ink_bottom = shape.ink_bottom;
            let mut ink_top = shape.ink_top;
            // The annotations sit over the initial and any accent on it: above the first
            // staff, where the capital's top is its top line, or, over a smaller capital
            // standing on the lyrics, as high as its top can be (a lower baseline lowers it).
            if li == 0
                && let Some(init) = &self.initial
            {
                if init.lines == 1 {
                    opening = Some(self.one_staff_initial(init, last, shape.clear, column));
                }
                let above = opening.map_or(init.above, |cap| cap.above);
                ink_top = ink_top.min(-HALF_STAFF - above);
                if !init.annotations.is_empty() {
                    let lines = init.annotations.len() as f32;
                    let cap_top = if init.lowered() {
                        (HALF_STAFF + self.text_drop()).max(shape.clear) - opening.map_or(init.size, |cap| cap.size) * CAP_HEIGHT
                    } else {
                        -HALF_STAFF
                    };
                    ink_top =
                        ink_top.min(cap_top - above - ANNOTATION_GAP - init.annotation_ascent - (lines - 1.0) * init.annotation_size * 1.1);
                }
            }
            let mut top = y;
            let mut staff = top + (-ink_top) + 0.5;
            let mut baseline = if staffless {
                staff = top;
                top + TEXT_LINE_GAP + shape.tops
            } else if has_lyrics {
                (staff + HALF_STAFF + self.text_drop()).max(staff + shape.clear)
            } else {
                staff + ink_bottom + 0.4
            };
            // Lines of lyrics are as far apart as GregorioTeX's baselines, or farther if the
            // notes need the room.
            if has_lyrics
                && !staffless
                && let Some(prev) = prev_baseline
                && baseline < prev + BASELINE_PITCH
            {
                let shift = prev + BASELINE_PITCH - baseline;
                top += shift;
                staff += shift;
                baseline += shift;
            }
            // The first line past the initial's column must clear its tail, including
            // when a capital spanning several staves has a correspondingly longer tail.
            if li == indented
                && let Some(init) = &self.initial
                && let Some((cap, _)) = self.place_initial(&lines, column, opening)
            {
                let reach = init.before + column + INITIAL_GAP;
                let clef_ink = clef.as_ref().map(|c| clef_pieces(c, 0.0).0).unwrap_or_default();
                let seg_ink = line_segments(&self.segments[first..=last])
                    .zip(&shape.xs)
                    .flat_map(|((_, pieces), &x)| pieces.map(move |p| p.shifted(x)));
                let annotations = self.segments[first..=last].iter().zip(&shape.xs).filter_map(|(s, &x)| {
                    let alt = s.alt.as_ref()?;
                    (x + alt.ink_left < reach).then_some(shape.alt_baseline - alt.ascent)
                });
                let under = clef_ink
                    .into_iter()
                    .chain(seg_ink)
                    .filter(|p| p.ink_box()[0] < reach)
                    .map(|p| p.ink_box()[1])
                    .chain(annotations)
                    .fold(if staffless { TEXT_LINE_GAP } else { -HALF_STAFF - STEM / 2.0 }, f32::min);
                let tail = cap.baseline + init.depth_em * cap.size + INITIAL_TAIL_GAP;
                let shift = tail - (staff + under);
                if shift > 0.0 {
                    top += shift;
                    staff += shift;
                    baseline += shift;
                }
            }
            prev_baseline = has_lyrics.then_some(baseline);
            let bottom = if has_lyrics {
                (baseline + self.descent * size).max(staff + ink_bottom + 0.5)
            } else {
                baseline + 0.5
            };
            rights.push(shape.right);
            lines.push(PlacedLine {
                first,
                last,
                clef,
                top,
                staff,
                baseline,
                bottom,
                shape,
            });
            y = bottom + LINE_GAP;
        }
        cache.shapes = shapes;
        let mut height = lines.get(kept.wrapping_sub(1)).map_or(0.0, |l| l.bottom);
        // The capital runs from the first staff's top line to the bottom line of the last
        // staff it spans, narrowed if need be to fit the column the breaker left for it.
        let initial = self.place_initial(&lines, column, opening).map(|(initial, bottom)| {
            height = height.max(bottom);
            initial
        });
        lines.truncate(kept);
        // A line too wide for the column widens the layout, and every staff with it. Lines left
        // out of a preview count too, so its staves are drawn as in the whole score.
        for &(first, last) in ranges.iter().skip(placed) {
            let start = self.start_x(first);
            let trial = self.trial(&table.fits, first, last, start);
            let natural = if trial.natural > target {
                target.max(trial.shrunk)
            } else {
                trial.natural
            };
            let ragged = self.ragged(last, opts);
            rights.push(if ragged { natural } else { target.max(natural) });
        }
        if !cache.once {
            cache.put(table);
        }
        let max_width = rights.iter().fold(0.0f32, |a, &b| a.max(b));
        Layout::new(Arc::clone(self), lines, initial, target.max(max_width), height, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApproxMeasure, Initial, StyleOptions, parse};

    #[test]
    fn staff_top_tracks_the_drawn_staff() {
        use crate::{Chant, Ink, Item};
        assert_eq!(Chant::new("").layout(400.0).first_staff_top(), None);
        for pitch in ['g', 'k', 'l', 'm'] {
            let chant = Chant::new(&format!("(c4) Ky({pitch})ri(h)e(g) (::z) Amen()"));
            let mut layout = chant.layout_with(400.0, &LayoutOptions::default().with_scale(7.5));
            let display = layout.display();
            let top = layout.first_staff_top().unwrap();
            let drawn = display
                .items
                .iter()
                .find_map(|item| match item {
                    Item::Rect {
                        role: Ink::Staff, y, h, ..
                    } => Some(y + h / 2.0),
                    _ => None,
                })
                .unwrap();
            assert!((top - drawn).abs() < 1e-4);
            assert_eq!(display.lines[0].staff_top, Some(top));
            assert_eq!(display.lines[1].staff_top, None);
            assert_eq!(layout.timeline().lines, display.lines);
            assert_eq!(layout.source_map().lines, display.lines);
            // A page containing only the final rubric has no staff.
            layout.lines = Lines::new(layout.lines[1..].to_vec());
            assert_eq!(layout.first_staff_top(), None);
        }
    }

    #[test]
    fn the_breakers_closings_match_each_lines_own() {
        let src = "(c4) Al(g)le(h)lu(ij)ia.(h) (,) Al(g)le(h) (;) lu(gh) (::) ia(hi) e(j)ius(j) (z) cu(g)-(h)jus(i) <i>a(g)men()";
        let eng = parse(src).score.engrave(&ApproxMeasure, &StyleOptions::default());
        let all = eng.closings();
        for (k, c) in all.iter().enumerate() {
            assert_eq!(*c, eng.closing(k), "segment {k}");
        }
        assert!(all.iter().any(|c| c.word_goes_on) && all.iter().any(|c| c.custos.is_some()));
    }

    #[test]
    fn the_first_note_keeps_gregorios_distance_from_the_clef() {
        let style = StyleOptions::default().with_initial(Initial::None);
        let eng = parse("(c4) a(g) b(h)").score.engrave(&ApproxMeasure, &style);
        let (clef, start) = eng.line_start(0);
        let (_, clef_right) = clef_pieces(&clef.unwrap(), 0.0);
        assert!((start - clef_right - 1.5).abs() < 1e-6);
        // The first note's ink starts there.
        let x = eng.trial(&eng.fits(), 0, 0, start).xs[0];
        let (left, _) = eng.segments[0].ink.unwrap();
        assert!((x + left - start).abs() < 1e-6);
    }

    #[test]
    fn italic_annotation_overhang_clears_the_initial_tail() {
        let score = parse("(c4) Qui(g) (z) al(g)le(g)lu(g)ia(g) <alt><i>f</i></alt>b(g)").score;
        let layout = |margin| {
            score
                .engrave(&ApproxMeasure, &StyleOptions::default().with_initial_margin(margin))
                .layout(600.0)
        };
        // Move the initial until only the overhang of the italic f reaches under its tail.
        let base = layout(0.0);
        let alt = base.eng.segments.last().unwrap().alt.as_ref().unwrap();
        let margin = base.lines[1].xs.last().unwrap() + (alt.left + alt.ink_left) / 2.0 - base.lines[0].indent;
        assert!(margin > 0.0 && alt.ink_left < alt.left);
        let placed = layout(margin);
        let cap = placed.initial.as_ref().unwrap();
        let tail = cap.baseline + placed.eng.initial.as_ref().unwrap().depth_em * cap.size;
        let line = &placed.lines[1];
        assert!(line.staff + line.alt_baseline - alt.ascent >= tail + INITIAL_TAIL_GAP - 1e-5);
    }

    #[test]
    fn a_lyric_alone_before_a_clef_change_leaves_the_opening_clef_clear() {
        let style = StyleOptions::default().with_initial(Initial::None);
        let eng = parse("(c4) Alleluia(g) <nlba>*() (c3) b(f)</nlba>")
            .score
            .engrave(&ApproxMeasure, &style);
        assert!(eng.segments[1].ink.is_none() && eng.segments[2].clef_custos.is_some());
        let layout = eng.layout(88.0);
        let line = &layout.lines[1];
        assert_eq!((line.first, line.last), (1, 3));
        let list = layout.display();
        let mut right = 0.0;
        let mut clefs = 0;
        for item in &list.items {
            if let crate::Item::Glyph {
                glyph, x, y, scale, role, ..
            } = item
                && *y >= list.lines[1].top
            {
                assert_ne!(*role, Ink::Custos);
                let (l, _, r, _) = crate::glyphs::GlyphId::from_id(*glyph).unwrap().ink();
                let unit = scale * crate::glyphs::UNITS_PER_SPACE;
                assert!(x + l * unit >= right);
                if *role == Ink::Clef {
                    right = x + r * unit;
                    clefs += 1;
                }
            }
        }
        assert_eq!(clefs, 2);
    }

    #[test]
    fn a_bar_is_spaced_as_gregoriotex_spaces_it() {
        // GregorioTeX sets a bar's syllable 0.2323 cm from the notes either side, whether or
        // not it carries text, and a virgula, minimis or quarter bar with none 0.2 cm; its
        // gaps shrink by `bar@rubber`.
        let style = StyleOptions::default().with_initial(Initial::None);
        for (src, gap) in [
            ("(c4) a(ghg) (;) b(ghg)", BAR_GAP),
            ("(c4) a(ghg) (::) b(ghg)", BAR_GAP),
            ("(c4) a(ghg) (,) b(ghg)", LIGHT_BAR_GAP),
            ("(c4) a(ghg) (`) b(ghg)", LIGHT_BAR_GAP),
            ("(c4) a(ghg) (^) b(ghg)", LIGHT_BAR_GAP),
            ("(c4) a(ghg) *(,) b(ghg)", BAR_GAP),
            ("(c4) a(ghg) *(;) b(ghg)", BAR_GAP),
            ("(c4) a(ghg) <sp>V/</sp>.(::) b(ghg)", BAR_GAP),
        ] {
            let eng = parse(src).score.engrave(&ApproxMeasure, &style);
            assert_eq!(eng.segments.len(), 3, "{src}");
            let t = eng.trial(&eng.fits(), 0, 2, 0.0);
            let ink = |i: usize| {
                let (l, r) = eng.segments[i].ink.unwrap();
                (t.xs[i] + l, t.xs[i] + r)
            };
            assert!((ink(1).0 - ink(0).1 - gap).abs() < 1e-4, "{src}");
            // After the bar, the texts may hold the next syllable further off.
            assert!(ink(2).0 - ink(1).1 >= gap - 1e-4, "{src}");
            assert!(t.shrinks[1..].iter().all(|&s| s <= BAR_SHRINK), "{src}");
        }
        // Between notes, the gaps either side of a bar give a little.
        let eng = parse("(c4) a(ghg) (;) b(ghg)").score.engrave(&ApproxMeasure, &style);
        assert_eq!(eng.trial(&eng.fits(), 0, 2, 0.0).shrinks[1..], [BAR_SHRINK, BAR_SHRINK]);
    }

    #[test]
    fn texts_either_side_of_a_bar_keep_their_word_space() {
        // Where the texts hold the syllables apart, shrinking the line brings the notes nearer
        // the bar only as far as the texts allow, the bar's own text or none.
        let style = StyleOptions::default().with_initial(Initial::None);
        for src in [
            "(c4) Allelúia(g) (;) Benedíctus(g) (::)",
            "(c4) Allelúia(g) (,) Benedíctus(g) (::)",
            "(c4) Allelúia(g) <sp>V/</sp>.(:) Benedíctus(g) (::)",
            "(c4) a(ghgh) Allelúia(g) (;) b(ghgh) (::)",
        ] {
            let eng = parse(src).score.engrave(&ApproxMeasure, &style);
            let n = eng.segments.len();
            let t = eng.trial(&eng.fits(), 0, n - 1, 0.0);
            let mut prev: Option<(f32, f32)> = None;
            for (i, seg) in eng.segments.iter().enumerate() {
                if let Some(l) = &seg.lyric {
                    if let Some((right, shrunk)) = prev {
                        let gap = t.xs[i] + l.left - right;
                        let gone: f32 = t.shrinks[..=i].iter().sum::<f32>() - shrunk;
                        assert!(gap - gone >= eng.word_space - 1e-4, "{src}: {gap} less {gone}");
                    }
                    prev = Some((t.xs[i] + l.left + l.width, t.shrinks[..=i].iter().sum()));
                }
            }
        }
    }

    #[test]
    fn a_hyphen_goes_only_where_placing_left_room_for_it() {
        // Syllables whose texts are a hair apart, within HYPHEN_MIN_GAP, touch: placing them
        // leaves no room for a hyphen, and justifying them by sums that round differently
        // mustn't then draw one over the next text.
        let style = StyleOptions::default().with_initial(Initial::None);
        let src = format!("(c4) {} (::)", ["Mag(ghg)da(g) le(g)na(h)"; 8].join(" "));
        let base = parse(&src).score.engrave(&ApproxMeasure, &style);
        let n = base.segments.len();
        let natural = base.trial(&base.fits(), 0, n - 1, 0.0);
        let opts = LayoutOptions::default().with_last_line(LastLine::Justified);
        let mut steps = 0;
        for k in 1..n {
            let Some(t) = base.segments[k].lyric.as_ref().filter(|t| t.runs[0].text == "da") else {
                continue;
            };
            let prev = base.segments[..k]
                .iter()
                .zip(&natural.xs)
                .rev()
                .find_map(|(s, x)| s.lyric.as_ref().map(|p| x + p.left + p.width))
                .unwrap();
            let gap = natural.xs[k] + t.left - prev;
            for j in 0..8 {
                let mut eng = (*base).clone();
                // A gap just under or at the threshold, in steps finer than f32's rounding.
                eng.segments[k].body_mut().lyric.as_mut().unwrap().left += HYPHEN_MIN_GAP * (1.0 - j as f32 * 1.0e-4) - gap;
                let eng = Arc::new(eng);
                for width in (60..400).step_by(5) {
                    let layout = eng.layout_with(width as f32, &opts);
                    for line in &layout.lines {
                        let lefts: Vec<f32> = (line.first..=line.last)
                            .filter_map(|i| eng.segments[i].lyric.as_ref().map(|t| line.xs[i - line.first] + t.left))
                            .collect();
                        for h in &line.hyphens {
                            steps += 1;
                            // The text after it: the first to start past the one before it ends.
                            let next = lefts
                                .iter()
                                .copied()
                                .filter(|l| *l > h - eng.hyphen / 2.0 - 1e-3)
                                .fold(f32::INFINITY, f32::min);
                            assert!(next >= h + eng.hyphen / 2.0 - 1e-4, "{width} {j}: {h} {next}");
                        }
                    }
                }
            }
        }
        assert!(steps > 0);
    }

    #[test]
    fn breaks_prefer_bars_then_words() {
        let style = StyleOptions {
            initial: Initial::None,
            ..StyleOptions::default()
        };
        let eng = parse("(c4) Dó(g)mi(h)ne(g) (;) Lord(g) <sp>V/</sp>.(:) Ple(g)ni(h) (::)")
            .score
            .engrave(&ApproxMeasure, &style);
        let opts = LayoutOptions::default();
        let cost = |text: &str| {
            let k = eng
                .segments
                .iter()
                .rposition(|s| s.lyric.as_ref().is_some_and(|t| t.runs[0].text == text))
                .unwrap();
            eng.line_end(k, &opts).1
        };
        assert_eq!(cost("Dó"), 0.0);
        assert_eq!(cost("ne"), WORD_END_DEMERITS);
        assert_eq!(eng.line_end(3, &opts).1, AFTER_BAR_DEMERITS);
        // A versicle sign under a bar leads into its verse: a line ending after it would
        // leave it behind.
        assert_eq!(cost("℣"), BAR_SIDE_DEMERITS);
    }

    /// How often lines break inside a word, and how far justified lines stretch, over the
    /// reference scores at five widths: (mid-word breaks, breaks, mean stretch of a word gap,
    /// lines stretched more than a staff space a gap), counting the breaks the breaker chose.
    /// None outside the repository, as in the published crate, which leaves the scores out.
    #[cfg(any(feature = "font-google", feature = "font-garamond12"))]
    fn break_stats() -> Option<(usize, usize, f32, usize)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        // A published crate has no tests/ folder; in the repo, every folder must be there.
        if !dir.join("tests").is_dir() {
            return None;
        }
        let dirs = ["tests/golden", "tests/corpus", "../../examples/compline"].map(|d| dir.join(d));
        let mut paths: Vec<_> = dirs
            .iter()
            .flat_map(|d| std::fs::read_dir(d).expect("reference scores"))
            .map(|e| e.expect("entry").path())
            .filter(|p| p.extension().is_some_and(|e| e == "gabc"))
            .collect();
        paths.sort();
        let (mut mid, mut breaks, mut stretch, mut loose) = (0, 0, 0.0f32, 0);
        for p in paths {
            let src = std::fs::read_to_string(&p).expect("score");
            let eng = parse(&src)
                .score
                .engrave(crate::LyricFont::Google.metrics(), &StyleOptions::default());
            for width in [360.0, 500.0, 640.0, 800.0, 1000.0] {
                let layout = eng.layout_with(width, &LayoutOptions::default());
                let (_, justified) = layout.lines.split_last().expect("a line");
                // A line before a break the score asks for was not the breaker's choice.
                let chosen = justified
                    .iter()
                    .filter(|l| !matches!(eng.segments[l.last].after, Break::Forced { .. }));
                for line in chosen {
                    breaks += 1;
                    mid += usize::from(line.hyphen.is_some());
                    stretch += line.stretch;
                    loose += usize::from(line.stretch > 1.0);
                }
            }
        }
        Some((mid, breaks, stretch / breaks as f32, loose))
    }

    #[test]
    #[cfg(any(feature = "font-google", feature = "font-garamond12"))]
    fn lines_break_between_words_where_that_costs_little() {
        // GregorioTeX breaks about a quarter of its lines inside a word across GregoBase. Over
        // the reference scores at five widths (140 breaks), this breaker cuts 33% of them
        // inside a word, its word gaps stretch 0.24 staff spaces on average, and 1% stretch
        // more than a staff space. Keeping each bar at the end of its line, as GregorioTeX
        // does, costs a few: a line that ought not end before a bar sometimes ends inside the
        // word before it (31% otherwise). One blind to words cuts 43% inside one; one that
        // holds out for words and bars at any cost (TeX's weights) cuts 8%, stretches 0.52 and
        // leaves 15% of its lines loose.
        let Some((mid, breaks, stretch, loose)) = break_stats() else {
            return;
        };
        assert!(breaks > 100, "{breaks} breaks");
        let mid = mid as f32 / breaks as f32;
        let loose = loose as f32 / breaks as f32;
        assert!((0.15..0.35).contains(&mid), "{mid} of breaks inside a word");
        assert!(stretch < 0.35, "word gaps stretch {stretch} on average");
        assert!(loose <= 0.05, "{loose} of lines stretch more than a staff space a gap");
    }

    #[test]
    fn the_cache_compares_what_a_break_costs() {
        // A break after the syllable with no text `(hg)` ends a word or not as the next one,
        // also with no text, starts one; nothing else the breaker reads of `(hg)` tells.
        let style = StyleOptions {
            initial: Initial::None,
            ..StyleOptions::default()
        };
        let fits = |src: &str| parse(src).score.engrave(&ApproxMeasure, &style).fits();
        let (apart, joined) = (fits("(c4) a(g) (hg) (fg) c(g) (::)"), fits("(c4) a(g) (hg)(fg) c(g) (::)"));
        assert_eq!(apart.len(), joined.len());
        let k = 1;
        assert_eq!((apart[k].cost(), joined[k].cost()), (WORD_END_DEMERITS, 0.0));
        assert!(apart[k] != joined[k]);
        // The cost is all that tells them apart.
        let same_cost = Fit {
            cost: apart[k].cost,
            ..joined[k]
        };
        assert!(apart[k] == same_cost);
    }

    #[test]
    fn a_stuck_line_takes_the_break_it_ends_at() {
        // A line stuck behind forbidden breaks ends before the segment that overflowed, so its
        // cost and raggedness are those of the segment it ends after, not the overflowing one.
        let style = StyleOptions::default().with_initial(Initial::None);
        let mut eng = Arc::unwrap_or_clone(parse("(c4) a(g) b(h) c(g)").score.engrave(&ApproxMeasure, &style));
        let opts = LayoutOptions::default();
        let n = eng.segments.len();
        eng.segments[n - 3].after = Break::Forbidden;
        eng.segments[n - 2].after = Break::InMelisma;
        let eng = Arc::new(eng);
        assert_eq!(eng.line_end(n - 3, &opts), (false, 0.0));
        assert_eq!(eng.line_end(n - 2, &opts), (false, MELISMA_DEMERITS));
        assert_eq!(eng.line_end(n - 1, &opts), (true, WORD_END_DEMERITS));
        // Laid out narrower than the first two syllables, the line is stuck at `b` and ends
        // after `a`; the breaker still sets every syllable.
        let layout = eng.layout_with(1.0, &opts);
        assert_eq!(layout.lines.last().map(|l| l.last), Some(n - 1));
    }

    /// The lines of `eng` at `width` that start with a bar, by their first segment: a bar
    /// whose text doesn't lead, after no break the score writes.
    fn bar_led(eng: &Arc<Engraving>, width: f32) -> Vec<usize> {
        let layout = eng.layout_with(width, &LayoutOptions::default());
        let first = eng.bar_first();
        layout
            .lines
            .windows(2)
            .filter(|w| first[w[1].first] && !matches!(eng.segments[w[0].last].after, Break::Forced { .. }))
            .map(|w| w[1].first)
            .collect()
    }

    #[test]
    fn a_line_starts_with_a_bar_only_when_nothing_else_will_do() {
        // Every kind of bar, bars with text that doesn't lead, a bar after a custos or an
        // empty syllable, two bars together, a bar inside a melisma, and a clef change
        // behind a bar: none starts a line at any width that holds a few syllables. Narrower,
        // a line of one syllable can't fill the width, so the next may start with a bar.
        let style = StyleOptions::default().with_initial(Initial::None);
        let scores = [
            "(c4) Ad(g) te(h) le(g)vá(hi)vi(h) (,) á(g)ni(h)mam(g) me(h)am,(g) (;) De(gh)us(g) me(h)us,(g) (:) in(g) te(h) con(g)fí(h)do(g) (::)",
            "(c4) Di(h)xit(h) Dó(h)mi(h)nus(h) †(:) Dó(h)mi(g)no(h) me(h)o(g) ij.(,) se(g)de(h) a(g) dex(h)tris(g) me(h)is.(g) (::)",
            "(c4) a(g) b(h) (f+) (;) c(g) d(h) () (:) e(g) f(h) (z0,c3) g(g) h(h) (::)",
            "(c4) a(g) b(h) (;) (:) c(g) d(h) (,)(;) e(g) f(h) (::)",
            "(c4) a(ghgfghgfghgf/ ,ghgfghgfghgf) b(g) c(h) d(ghgfghgfghgf,ghgfghgfghgf) e(g) (::)",
            "(c4) a(g) b(h) c(g) (:?) d(h) e(g) (;1) f(h) (`) g(g) (^) h(h) (::)",
        ];
        for src in scores {
            let eng = parse(src).score.engrave(&ApproxMeasure, &style);
            assert!(eng.segments.iter().any(|s| s.starts_with_bar), "{src}");
            for width in (170..1200).step_by(3) {
                assert_eq!(bar_led(&eng, width as f32), [0usize; 0], "{src} at {width}");
            }
        }
    }

    #[test]
    fn a_break_before_a_bar_costs_ten_lines() {
        // Ending a line before a bar starts the next with it: dearer than ten more lines, so
        // a line ends after the bar, or earlier, unless that leaves one far too loose.
        let style = StyleOptions::default().with_initial(Initial::None);
        let eng = parse("(c4) a(g) b(h) c(g) (;) d(h) e(g)").score.engrave(&ApproxMeasure, &style);
        let fits = eng.fits();
        let bar = eng.segments.iter().position(|s| s.starts_with_bar).unwrap();
        assert_eq!(fits[bar - 1].cost(), BAR_SIDE_DEMERITS + WORD_END_DEMERITS);
        assert_eq!(fits[bar].cost(), AFTER_BAR_DEMERITS);
        // Wherever the line holding `c` has room for a few syllables, it holds the bar too.
        for width in (100..400).step_by(2) {
            let layout = eng.layout_with(width as f32, &LayoutOptions::default());
            let line = layout.lines.iter().find(|l| (l.first..=l.last).contains(&(bar - 1))).unwrap();
            assert!(line.last >= bar, "at {width}");
        }
        // Past an empty syllable or a lone custos to the bar, and inside a melisma.
        for src in ["(c4) a(g) () (;) b(g)", "(c4) a(g) (f+) (;) b(g)"] {
            let eng = parse(src).score.engrave(&ApproxMeasure, &style);
            assert_eq!(eng.fits()[0].cost(), BAR_SIDE_DEMERITS + WORD_END_DEMERITS, "{src}");
        }
        let eng = parse("(c4) a(ghgfghgfghgf/ ,ghgfghgfghgf) b(g)")
            .score
            .engrave(&ApproxMeasure, &style);
        assert_eq!(eng.segments[0].after, Break::InMelisma);
        assert_eq!(eng.fits()[0].cost(), BAR_SIDE_DEMERITS + MELISMA_DEMERITS);
    }

    #[test]
    fn a_bar_whose_text_leads_may_start_a_line() {
        // A ℣ before its verse, a verse number and a rubric lead into what follows: a line may
        // start with them, and a line that ends after them costs what one that starts with
        // another bar does. Text that closes what came before doesn't lead, nor does the `*`
        // that ends an intonation or a mediant.
        let style = StyleOptions::default().with_initial(Initial::None);
        let cost = |text: &str| {
            let eng = parse(&format!("(c4) a(g) {text}(::) b(h) c(g)"))
                .score
                .engrave(&ApproxMeasure, &style);
            let fits = eng.fits();
            (fits[0].cost(), fits[1].cost())
        };
        for text in [
            "<sp>V/</sp>.",
            "<sp>R/</sp>.",
            "<sp>A/</sp>.",
            "2.",
            "<b>12</b>3.",
            "A<i>nt.</i>",
            "<i>Ps.</i>",
            "<i>T. P.</i>",
            "Ant.",
        ] {
            assert_eq!(cost(text), (WORD_END_DEMERITS, BAR_SIDE_DEMERITS), "{text}");
        }
        for text in ["", "*", "<v>\\greheightstar</v>", "<i>ij.</i>", "†", "bis"] {
            assert_eq!(cost(text), (BAR_SIDE_DEMERITS + WORD_END_DEMERITS, AFTER_BAR_DEMERITS), "{text}");
        }
        // Where the verse goes to the next line, the ℣ goes with it, except where that
        // stretches the line before it more than three staff spaces a gap (132 to 140 here).
        let eng = parse("(c4) Can(g)tá(h)te(g) mus.(g) <sp>V/</sp>.(::) Vir(g)go(h) De(g)i(h) (::)")
            .score
            .engrave(&ApproxMeasure, &style);
        let versicle = eng.segments.iter().position(|s| s.starts_with_bar).unwrap();
        let (mut starts, mut ends) = (0, Vec::new());
        for width in (100..400).step_by(2) {
            let layout = eng.layout_with(width as f32, &LayoutOptions::default());
            starts += layout.lines.iter().filter(|l| l.first == versicle).count();
            if layout.lines.iter().any(|l| l.last == versicle) {
                ends.push(width);
            }
        }
        assert!(starts > 0);
        assert_eq!(ends, [132, 134, 136, 138, 140]);
    }

    #[test]
    fn phrase_lines_toggled_after_leading_monosyllables_match_a_fresh_chant() {
        use crate::{Chant, ChantOptions};
        let src = "(c4) O(g) sing(h) to(g) the(h) Lord(g) a(h) new(g) song(h) (;) sing(g) to(h) the(g) Lord(h) (::)";
        for width in [100.0, 200.0, 300.0] {
            let mut live = Chant::new(src);
            let plain = live.layout(width).display();
            let phrase = ChantOptions::default().with_phrase_lines(true);
            live.set_options(phrase.clone());
            let fresh = Chant::with_options(src, phrase);
            assert_eq!(live.layout(width).display(), fresh.layout(width).display(), "width {width}");
            live.set_options(ChantOptions::default());
            assert_eq!(live.layout(width).display(), plain);
        }
    }

    #[test]
    fn cached_lines_recheck_clearance_when_only_lyric_drop_changes() {
        let style = StyleOptions::default().with_initial(Initial::None);
        let mut eng = parse("(c4) A(d)").score.engrave(&ApproxMeasure, &style);
        let mut cache = LayoutCache::default();
        let opts = LayoutOptions::default();
        eng.layout_cached(400.0, &opts, &mut cache);
        Arc::make_mut(&mut eng).lyric_drop = 0.0;
        assert_eq!(eng.layout_cached(400.0, &opts, &mut cache).display(), eng.layout(400.0).display());
    }

    #[test]
    fn ledger_bridges_stop_at_the_edges_of_ictus_and_accidentals() {
        let mut eng = parse("(c4) a(l)").score.engrave(&ApproxMeasure, &StyleOptions::default());
        let rect = |role, x, y, w| Piece {
            mark: Mark::Rect { x, y, w, h: STAFF_LINE },
            role,
            note: None,
            through: None,
        };
        // A quarter-space gap. The obstacle overlaps its left edge but its center is outside.
        for role in [Ink::Ictus, Ink::Accidental] {
            for (y, bridges) in [(-5.0, 0), (-5.0 + STAFF_LINE, 1)] {
                Arc::make_mut(&mut eng).segments[0].body_mut().pieces = vec![
                    rect(Ink::Ledger, 0.0, -5.0, 1.0),
                    rect(Ink::Ledger, 1.25, -5.0, 1.0),
                    rect(role, 0.8, y, 0.3),
                ];
                assert_eq!(eng.ledger_bridges(0, 0, &[0.0]).len(), bridges);
            }
        }
    }

    #[test]
    fn phrase_lines_end_each_line_at_a_phrase_with_a_short_staff() {
        let src = "(c4) Al(g)le(h)lu(g) (;) prai(g)ses(h) ring(g) (:) a(g)men(h) (::)";
        let lines = |phrase: bool| {
            let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(phrase);
            let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
            let layout = eng.layout_with(800.0, &LayoutOptions::default());
            let lines: Vec<_> = layout.lines.iter().map(|l| (l.last, l.staff_end)).collect();
            (eng, lines)
        };
        assert_eq!(lines(false).1.len(), 1);
        let (eng, phrased) = lines(true);
        assert_eq!(phrased.len(), 3);
        for &(last, staff_end) in &phrased {
            assert!(eng.segments[last].is_bar(), "a line ends at its phrase's bar");
            let end = staff_end.expect("a ragged phrase line's staff ends at its ink");
            assert!(end * 6.0 < 400.0, "{end}");
        }
    }

    #[test]
    fn a_phrase_too_long_for_its_line_runs_on_at_a_words_end() {
        let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(true);
        let src = "(c4) Ex(g)ul(h)tant(g) prai(h)ses(g) ring(h) and(g) ev(h)er(g)more(h) re(g)joice(h) (;) a(g)men(h) (::)";
        let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
        let layout = eng.layout_with(150.0, &LayoutOptions::default());
        assert!(layout.lines.len() > 2);
        for l in layout.lines.iter() {
            let next = eng.segments.get(l.last + 1);
            assert!(next.is_none_or(|s| s.word_start), "line ending at {} splits a word", l.last);
        }
    }

    #[test]
    fn a_phrase_a_little_too_long_for_its_line_is_parted_evenly() {
        let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(true);
        let src = "(c4) Let(g) all(h) the(g) earth(h) with(g) joy(h) re(g)ply(h) and(g) sing(h) (;) a(g)men(h) (::)";
        let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
        let whole = eng.layout_with(2000.0, &LayoutOptions::default());
        // On so wide a column the line stretches as far as a phrase line may: its natural
        // width is the rest.
        let width = whole.lines[0].staff_end.expect("a phrase line's staff ends at its ink") / (1.0 + PHRASE_STRETCH);
        // Staff ends are in staff spaces, the column in units of the default scale, six to a space.
        let layout = eng.layout_with(width * 6.0 * 0.9, &LayoutOptions::default());
        assert_eq!(layout.lines.len(), 3, "the phrase on two lines, then the amen");
        let (a, b) = (layout.lines[0].staff_end.unwrap(), layout.lines[1].staff_end.unwrap());
        assert!(
            a / b < 1.6 && b / a < 1.6,
            "{a} against {b}: a word or two left on a line of their own"
        );
    }

    #[test]
    fn a_scores_last_phrase_is_parted_evenly_too() {
        let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(true);
        let src = "(c4) Let(g) all(h) the(g) earth(h) with(g) joy(h) re(g)ply(h) and(g) sing(h) (::)";
        let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
        let whole = eng.layout_with(2000.0, &LayoutOptions::default());
        let width = whole.lines[0].staff_end.expect("a phrase line's staff ends at its ink") / (1.0 + PHRASE_STRETCH);
        let layout = eng.layout_with(width * 6.0 * 0.9, &LayoutOptions::default());
        assert_eq!(layout.lines.len(), 2);
        let (a, b) = (layout.lines[0].staff_end.unwrap(), layout.lines[1].staff_end.unwrap());
        assert!(a / b < 1.6 && b / a < 1.6, "{a} against {b}: a word or two left on the last line");
    }

    #[test]
    fn a_phrase_line_stretches_toward_the_edge_by_at_most_a_quarter() {
        let src = "(c4) Al(g)le(h)lu(g)ia(h) (;) a(g)men(h) and(g) a(h)men(g) a(h)gain(g) (::)";
        let lay = |phrase: bool, width: f32| {
            let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(phrase);
            let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
            eng.layout_with(width, &LayoutOptions::default())
        };
        // Natural widths, on a column too narrow for both phrases on one line without phrase
        // lines' stretch: the score as prose sets each line at its ink on a ragged last line.
        let wide = lay(true, 6000.0);
        assert_eq!(wide.lines.len(), 2);
        let ends = |l: &Layout| l.lines.iter().map(|l| l.staff_end.unwrap()).collect::<Vec<_>>();
        let stretched = ends(&wide);
        // On a column a little wider than the longer line's natural width, that line reaches
        // the edge and the shorter one stretches by a quarter, or to the edge if that is less.
        let natural = |s: f32| s / (1.0 + PHRASE_STRETCH);
        let column = natural(stretched[1]) * 1.1;
        let fitted = ends(&lay(true, column * 6.0));
        assert!((fitted[1] - column).abs() < 0.3, "{fitted:?} against a column of {column}");
        assert!(
            (fitted[0] - stretched[0].min(column)).abs() < 0.3,
            "{fitted:?} against {stretched:?}"
        );
        assert!(fitted[0] > natural(stretched[0]) + 0.5, "the short line is stretched too");
    }

    #[test]
    fn resizes_share_fits_without_changing_the_engraving() {
        let score = parse("(c4) Ky(g)ri(h)e(i) (::)").score;
        let eng = score.engrave(&ApproxMeasure, &StyleOptions::default());
        let cold = eng.as_ref().clone();
        let _ = eng.layout(60.0);
        let first = eng.fits();
        let _ = eng.layout(600.0);
        assert!(Arc::ptr_eq(&first, &eng.fits()));
        assert_eq!(*eng, cold);
    }

    #[test]
    fn first_phrase_trials_agree_with_full_breaking() {
        let style = StyleOptions::default().with_phrase_lines(true);
        let opts = LayoutOptions::default();
        for bars in ["(,)", "(,) (,)", "(,) (;)", "(;)", "(;) (,)", "(;) (;)", "(;) (:) (,)"] {
            let src = format!("(c4) O(g) Christ(h) Re(g)deem(h)er(g) of(h) us(g) all,(h) {bars} Pro(g)tect(h) thy(g) ser(h)vants(g) (::)");
            let eng = parse(&src).score.engrave(&ApproxMeasure, &style);
            let init = eng.initial.as_ref().unwrap();
            for width in (180..310).map(|i| i as f32) {
                let column = init.column() * MIN_FIT_COLUMN;
                let narrow = eng.lay_out(width, &opts, Some(-column), &mut LayoutCache::default());
                for ends in [Engraving::phrase_end, Engraving::light_phrase_end] {
                    let fits = eng.first_phrase_fits(width / opts.scale, init.before + column + INITIAL_GAP, &opts, ends);
                    assert_eq!(ends(&eng, narrow.lines[0].last), fits, "{src} {width}");
                }
            }
        }
    }

    #[test]
    fn a_first_phrase_parted_only_by_the_initial_is_kept_whole() {
        let src = "(c4) O(g) Christ(h) Re(g)deem(h)er(g) of(h) us(g) all,(h) (;) Pro(g)tect(h) thy(g) ser(h)vants(g) (::)";
        let style = StyleOptions::default()
            .with_initial_scale(0.5)
            .with_initial_margin(0.0)
            .with_phrase_lines(true);
        let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
        // The first phrase's natural width beside the initial, and so a column it fits only with
        // a narrower initial: wider than the phrase, narrower than the phrase and the initial's column.
        let full = eng.layout_with(6000.0, &LayoutOptions::default());
        let indent = full.lines[0].indent;
        let phrase = (full.lines[0].staff_end.unwrap() - indent) / (1.0 + PHRASE_STRETCH);
        let width = (phrase + indent * 0.7) * 6.0;
        assert!(
            !eng.phrase_end(
                eng.lay_out(width, &LayoutOptions::default(), None, &mut LayoutCache::default())
                    .lines[0]
                    .last
            )
        );
        let layout = eng.layout_with(width, &LayoutOptions::default());
        assert!(
            eng.phrase_end(layout.lines[0].last),
            "the first line ends at the first phrase's bar"
        );
        let placed = layout.initial.unwrap();
        assert!(placed.column < full.initial.unwrap().column, "with a narrower initial");
        // Prose, or a column the phrase can't fit at all, sets as before.
        let prose = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style.clone().with_phrase_lines(false)));
        assert_eq!(
            prose.layout_with(width, &LayoutOptions::default()).initial.unwrap().column,
            full.initial.unwrap().column
        );
    }

    #[test]
    fn a_narrowed_initial_keeps_room_for_its_annotation() {
        let src = "name: t;\nannotation: Hymn VIII;\n%%\n(c4) O(g) Christ(h) Re(g)deem(h)er(g) of(h) us(g) all,(h) (;) Pro(g)tect(h) thy(g) ser(h)vants(g) (::)";
        let style = StyleOptions::default()
            .with_initial_scale(0.5)
            .with_initial_margin(0.0)
            .with_phrase_lines(true);
        let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
        let widest = eng.initial.as_ref().unwrap().annotations.iter().map(|a| a.1).fold(0.0f32, f32::max);
        for width in (150..500).step_by(10) {
            let layout = eng.layout_with(width as f32 * 6.0 / 2.0, &LayoutOptions::default());
            assert!(layout.initial.unwrap().column >= widest - 1e-4, "at {width}");
        }
    }

    #[test]
    fn a_smaller_initials_annotation_stands_just_over_it() {
        let src = "name: t;\nannotation: VIII;\n%%\n(c4) Ma(g)ry(h) we(g) hail(h) thee.(g) (::)";
        let place = |scale: f32| {
            let style = StyleOptions::default().with_initial_scale(scale);
            let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
            let layout = eng.layout_with(1200.0, &LayoutOptions::default());
            let placed = layout.initial.unwrap();
            (placed, layout.lines[0].staff)
        };
        // A full initial's annotation stands over the staff, as before.
        let (full, staff) = place(1.0);
        assert!(full.annotation_baseline < staff - HALF_STAFF, "{full:?}");
        // A half-size one's stands over its own top, below the staff's top line.
        let (half, staff) = place(0.5);
        let cap_top = half.baseline - half.size * CAP_HEIGHT;
        assert!(
            half.annotation_baseline < cap_top && half.annotation_baseline > staff - HALF_STAFF,
            "{half:?} {staff}"
        );
        assert!(cap_top - half.annotation_baseline < ANNOTATION_GAP + 0.5, "close over it");
    }

    #[test]
    fn the_lyrics_may_sit_nearer_their_staff() {
        let src = "(c4) A(g)men(h) (::)";
        let baseline = |drop: f32| {
            let style = StyleOptions::default().with_initial(Initial::None).with_lyric_drop(drop);
            let eng = Arc::new(parse(src).score.engrave(&ApproxMeasure, &style));
            let l = &eng.layout_with(1200.0, &LayoutOptions::default()).lines[0];
            l.baseline - l.staff
        };
        assert!((baseline(3.3) - baseline(2.6) - 0.7).abs() < 1e-4);
        // Values it can't use keep GregorioTeX's.
        assert_eq!(baseline(f32::NAN), baseline(TEXT_DROP));
        assert_eq!(baseline(-1.0), baseline(TEXT_DROP));
    }

    #[test]
    fn a_written_break_before_a_bar_holds() {
        // The score asks for the break: the next line starts with the bar.
        let style = StyleOptions::default().with_initial(Initial::None);
        let eng = parse("(c4) a(g) b(h) (z) (;) c(g)").score.engrave(&ApproxMeasure, &style);
        let layout = eng.layout_with(800.0, &LayoutOptions::default());
        assert_eq!(layout.lines.len(), 2);
        assert!(eng.bar_first()[layout.lines[1].first]);
    }

    #[test]
    fn a_light_bar_parts_only_a_phrase_that_must_wrap() {
        let style = StyleOptions::default().with_initial(Initial::None).with_phrase_lines(true);
        let src = "(c4) O(g) Lord,(h) (,) give(g) us(g) peace(h) in(g) our(h) time.(g) (;) A(g)men.(g) (::)";
        let eng = parse(src).score.engrave(&ApproxMeasure, &style);
        let opts = LayoutOptions::default().with_scale(1.0);
        let wide = eng.layout_with(100.0, &opts);
        assert_eq!(wide.lines.len(), 2);
        assert!(eng.phrase_end(wide.lines[0].last));
        let narrow = eng.layout_with(33.0, &opts);
        assert_eq!(narrow.lines.len(), 3);
        assert!(eng.light_phrase_end(narrow.lines[0].last));
        assert!(eng.phrase_end(narrow.lines[1].last));

        let lead = parse("(c4) Lord(g) <sp>V/</sp>.(,) Give(g) us(h) peace.(g) (::)")
            .score
            .engrave(&ApproxMeasure, &style);
        assert!(lead.segments[1].light_bars);
        assert!(!lead.light_phrase_end(1));
        assert_eq!(lead.break_cost(1), BAR_SIDE_DEMERITS);
    }

    #[cfg(feature = "font-google")]
    #[test]
    fn the_initial_can_narrow_to_the_opening_quarter_bar() {
        let src = "(c4) To(h) thee,(j) be(j)fore(j) the(i) close(h) of(i) day,(i.) (,) Cre(h)a(h)tor(h) of(g) the(h) world,(i) we(h) pray(g.) (;)";
        let style = StyleOptions::default()
            .with_initial_scale(0.5)
            .with_initial_margin(0.0)
            .with_hyphens(crate::Hyphens::EverySyllable)
            .with_phrase_lines(true);
        let eng = parse(src).score.engrave(crate::LyricFont::Google.metrics(), &style);
        let opts = LayoutOptions::default().with_scale(19.0 / 2.45);
        for spaces in 33..=42 {
            let width = spaces as f32 * opts.scale;
            let full = eng.lay_out(width, &opts, None, &mut LayoutCache::default());
            let layout = eng.layout_with(width, &opts);
            assert!(layout.width <= spaces as f32 + 1e-4);
            let initial = layout.initial.unwrap();
            let nominal = full.initial.unwrap();
            if spaces >= 41 {
                assert!(!eng.light_phrase_end(full.lines[0].last));
                assert_eq!(layout.lines.len(), 2);
                assert!(eng.light_phrase_end(layout.lines[0].last));
                assert!(initial.size < nominal.size && initial.column >= nominal.column * MIN_FIT_COLUMN);
            } else {
                // Even the narrowest column cannot fit the opening verse.
                assert_eq!(initial.column, nominal.column);
            }
        }
        assert_eq!(eng.layout_with(100.0 * opts.scale, &opts).lines.len(), 1);
    }

    #[cfg(feature = "font-google")]
    #[test]
    fn a_ragged_antiphon_keeps_a_word_with_its_last_syllables() {
        let src = "(c4) Turn(g) thou,(h) there(i)fore,(j.) (,) O(g) our(h) in(j)ter(i)ces(h)sor,(g.) (;) \
                   those(j) thine(g) eyes(h) of(f) pi(d)ty(e) and(f) lov(g)ing-(f)kind(hg)ness(g.) (,) up(f)on(e) us(d) sin(ed)ners.(c.) (:)";
        let style = StyleOptions::default()
            .with_initial_scale(0.5)
            .with_initial_margin(0.0)
            .with_hyphens(crate::Hyphens::EverySyllable);
        let eng = parse(src).score.engrave(crate::LyricFont::Google.metrics(), &style);
        let opts = LayoutOptions::default().with_scale(19.0 / 2.45);
        for spaces in 33..=42 {
            let layout = eng.layout_with(spaces as f32 * opts.scale, &opts);
            let (last, before) = layout.lines.split_last().unwrap();
            let lyrics = eng.segments[last.first..]
                .iter()
                .filter_map(|s| s.lyric.as_ref())
                .collect::<Vec<_>>();
            assert!(lyrics.len() >= 3, "{spaces}");
            if spaces >= 41 {
                // Previously "sinners" alone at 41 and just "ners" at 42.
                assert_eq!(lyrics[0].runs[0].text, "us");
                assert!(before.last().unwrap().stretch < 0.5);
            }
        }
    }

    #[test]
    fn a_forced_or_single_short_line_has_no_orphan_penalty() {
        let style = StyleOptions::default().with_initial(Initial::None);
        for src in ["(c4) me(g) (::)", "(c4) Lord(g) (z) me(g) (::)", "(c4) Lord(g) me(g) (::)"] {
            let eng = parse(src).score.engrave(&ApproxMeasure, &style);
            let first = eng.segments.len() - 2;
            let mut cost = None;
            eng.line_candidates(first, 42.0, &LayoutOptions::default(), &eng.fits(), &mut |c| {
                cost = Some(c.demerits)
            });
            let ordinary = LINE_PENALTY + 100.0;
            if first == 0 || src.contains("(z)") {
                assert_eq!(cost, Some(ordinary));
            } else {
                assert!(cost.unwrap() > ordinary);
            }
        }
    }

    #[test]
    fn a_written_hyphen_keeps_its_clearance_without_a_second_mark() {
        let style = StyleOptions::default()
            .with_initial(Initial::None)
            .with_hyphens(crate::Hyphens::EverySyllable);
        let opts = LayoutOptions::default().with_scale(1.0);
        for phrase in [true, false] {
            let eng = parse("(c4) Vir(h)gin-(g)born(h) of(g) thee.(h) (::)")
                .score
                .engrave(&ApproxMeasure, &style.clone().with_phrase_lines(phrase));
            for spaces in 33..=42 {
                let layout = eng.layout_with(spaces as f32, &opts);
                let line = &layout.lines[0];
                assert_eq!(line.hyphens.len(), 1);
                let written = eng.segments[1].lyric.as_ref().unwrap();
                assert_eq!(written.runs[0].text, "gin-");
                let right = line.xs[1] + written.ink_right();
                let next = line.xs[2] + eng.segments[2].lyric.as_ref().unwrap().ink_left();
                assert!((next - right - eng.hyphen * HYPHEN_CLEAR).abs() < 1e-4, "{spaces}: {next} {right}");
                assert!(line.hyphens[0] < line.xs[1] + written.ink_left());
            }
        }
    }

    #[test]
    fn only_a_low_note_on_the_first_staff_enlarges_a_lowered_initial() {
        let lowered = StyleOptions::default().with_initial_scale(0.5).with_phrase_lines(true);
        let full = StyleOptions::default().with_phrase_lines(true);
        let opts = LayoutOptions::default().with_scale(1.0);
        let hymn = |style: &StyleOptions, note| {
            parse(&format!("(c4) To(g) thee(h) (;) we(g) sing({note}) (::)"))
                .score
                .engrave(&ApproxMeasure, style)
        };
        let [normal, low] = ['g', 'b'].map(|n| hymn(&lowered, n));
        let opening = parse("(c4) To(g) thee(b) (::)").score.engrave(&ApproxMeasure, &lowered);
        let full_low = hymn(&full, 'b');
        for spaces in 33..=42 {
            let [a, b, c, f] = [&normal, &low, &opening, &full_low].map(|eng| eng.layout_with(spaces as f32, &opts));
            assert_eq!(a.lines.len(), 2);
            assert_eq!(b.lines.len(), 2);
            assert_eq!(a.initial.unwrap().size, b.initial.unwrap().size);
            assert_eq!(a.lines[0].indent, b.lines[0].indent);
            assert_eq!(b.initial.unwrap().baseline, b.lines[0].baseline);
            let cap = c.initial.unwrap();
            assert!(cap.size > a.initial.unwrap().size);
            // A full-height initial (`scale == 1.0`) still runs from the first staff's top line
            // down to line 0's shared lyric baseline.
            let fcap = f.initial.unwrap();
            assert!((fcap.baseline - fcap.size * CAP_HEIGHT - (f.lines[0].staff - HALF_STAFF)).abs() < 1e-4);
        }
        // An accented initial whose opening staff pushes lyrics below the nominal drop (`clear > baseline`)
        // still reserves room for its scaled accent and annotation without clipping at y = 0.
        for scale in [0.5, 1.0] {
            let style = StyleOptions::default().with_initial_scale(scale);
            let eng = parse("annotation: VIII;\n%%\n(c4) É(a_0)le(g)i(h)son.(g) (::)")
                .score
                .engrave(&ApproxMeasure, &style);
            let init = eng.initial.as_ref().unwrap();
            let layout = eng.layout_with(40.0, &opts);
            let cap = layout.initial.unwrap();
            assert!(cap.annotation_baseline >= init.annotation_ascent);
        }
    }

    #[test]
    fn a_flush_narrow_initial_stays_at_the_margin_under_its_annotation() {
        let style = StyleOptions::default()
            .with_initial_scale(0.5)
            .with_initial_margin(0.0)
            .with_phrase_lines(true);
        let eng = parse("annotation: VIII;\n%%\n(c4) In(h) thee,(g) O(h) Lord(g) (;) we(h) trust.(g) (::)")
            .score
            .engrave(&ApproxMeasure, &style);
        let init = eng.initial.as_ref().unwrap();
        let width = init.annotations[0].1;
        assert!(width > init.width);
        for spaces in 33..=42 {
            let layout = eng.layout_with(spaces as f32, &LayoutOptions::default().with_scale(1.0));
            let cap = layout.initial.unwrap();
            assert_eq!(cap.x, 0.0);
            assert!(width <= cap.column && cap.column < layout.lines[0].indent);
            assert!(cap.annotation_baseline + eng.descent * init.annotation_size < cap.baseline - CAP_HEIGHT * cap.size);
            assert!(cap.annotation_baseline >= init.annotation_ascent);
        }
    }
}
