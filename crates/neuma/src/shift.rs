//! Moving source spans across an edit, shared by parsing and engraving.

use crate::diag::Diagnostic;
use crate::score::{Clef, Figure, Syllable};
use std::ops::Range;

/// Moves a source offset of the old score to the new one: offsets in the unchanged end move
/// by what the edit added or removed, those before it stay.
#[derive(Clone, Copy)]
pub(crate) struct Shift {
    /// Where the unchanged end starts in the old source.
    cut: usize,
    pub(crate) by: isize,
    // A parser span can straddle the cut. An engraved item moves as a whole.
    move_end_separately: bool,
}

impl Shift {
    pub(crate) fn parsed(cut: usize, by: isize) -> Self {
        Self {
            cut,
            by,
            move_end_separately: true,
        }
    }

    pub(crate) fn engraved(cut: usize, by: isize) -> Self {
        Self {
            cut,
            by,
            move_end_separately: false,
        }
    }

    pub(crate) fn at(self, p: usize) -> usize {
        if p >= self.cut { p.wrapping_add_signed(self.by) } else { p }
    }

    pub(crate) fn span(self, r: &Range<usize>) -> Range<usize> {
        if self.move_end_separately {
            self.at(r.start)..self.at(r.end)
        } else if r.start >= self.cut {
            r.start.wrapping_add_signed(self.by)..r.end.wrapping_add_signed(self.by)
        } else {
            r.clone()
        }
    }

    pub(crate) fn clef(self, c: &Clef) -> Clef {
        Clef {
            span: self.span(&c.span),
            ..c.clone()
        }
    }

    pub(crate) fn diagnostic(self, mut d: Diagnostic) -> Diagnostic {
        d.span = self.span(&d.span);
        if let Some(f) = &mut d.fix {
            f.span = self.span(&f.span);
        }
        d
    }
}

/// Whether `new` is `old` moved `by` bytes in the source.
pub(crate) fn same_moved(old: &Syllable, new: &Syllable, by: isize) -> bool {
    let mv = |r: &Range<usize>| Shift::engraved(0, by).span(r);
    old.word_start == new.word_start
        && old.no_break_before == new.no_break_before
        && old.no_break_within == new.no_break_within
        && old.euouae == new.euouae
        && mv(&old.span) == new.span
        && old.text == new.text
        && old.alt == new.alt
        && old.notation.len() == new.notation.len()
        && old.notation.iter().zip(&new.notation).all(|(a, b)| match (a, b) {
            (Figure::Clef(a), Figure::Clef(b)) => a.kind == b.kind && a.line == b.line && a.flat == b.flat && mv(&a.span) == b.span,
            (Figure::Note(a), Figure::Note(b)) => {
                let mut a = a.clone();
                a.span = mv(&a.span);
                a == *b
            }
            (Figure::Alteration(a), Figure::Alteration(b)) => {
                let mut a = a.clone();
                a.span = mv(&a.span);
                a == *b
            }
            (Figure::Bar(a), Figure::Bar(b)) => a.kind == b.kind && a.high == b.high && mv(&a.span) == b.span,
            (Figure::Break(a), Figure::Break(b)) => a.justify == b.justify && a.custos == b.custos && mv(&a.span) == b.span,
            (Figure::Custos { position: p, span: s }, Figure::Custos { position: q, span: t }) => p == q && mv(s) == *t,
            (Figure::Space(a), Figure::Space(b)) => a == b,
            (Figure::NoCustos, Figure::NoCustos) => true,
            _ => false,
        })
}
