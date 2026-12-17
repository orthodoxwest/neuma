//! A compact table of font metrics, built offline by `neuma-metrics` and read here with no
//! dependencies. It measures text the way the renderers set lyrics: per-character advances,
//! pair kerning, and small-cap advances, with ligatures off
//! (docs/DESIGN.md, "Lyrics and text measurement").
//!
//! Format (little-endian): `b"NMET"`, `u16` version (1 or 2), `u16` face count, then per face:
//! `u8` style flags (1 italic, 2 bold), 32-byte SHA-256 of the font file, `f32` ascent and
//! descent in ems, and (v2 only) a nonzero `u16` units per em. Three sorted arrays follow:
//! advances, small-cap advances and kerning pairs, each prefixed by a `u32` entry count.
//!
//! Each v1 entry holds one code point (two for kerning) as `u32`, then an `f32` in ems.
//! In v2 a compact entry holds one or two `u16` code point deltas and an `i16` divided by
//! the face's units. Deltas are relative to the previous compact entry in the array (initially
//! zeros), modulo 65536 per column, so repeated runs compress well in the browser bundle.
//! A first delta of 0xFFFF escapes to a complete v1 entry, for that delta itself, non-BMP
//! characters or values that would lose precision. Escapes leave the previous keys unchanged.

use crate::score::TextStyle;
use crate::text::TextMeasure;

/// One face's metrics in a [`MetricsTable`]. Its constructor and setters are for the table
/// builder (`neuma-metrics`); the stability contract is the `NMET` format version.
#[derive(Clone, Debug)]
pub struct FaceMetrics {
    /// Whether the face is italic.
    pub italic: bool,
    /// Whether the face is bold.
    pub bold: bool,
    /// The SHA-256 of the font file the face was measured from, so a table can be checked
    /// against the fonts a renderer draws with.
    pub sha256: [u8; 32],
    /// The face's ascent above the baseline, in ems.
    pub ascent: f32,
    /// The face's descent below the baseline, in ems (positive).
    pub descent: f32,
    advances: Vec<(u32, f32)>,
    small_caps: Vec<(u32, f32)>,
    kerning: Vec<(u32, u32, f32)>,
    direct: Direct,
}

impl PartialEq for FaceMetrics {
    fn eq(&self, o: &FaceMetrics) -> bool {
        self.italic == o.italic
            && self.bold == o.bold
            && self.sha256 == o.sha256
            && self.ascent == o.ascent
            && self.descent == o.descent
            && self.advances == o.advances
            && self.small_caps == o.small_caps
            && self.kerning == o.kerning
    }
}

/// Code points below this are looked up directly rather than searched for: all of Latin.
const DIRECT: usize = 0x250;

/// The sorted arrays' entries for the first [`DIRECT`] code points, at hand by index, as
/// measuring lyrics looks them up over and over. Empty until the arrays are sorted.
#[derive(Clone, Debug, Default)]
struct Direct {
    /// Each code point's advance, as [`FaceMetrics::advance_of`] finds it.
    advances: Vec<f32>,
    /// Where the kerning pairs with each code point on the left are: `kern[c]..kern[c + 1]`.
    kern: Vec<u32>,
}

impl FaceMetrics {
    #[doc(hidden)]
    pub fn new(italic: bool, bold: bool, sha256: [u8; 32], ascent: f32, descent: f32) -> FaceMetrics {
        FaceMetrics {
            italic,
            bold,
            sha256,
            ascent,
            descent,
            advances: Vec::new(),
            small_caps: Vec::new(),
            kerning: Vec::new(),
            direct: Direct::default(),
        }
    }

    #[doc(hidden)]
    pub fn set_advance(&mut self, c: char, em: f32) {
        self.advances.push((c as u32, em));
        self.direct = Direct::default();
    }

    #[doc(hidden)]
    pub fn set_small_cap(&mut self, c: char, em: f32) {
        self.small_caps.push((c as u32, em));
    }

    #[doc(hidden)]
    pub fn set_kern(&mut self, left: char, right: char, em: f32) {
        self.kerning.push((left as u32, right as u32, em));
        self.direct = Direct::default();
    }

    fn sort(&mut self) {
        fn sort_unique<T, K: Ord>(entries: &mut Vec<T>, key: impl Fn(&T) -> K) {
            // Strict ordering checks both sortedness and uniqueness in one pass.
            if !entries.is_sorted_by(|a, b| key(a) < key(b)) {
                entries.sort_by_key(&key);
                entries.dedup_by_key(|e| key(e));
            }
        }
        sort_unique(&mut self.advances, |e| e.0);
        sort_unique(&mut self.small_caps, |e| e.0);
        sort_unique(&mut self.kerning, |e| (e.0, e.1));
        self.direct = Direct::default();
        let advances = (0..DIRECT as u32)
            .map(|c| char::from_u32(c).map_or(0.5, |ch| self.advance_of(ch, false)))
            .collect();
        let kern = (0..=DIRECT as u32)
            .map(|c| self.kerning.partition_point(|e| e.0 < c) as u32)
            .collect();
        self.direct = Direct { advances, kern };
    }

    fn advance_of(&self, c: char, small_caps: bool) -> f32 {
        let key = c as u32;
        if small_caps && let Ok(i) = self.small_caps.binary_search_by_key(&key, |e| e.0) {
            return self.small_caps[i].1;
        }
        if let Some(&a) = self.direct.advances.get(key as usize) {
            return a;
        }
        match self.advances.binary_search_by_key(&key, |e| e.0) {
            Ok(i) => self.advances[i].1,
            // Combining marks take no room; anything else missing gets an average width.
            Err(_) if ('\u{0300}'..='\u{036F}').contains(&c) => 0.0,
            Err(_) => 0.5,
        }
    }

    fn kern(&self, a: char, b: char) -> f32 {
        let i = a as usize;
        if let (Some(&from), Some(&to)) = (self.direct.kern.get(i), self.direct.kern.get(i + 1)) {
            let pairs = &self.kerning[from as usize..to as usize];
            return match pairs.binary_search_by_key(&(b as u32), |e| e.1) {
                Ok(i) => pairs[i].2,
                Err(_) => 0.0,
            };
        }
        let key = (a as u32, b as u32);
        match self.kerning.binary_search_by_key(&key, |e| (e.0, e.1)) {
            Ok(i) => self.kerning[i].2,
            Err(_) => 0.0,
        }
    }

    /// The advance of `text` in this face, in ems: each character's advance, plus kerning
    /// between each pair unless in small caps. A character the face lacks counts 0.5 em, a
    /// combining mark nothing.
    #[must_use]
    pub fn advance(&self, text: &str, small_caps: bool) -> f32 {
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            w += self.advance_of(c, small_caps);
            if !small_caps && let Some(p) = prev {
                w += self.kern(p, c);
            }
            prev = Some(c);
        }
        w
    }

    /// [`advance`](Self::advance) of each prefix of `text` that ends a character: its
    /// running sum, pushed onto `out`.
    fn prefix_advances(&self, text: &str, small_caps: bool, out: &mut Vec<f32>) {
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            w += self.advance_of(c, small_caps);
            if !small_caps && let Some(p) = prev {
                w += self.kern(p, c);
            }
            prev = Some(c);
            out.push(w);
        }
    }
}

/// Font metrics for measuring lyrics: a [`TextMeasure`] read from a table that
/// `neuma-metrics` builds from font files. The built-in EB Garamond tables are
/// [`LyricFont::metrics`](crate::LyricFont::metrics).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetricsTable {
    /// The faces measured, one per style (regular, italic, bold, bold italic) at most.
    pub faces: Vec<FaceMetrics>,
}

/// Why a metrics table can't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MetricsError {
    /// The bytes don't start with `NMET`.
    BadMagic,
    /// The table is of a format version this reader doesn't know.
    UnsupportedVersion(u16),
    /// A v2 face has zero units per em.
    InvalidUnits,
    /// A measurement is non-finite or an advance is negative.
    InvalidValue,
    /// The bytes end before the table does.
    Truncated,
}

impl std::fmt::Display for MetricsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MetricsError::BadMagic => write!(f, "not a neuma metrics table"),
            MetricsError::UnsupportedVersion(v) => write!(f, "unsupported metrics table version {v}"),
            MetricsError::InvalidUnits => write!(f, "metrics table has zero units per em"),
            MetricsError::InvalidValue => write!(f, "metrics table has an invalid measurement"),
            MetricsError::Truncated => write!(f, "metrics table is truncated"),
        }
    }
}

impl std::error::Error for MetricsError {}

const OVERFLOW: u16 = 0xffff;

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], MetricsError> {
        let (s, rest) = self.0.split_at_checked(n).ok_or(MetricsError::Truncated)?;
        self.0 = rest;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, MetricsError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, MetricsError> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, MetricsError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f32(&mut self) -> Result<f32, MetricsError> {
        let v = f32::from_bits(self.u32()?);
        if !v.is_finite() {
            return Err(MetricsError::InvalidValue);
        }
        Ok(v)
    }

    // N is one for advances, two for kerning. Even an overflow entry is at least
    // as large as a compact one. Divide before comparing to avoid count overflow.
    fn entries<const N: usize, T>(
        &mut self,
        units: Option<f32>,
        non_negative: bool,
        make: impl Fn([u32; N], f32) -> T,
    ) -> Result<Vec<T>, MetricsError> {
        let count = self.u32()? as usize;
        let size = (N + 1) * if units.is_some() { 2 } else { 4 };
        if count > self.0.len() / size {
            return Err(MetricsError::Truncated);
        }
        let mut out = Vec::with_capacity(count);
        let mut previous = [0u16; N];
        for _ in 0..count {
            let mut chars = [0; N];
            if let Some(units) = units {
                let first = self.u16()?;
                if first != OVERFLOW {
                    previous[0] = previous[0].wrapping_add(first);
                    for c in &mut previous[1..] {
                        *c = c.wrapping_add(self.u16()?);
                    }
                    let em = self.u16()? as i16 as f32 / units;
                    if non_negative && em < 0.0 {
                        return Err(MetricsError::InvalidValue);
                    }
                    out.push(make(previous.map(u32::from), em));
                    continue;
                }
            }
            for c in &mut chars {
                *c = self.u32()?;
            }
            let em = self.f32()?;
            if non_negative && em < 0.0 {
                return Err(MetricsError::InvalidValue);
            }
            out.push(make(chars, em));
        }
        Ok(out)
    }
}

fn quantize(em: f32, units: u16) -> Option<i16> {
    let units = f32::from(units);
    let n = (em * units).round() as i16;
    (em.to_bits() == (f32::from(n) / units).to_bits()).then_some(n)
}

impl FaceMetrics {
    fn units(&self) -> u16 {
        // Common font scales, plus tenths of a font unit for synthetic small caps.
        let values = self
            .advances
            .iter()
            .chain(&self.small_caps)
            .map(|e| e.1)
            .chain(self.kerning.iter().map(|e| e.2));
        [1000, 2048, 10_000, 20_480]
            .into_iter()
            .min_by_key(|&units| values.clone().filter(|&em| quantize(em, units).is_none()).count())
            .unwrap()
    }
}

fn write_entry<const N: usize>(out: &mut Vec<u8>, previous: &mut [u16; N], chars: [u32; N], em: f32, units: u16) {
    if (chars[0] as u16).wrapping_sub(previous[0]) != OVERFLOW
        && chars.iter().all(|&c| u16::try_from(c).is_ok())
        && let Some(n) = quantize(em, units)
    {
        for (prev, c) in previous.iter_mut().zip(chars) {
            let c = c as u16;
            out.extend_from_slice(&c.wrapping_sub(*prev).to_le_bytes());
            *prev = c;
        }
        out.extend_from_slice(&n.to_le_bytes());
    } else {
        out.extend_from_slice(&OVERFLOW.to_le_bytes());
        for c in chars {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&em.to_le_bytes());
    }
}

impl MetricsTable {
    /// Reads a table in the `NMET` format (see the module docs), as `neuma-metrics` writes it.
    ///
    /// # Errors
    ///
    /// [`MetricsError::BadMagic`] if `bytes` isn't a metrics table,
    /// [`MetricsError::UnsupportedVersion`] if it is of a newer format,
    /// [`MetricsError::InvalidUnits`] if a v2 face has a zero denominator,
    /// [`MetricsError::InvalidValue`] if a measurement is non-finite or an advance is negative, and
    /// [`MetricsError::Truncated`] if it ends early.
    pub fn from_bytes(bytes: &[u8]) -> Result<MetricsTable, MetricsError> {
        let mut r = Reader(bytes);
        if r.take(4)? != b"NMET" {
            return Err(MetricsError::BadMagic);
        }
        let version = r.u16()?;
        if !matches!(version, 1 | 2) {
            return Err(MetricsError::UnsupportedVersion(version));
        }
        let count = r.u16()?;
        // Each face has at least the flags, hash, vertical metrics, optional v2 units, and three counts.
        let face_min = 1 + 32 + 8 + if version == 2 { 2 } else { 0 } + 3 * 4;
        if count as usize > r.0.len() / face_min {
            return Err(MetricsError::Truncated);
        }
        let mut faces = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let flags = r.u8()?;
            let mut sha256 = [0u8; 32];
            sha256.copy_from_slice(r.take(32)?);
            let ascent = r.f32()?;
            let descent = r.f32()?;
            let mut face = FaceMetrics::new(flags & 1 != 0, flags & 2 != 0, sha256, ascent, descent);
            let units = if version == 2 {
                match r.u16()? {
                    0 => return Err(MetricsError::InvalidUnits),
                    u => Some(f32::from(u)),
                }
            } else {
                None
            };
            face.advances = r.entries(units, true, |[c], em| (c, em))?;
            face.small_caps = r.entries(units, true, |[c], em| (c, em))?;
            face.kerning = r.entries(units, false, |[a, b], em| (a, b, em))?;
            face.sort();
            faces.push(face);
        }
        Ok(MetricsTable { faces })
    }

    #[doc(hidden)]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"NMET");
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&(self.faces.len() as u16).to_le_bytes());
        for f in &self.faces {
            let mut f = f.clone();
            f.sort();
            out.push(u8::from(f.italic) | (u8::from(f.bold) << 1));
            out.extend_from_slice(&f.sha256);
            out.extend_from_slice(&f.ascent.to_le_bytes());
            out.extend_from_slice(&f.descent.to_le_bytes());
            let units = f.units();
            out.extend_from_slice(&units.to_le_bytes());
            for advances in [&f.advances, &f.small_caps] {
                out.extend_from_slice(&(advances.len() as u32).to_le_bytes());
                let mut previous = [0];
                for &(c, a) in advances {
                    write_entry(&mut out, &mut previous, [c], a, units);
                }
            }
            out.extend_from_slice(&(f.kerning.len() as u32).to_le_bytes());
            let mut previous = [0; 2];
            for &(a, b, k) in &f.kerning {
                write_entry(&mut out, &mut previous, [a, b], k, units);
            }
        }
        out
    }

    /// The face for `style`, if the table has one.
    fn face(&self, style: TextStyle) -> Option<&FaceMetrics> {
        self.faces.iter().find(|f| f.italic == style.italic && f.bold == style.bold)
    }

    /// The face to measure `style` with: its own, else the same slant without bold, else any.
    fn fallback(&self, style: TextStyle) -> Option<&FaceMetrics> {
        self.face(style)
            .or_else(|| self.faces.iter().find(|f| f.italic == style.italic && !f.bold))
            .or_else(|| self.faces.iter().find(|f| !f.italic && !f.bold))
            .or_else(|| self.faces.first())
    }
}

impl TextMeasure for MetricsTable {
    fn advance(&self, text: &str, style: TextStyle) -> f32 {
        match self.fallback(style) {
            Some(f) => f.advance(text, style.small_caps),
            None => text.chars().count() as f32 * 0.5,
        }
    }

    fn prefix_advances(&self, text: &str, style: TextStyle, out: &mut Vec<f32>) {
        match self.fallback(style) {
            Some(f) => f.prefix_advances(text, style.small_caps, out),
            None => out.extend((1..=text.chars().count()).map(|n| n as f32 * 0.5)),
        }
    }

    fn vertical(&self, style: TextStyle) -> (f32, f32) {
        self.fallback(style).map_or((0.8, 0.25), |f| (f.ascent, f.descent))
    }

    fn has_face(&self, style: TextStyle) -> bool {
        self.face(style).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(any(feature = "font-google", feature = "font-garamond12")))]
    #[test]
    fn chant_without_fonts_uses_approximate_metrics() {
        let src = "(c4) Ky(e)ri(f)e(g)";
        let expected = crate::parse(src)
            .score
            .engrave(&crate::ApproxMeasure, &crate::StyleOptions::default());
        assert_eq!(crate::Chant::new(src).engraving(), &*expected);
    }

    #[test]
    fn prefix_advances_are_the_prefixes_advances() {
        let texts = ["", "AVa", "Dóminus", "fflux, Tè\u{301}", "\u{1d11e}ǽ ΚύριΕ"];
        let measures: &[&dyn TextMeasure] = &[
            #[cfg(feature = "font-google")]
            crate::LyricFont::Google.metrics(),
            &MetricsTable::default(),
            &crate::ApproxMeasure,
        ];
        for m in measures {
            for t in texts {
                let r = TextStyle::REGULAR;
                let styles = [
                    r,
                    TextStyle { italic: true, ..r },
                    TextStyle { small_caps: true, ..r },
                    TextStyle { bold: true, ..r },
                ];
                for style in styles {
                    let mut out = Vec::new();
                    m.prefix_advances(t, style, &mut out);
                    let each: Vec<f32> = t.char_indices().map(|(k, c)| m.advance(&t[..k + c.len_utf8()], style)).collect();
                    assert_eq!(
                        out.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        each.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        "{t:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn reads_v1_and_keeps_first_duplicate_after_sorting() {
        let mut b = b"NMET\x01\0\x01\0\x03".to_vec();
        b.extend([7; 32]);
        b.extend(0.8f32.to_le_bytes());
        b.extend(0.25f32.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        for (c, a) in [('V', 0.65f32), ('A', 0.7), ('V', 0.8)] {
            b.extend(u32::from(c).to_le_bytes());
            b.extend(a.to_le_bytes());
        }
        b.extend(1u32.to_le_bytes());
        b.extend(u32::from('a').to_le_bytes());
        b.extend(0.55f32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(u32::from('A').to_le_bytes());
        b.extend(u32::from('V').to_le_bytes());
        b.extend((-0.1f32).to_le_bytes());

        let table = MetricsTable::from_bytes(&b).unwrap();
        let f = &table.faces[0];
        assert!(f.italic && f.bold);
        assert_eq!(f.sha256, [7; 32]);
        assert_eq!((f.ascent, f.descent), (0.8, 0.25));
        assert_eq!(f.advances, [(65, 0.7), (86, 0.65)]);
        assert_eq!(f.advance_of('a', true), 0.55);
        assert_eq!(f.kern('A', 'V'), -0.1);
        let compact = table.to_bytes();
        assert_eq!(&compact[..6], b"NMET\x02\0");
        assert_eq!(compact.len(), 8 + 43 + 12 + 3 * 4 + 6);
        assert_eq!(MetricsTable::from_bytes(&compact).unwrap(), table);
    }

    #[test]
    fn v2_preserves_fractional_and_overflow_entries_bit_for_bit() {
        let mut f = FaceMetrics::new(false, false, [42; 32], 0.9, 0.3);
        f.set_advance('A', 0.6789);
        f.set_advance('B', 1.0 / 3.0);
        f.set_advance('C', -0.0);
        f.set_advance('D', f32::MAX);
        f.set_advance('E', 0.5);
        f.set_advance('𝄞', 0.75);
        f.set_small_cap('a', 0.7 * 543.0 / 1000.0);
        f.set_kern('A', 'V', -0.0123);
        f.set_kern('A', '𝄞', -0.5);
        f.set_kern('B', 'A', 0.125); // The right delta wraps after V.
        f.set_kern('𝄞', 'A', 123.45);
        let table = MetricsTable { faces: vec![f] };
        let bytes = table.to_bytes();
        assert_eq!(&bytes[49..51], &10_000u16.to_le_bytes());
        let decoded = MetricsTable::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, table);
        assert_eq!(decoded.faces[0].advance_of('C', false).to_bits(), (-0.0f32).to_bits());
        assert_eq!(decoded.to_bytes(), bytes);
        for end in 0..bytes.len() {
            assert_eq!(MetricsTable::from_bytes(&bytes[..end]), Err(MetricsError::Truncated));
        }
    }

    #[test]
    fn v2_escapes_a_delta_equal_to_the_overflow_marker() {
        let mut f = FaceMetrics::new(false, false, [0; 32], 0.8, 0.2);
        f.set_advance('\u{ffff}', 0.5);
        let table = MetricsTable { faces: vec![f] };
        assert_eq!(MetricsTable::from_bytes(&table.to_bytes()).unwrap(), table);
    }

    #[test]
    fn rejects_bad_versions_units_and_impossible_counts() {
        assert_eq!(MetricsTable::from_bytes(b"NMET\x03\0"), Err(MetricsError::UnsupportedVersion(3)));
        for version in [1, 2] {
            let mut bytes = b"NMET\0\0\x01\0".to_vec();
            bytes[4] = version;
            bytes.extend([0; 41]);
            if version == 2 {
                bytes.extend(1000u16.to_le_bytes());
            }
            let start = bytes.len();
            bytes.extend([0; 12]);
            for offset in [start, start + 4, start + 8] {
                let mut corrupt = bytes.clone();
                corrupt[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
                assert_eq!(MetricsTable::from_bytes(&corrupt), Err(MetricsError::Truncated));
            }
            if version == 2 {
                bytes[49..51].fill(0);
                assert_eq!(MetricsTable::from_bytes(&bytes), Err(MetricsError::InvalidUnits));
            }
            bytes[6..8].fill(255);
            assert_eq!(MetricsTable::from_bytes(&bytes), Err(MetricsError::Truncated));
        }
        // Reject NaN/Inf in vertical metrics and entries, plus negative advances (compact & overflow).
        let base = MetricsTable {
            faces: vec![FaceMetrics::new(false, false, [0; 32], 0.8, 0.2)],
        }
        .to_bytes();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for offset in [41, 45] {
                let mut corrupt = base.clone();
                corrupt[offset..offset + 4].copy_from_slice(&bad.to_le_bytes());
                assert_eq!(MetricsTable::from_bytes(&corrupt), Err(MetricsError::InvalidValue));
            }
            let mut f = FaceMetrics::new(false, false, [0; 32], 0.8, 0.2);
            f.set_advance('A', bad);
            assert_eq!(
                MetricsTable::from_bytes(&MetricsTable { faces: vec![f] }.to_bytes()),
                Err(MetricsError::InvalidValue)
            );
        }
        for neg in [-0.25f32, -1e10] {
            let mut f = FaceMetrics::new(false, false, [0; 32], 0.8, 0.2);
            f.set_advance('A', neg);
            assert_eq!(
                MetricsTable::from_bytes(&MetricsTable { faces: vec![f] }.to_bytes()),
                Err(MetricsError::InvalidValue)
            );
            let mut f = FaceMetrics::new(false, false, [0; 32], 0.8, 0.2);
            f.set_small_cap('a', neg);
            assert_eq!(
                MetricsTable::from_bytes(&MetricsTable { faces: vec![f] }.to_bytes()),
                Err(MetricsError::InvalidValue)
            );
        }
    }

    #[test]
    fn round_trip_and_measure() {
        let mut f = FaceMetrics::new(false, false, [7; 32], 0.8, 0.25);
        f.set_advance('A', 0.7);
        f.set_advance('V', 0.7);
        f.set_advance('a', 0.45);
        f.set_small_cap('a', 0.55);
        f.set_kern('A', 'V', -0.1);
        let t = MetricsTable { faces: vec![f] };
        let back = MetricsTable::from_bytes(&t.to_bytes()).unwrap();
        assert_eq!(back.faces.len(), 1);
        assert!((back.advance("AV", TextStyle::REGULAR) - 1.3).abs() < 1e-6);
        let sc = TextStyle {
            small_caps: true,
            ..TextStyle::REGULAR
        };
        assert!((back.advance("a", sc) - 0.55).abs() < 1e-6);
        assert!(!back.has_face(TextStyle {
            italic: true,
            ..TextStyle::REGULAR
        }));
        assert_eq!(MetricsTable::from_bytes(b"nope"), Err(MetricsError::BadMagic));
    }
}
