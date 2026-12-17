//! Psalm tones: each half-verse's formula of reciting note, preparatory notes, accents and
//! final notes.

use std::fmt;
use std::sync::OnceLock;

use neuma::score::ClefKind;

/// One slot of a cadence formula, as a GABC neume (`"g"`, `"gh"`, `"ixi"`, `"gvFED"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    /// One unaccented syllable.
    Fixed(String),
    /// Any number of unaccented syllables, each on this note; none is fine.
    Open(String),
    /// An accented syllable.
    Accent(String),
}

/// The formula for one half-verse (or the flex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cadence {
    /// Neumes for the first syllables before the tenor: the intonation, for a first half.
    pub lead: Vec<String>,
    /// The reciting note.
    pub tenor: String,
    /// Everything after the tenor: preparatory, accent, open and final slots.
    pub slots: Vec<Slot>,
}

impl Cadence {
    /// How many accents the cadence has.
    #[must_use]
    pub fn accents(&self) -> usize {
        self.slots.iter().filter(|s| matches!(s, Slot::Accent(_))).count()
    }

    /// Preparatory syllables: the fixed slots before the first accent.
    #[must_use]
    pub fn preparatory(&self) -> usize {
        self.slots
            .iter()
            .take_while(|s| !matches!(s, Slot::Accent(_)))
            .filter(|s| matches!(s, Slot::Fixed(_)))
            .count()
    }

    /// Parses a formula such as `g h jr 'k jr j.`: neumes separated by spaces, each a GABC
    /// neume. The first that ends in `r` is the reciting note, and those before it are the
    /// lead. After it, a neume with a `'` before it is an accent, one ending in `r` an open
    /// slot, and any other a fixed one. Dots are GABC morae, including on the final neume.
    ///
    /// # Errors
    ///
    /// [`ToneError::Invalid`] if a word isn't a neume (it must start with a pitch, `a` to
    /// `m`), an accent comes before the reciting note, or there is no reciting note.
    pub fn parse(formula: &str) -> Result<Cadence, ToneError> {
        let mut lead = Vec::new();
        let mut tenor = None;
        let mut slots = Vec::new();
        for w in formula.split_whitespace() {
            let (accent, w) = match w.strip_prefix('\'') {
                Some(rest) => (true, rest),
                None => (false, w),
            };
            // A neume starts with a pitch (`a`–`m`, capitals for inclinata) and holds only
            // GABC note characters.
            let note_chars = |c: char| c.is_ascii_graphic() && !"()[]{};:".contains(c);
            if !w.starts_with(|c: char| matches!(c.to_ascii_lowercase(), 'a'..='m')) || !w.chars().all(note_chars) {
                return Err(ToneError::invalid(format!("`{formula}`: `{w}` is not a neume")));
            }
            let open = w.len() >= 2 && w.ends_with('r') && !accent;
            let neume = if open { &w[..w.len() - 1] } else { w };
            if tenor.is_none() {
                if open {
                    tenor = Some(neume.to_string());
                } else if accent {
                    return Err(ToneError::invalid(format!("`{formula}`: an accent before the reciting note")));
                } else {
                    lead.push(neume.to_string());
                }
                continue;
            }
            slots.push(if accent {
                Slot::Accent(neume.to_string())
            } else if open {
                Slot::Open(neume.to_string())
            } else {
                Slot::Fixed(neume.to_string())
            });
        }
        let tenor = tenor.ok_or_else(|| ToneError::invalid(format!("`{formula}`: no reciting note (a neume ending `r`)")))?;
        Ok(Cadence { lead, tenor, slots })
    }
}

impl fmt::Display for Cadence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = self.lead.clone();
        parts.push(format!("{}r", self.tenor));
        for s in &self.slots {
            parts.push(match s {
                Slot::Fixed(n) => n.clone(),
                Slot::Open(n) => format!("{n}r"),
                Slot::Accent(n) => format!("'{n}"),
            });
        }
        f.write_str(&parts.join(" "))
    }
}

/// A psalm tone with one ending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tone {
    /// Such as `8.G` or `1.D2`.
    pub name: String,
    /// The clef the formulas are written for: do or fa.
    pub clef: ClefKind,
    /// The clef's staff line, 1 (the bottom) to 4.
    pub clef_line: u8,
    /// Whether the clef carries a key flat (`cb3`, `cb4`).
    pub clef_flat: bool,
    /// The first half-verse: intonation (its `lead`), tenor and mediant cadence.
    pub mediant: Cadence,
    /// The second half-verse.
    pub termination: Cadence,
    /// The flex. Without a `flex:` line the voice drops a step from the tenor (a minor third
    /// from do or fa) on the syllables after the last accent.
    pub flex: Cadence,
}

/// Why a tone can't be had.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToneError {
    /// No built-in tone has this name ([`Tone::named`]).
    Unknown {
        /// The name asked for.
        name: String,
    },
    /// A tone block can't be read ([`Tone::parse`]); `reason` says why.
    Invalid {
        /// What is wrong with the block, in a sentence for people.
        reason: String,
    },
}

impl ToneError {
    fn invalid(reason: String) -> ToneError {
        ToneError::Invalid { reason }
    }
}

impl fmt::Display for ToneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToneError::Unknown { name } => write!(f, "no built-in tone {name}"),
            ToneError::Invalid { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for ToneError {}

impl Tone {
    /// Parses one tone block: `name:`, `clef:`, `mediant:`, `termination:` and optionally
    /// `flex:` lines, each formula as [`Cadence::parse`] reads it. `#` starts a comment line.
    ///
    /// ```
    /// let tone = neuma_tones::Tone::parse("name: 8.G\nclef: c4\nmediant: g h jr 'k jr j.\ntermination: jr i 'j hr 'g.")?;
    /// assert_eq!((tone.mediant.accents(), tone.termination.accents()), (1, 2));
    /// # Ok::<(), neuma_tones::ToneError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ToneError::Invalid`] if a line isn't `key: value`, a key is unknown or given twice,
    /// `name:`, `mediant:` or `termination:` is missing, a formula can't be read, or
    /// there is no `flex:` and the tenor is too low for the usual one.
    pub fn parse(block: &str) -> Result<Tone, ToneError> {
        let mut name = None;
        let mut clef = None;
        let mut mediant = None;
        let mut termination = None;
        let mut flex = None;
        let mut seen = std::collections::HashSet::new();
        for line in block.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                return Err(ToneError::invalid(format!("`{line}`: expected `key: value`")));
            };
            let value = value.trim();
            let key = key.trim();
            if !seen.insert(key.to_string()) {
                return Err(ToneError::invalid(format!("`{key}:` is given twice")));
            }
            match key {
                "name" => name = Some(value.to_string()),
                "clef" => clef = Some(parse_clef(value)?),
                "mediant" => mediant = Some(Cadence::parse(value)?),
                "termination" => termination = Some(Cadence::parse(value)?),
                "flex" => flex = Some(Cadence::parse(value)?),
                other => return Err(ToneError::invalid(format!("unknown key `{other}`"))),
            }
        }
        let name = name.ok_or_else(|| ToneError::invalid("a tone needs a `name:`".into()))?;
        let (kind, line, flat) = clef.unwrap_or((ClefKind::Do, 4, false));
        let mediant = mediant.ok_or_else(|| ToneError::invalid(format!("{name}: no `mediant:`")))?;
        let termination = termination.ok_or_else(|| ToneError::invalid(format!("{name}: no `termination:`")))?;
        let flex = match flex {
            Some(f) => f,
            None => default_flex(&mediant.tenor, kind, line)
                .ok_or_else(|| ToneError::invalid(format!("{name}: the tenor is too low for the usual flex; give a `flex:`")))?,
        };
        Ok(Tone {
            name,
            clef: kind,
            clef_line: line,
            clef_flat: flat,
            mediant,
            termination,
            flex,
        })
    }

    /// Parses several tone blocks separated by blank lines.
    ///
    /// # Errors
    ///
    /// The first block's error that [`Tone::parse`] gives.
    pub fn parse_all(src: &str) -> Result<Vec<Tone>, ToneError> {
        let mut out = Vec::new();
        let mut block = String::new();
        for line in src.lines().chain(std::iter::once("")) {
            if line.trim().is_empty() {
                if block.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')) {
                    out.push(Tone::parse(&block)?);
                }
                block.clear();
            } else {
                block.push_str(line);
                block.push('\n');
            }
        }
        Ok(out)
    }

    /// The Solesmes tones and endings (`1.D` … `8.c`, their `.solemn` variants, `per` and `dir`).
    pub fn builtin() -> &'static [Tone] {
        static TONES: OnceLock<Vec<Tone>> = OnceLock::new();
        TONES.get_or_init(|| {
            let mut tones = Tone::parse_all(include_str!("../tones/solesmes.tones")).unwrap_or_default();
            // Gospel canticles use a solemn mediant with the same tenor, flex and ending.
            // As in jgabc, modes 1 and 6 share a formula. Mode 4 has two clefs.
            for i in 0..tones.len() {
                let base = &tones[i];
                let Some((mode, _)) = base.name.split_once('.') else { continue };
                let formula = match mode {
                    "1" | "6" => "f gh hr hg ixgi h hr 'hg gh..",
                    "2" => "e fe eh hr hg hi i 'hi hr h.",
                    "3" => "g hj jr 'jk jr 'ih hj..",
                    "4" if base.clef_line == 3 => "i hi ir ih hj j 'ij ir i.",
                    "4" => "h gh hr hg gi i 'hi hr h.",
                    "5" => "d f hr i 'i hr h.",
                    "7" => "ehg hi ir 'ik jr 'ji ij..",
                    "8" => "g hg gj jr ji jk k 'jk jr j.",
                    _ => continue,
                };
                tones.push(Tone {
                    name: format!("{}.solemn", base.name),
                    mediant: Cadence::parse(formula).expect("valid solemn mediant"),
                    termination: base.termination.clone(),
                    flex: base.flex.clone(),
                    ..*base
                });
            }
            tones
        })
    }

    /// A built-in tone by name, ignoring case and a leading `T`/`tone`: `8.G`, `viii.G`
    /// (roman numerals work too) or `per`.
    ///
    /// # Errors
    ///
    /// [`ToneError::Unknown`] when no built-in tone has the name.
    pub fn named(name: &str) -> Result<&'static Tone, ToneError> {
        Tone::find(Tone::builtin(), name).ok_or_else(|| ToneError::Unknown { name: name.to_string() })
    }

    /// A tone from `tones` by name, matched as [`Tone::named`] matches.
    pub fn find<'a>(tones: &'a [Tone], name: &str) -> Option<&'a Tone> {
        let want = normalize(name);
        tones.iter().find(|t| normalize(&t.name) == want)
    }

    /// The clef as GABC (`c4`).
    pub fn clef_gabc(&self) -> String {
        let k = match self.clef {
            ClefKind::Do => 'c',
            ClefKind::Fa => 'f',
        };
        let flat = if self.clef_flat { "b" } else { "" };
        format!("{k}{flat}{}", self.clef_line)
    }

    /// The tone as one line of notes with no words, as a pointed psalter prints it above the
    /// psalm. The intonation, flex `†`, mediant `*` and termination appear in order.
    /// Each open slot appears once with a hollow head. An acute accent (`r1`) marks
    /// the first note of each accent slot. `neuma::Chant::new(&tone.gabc())` engraves it.
    ///
    /// ```
    /// let tone = neuma_tones::Tone::named("8.G")?;
    /// assert_eq!(tone.gabc(), "(c4) (g) (h) (j) (jr1) (hr) (h.) †(,) (j) (kr1) (jr) (j.) *(:) (j) (i) (j) (hr1) (gr) (g.) (::)");
    /// # Ok::<(), neuma_tones::ToneError>(())
    /// ```
    #[must_use]
    pub fn gabc(&self) -> String {
        let mut g = format!("({}) ", self.clef_gabc());
        let cadence = |c: &Cadence, g: &mut String| {
            g.push_str(&format!("({}) ", c.tenor));
            for s in &c.slots {
                match s {
                    Slot::Fixed(n) => g.push_str(&format!("({n}) ")),
                    Slot::Open(n) => g.push_str(&format!("({n}r) ")),
                    Slot::Accent(n) => g.push_str(&format!("({}) ", accented(n))),
                }
            }
        };
        for n in self.mediant.lead.iter().chain(&self.flex.lead) {
            g.push_str(&format!("({n}) "));
        }
        cadence(&self.flex, &mut g);
        g.push_str("†(,) ");
        cadence(&self.mediant, &mut g);
        g.push_str("*(:) ");
        for n in &self.termination.lead {
            g.push_str(&format!("({n}) "));
        }
        cadence(&self.termination, &mut g);
        g.push_str("(::)");
        g
    }

    /// The tone's name as a psalter prints it beside the tone: "Tone 8 G" for `8.G` (the
    /// mode, then the ending, as an antiphon's "8 G" names it), "Tone 1 D2" for `1.D2`,
    /// "Tonus peregrinus" for `per`. A name of another form is printed as it is.
    ///
    /// ```
    /// use neuma_tones::Tone;
    /// assert_eq!(Tone::named("8.G")?.label(), "Tone 8 G");
    /// assert_eq!(Tone::named("per")?.label(), "Tonus peregrinus");
    /// # Ok::<(), neuma_tones::ToneError>(())
    /// ```
    #[must_use]
    pub fn label(&self) -> String {
        let name = self.name.trim();
        if name.eq_ignore_ascii_case("per") {
            return "Tonus peregrinus".to_string();
        }
        if name.eq_ignore_ascii_case("dir") {
            return "Tonus in directum".to_string();
        }
        let (mode, ending) = name.split_once('.').unwrap_or((name, ""));
        if mode.is_empty() || !mode.bytes().all(|b| b.is_ascii_digit()) {
            return name.to_string();
        }
        if ending.is_empty() {
            format!("Tone {mode}")
        } else if let Some(ending) = ending.strip_suffix(".solemn") {
            format!("Tone {mode} {ending} (solemn)")
        } else {
            format!("Tone {mode} {ending}")
        }
    }
}

/// A slot's notes with an acute accent (`r1`) over the first of them, as a pointed psalter
/// marks the accent in the tone: after its pitch, past any alteration (`ixi` is `ixir1`).
fn accented(notes: &str) -> String {
    let b = notes.as_bytes();
    let pitch = (0..b.len()).find(|&i| {
        b[i].to_ascii_lowercase().is_ascii_lowercase()
            && b[i].to_ascii_lowercase() <= b'm'
            && !matches!(b.get(i + 1), Some(b'x' | b'y' | b'#'))
    });
    match pitch {
        Some(i) => format!("{}r1{}", &notes[..=i], &notes[i + 1..]),
        None => notes.to_string(),
    }
}

fn parse_clef(s: &str) -> Result<(ClefKind, u8, bool), ToneError> {
    match s.as_bytes() {
        [b'c', n @ b'1'..=b'4'] => Ok((ClefKind::Do, n - b'0', false)),
        [b'c', b'b', n @ b'1'..=b'4'] => Ok((ClefKind::Do, n - b'0', true)),
        [b'f', n @ b'1'..=b'4'] => Ok((ClefKind::Fa, n - b'0', false)),
        _ => Err(ToneError::invalid(format!("`{s}` is not a clef"))),
    }
}

/// The scale degree of a pitch letter under a clef: 0 for do, 3 for fa.
fn degree(letter: char, kind: ClefKind, line: u8) -> i32 {
    let pos = letter.to_ascii_lowercase() as i32 - 'a' as i32;
    // Line n of the staff is the letter `d` + 2(n − 1).
    let clef_pos = 3 + 2 * (line as i32 - 1);
    let clef_degree = match kind {
        ClefKind::Do => 0,
        ClefKind::Fa => 3,
    };
    (pos - clef_pos + clef_degree).rem_euclid(7)
}

/// A flex a step below the tenor, or a minor third below do and fa.
fn default_flex(tenor: &str, kind: ClefKind, line: u8) -> Option<Cadence> {
    let t = tenor.chars().rev().find(|c| matches!(c, 'a'..='m'))?;
    let drop = if matches!(degree(t, kind, line), 0 | 3) { 2 } else { 1 };
    let f = (t as u8).checked_sub(drop).filter(|&p| p >= b'a')?;
    let f = (f as char).to_string();
    Some(Cadence {
        lead: Vec::new(),
        tenor: tenor.to_string(),
        slots: vec![Slot::Accent(tenor.to_string()), Slot::Open(f.clone()), Slot::Fixed(format!("{f}."))],
    })
}

/// `VIII.g`, `viii g`, `8g`, `Tone 8.G` → `8.g`.
fn normalize(name: &str) -> String {
    let s = name.trim().to_lowercase();
    let s = s
        .strip_prefix("tone")
        .or_else(|| {
            s.strip_prefix('t')
                .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c.is_ascii_digit() || matches!(c, 'i' | 'v')))
        })
        .unwrap_or(&s);
    let mut s = s.split_whitespace().collect::<Vec<_>>().join(".");
    let roman = [
        ("viii", "8"),
        ("vii", "7"),
        ("vi", "6"),
        ("iv", "4"),
        ("v", "5"),
        ("iii", "3"),
        ("ii", "2"),
        ("i", "1"),
    ];
    for (r, d) in roman {
        if let Some(rest) = s.strip_prefix(r)
            && !rest.starts_with(['i', 'v'])
        {
            s = format!("{d}{rest}");
            break;
        }
    }
    // `8g` → `8.g`.
    match s.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, c)) if i > 0 && c != '.' => format!("{}.{}", &s[..i], &s[i..]),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tones_parse() {
        let tones = Tone::builtin();
        assert_eq!(tones.len(), 66);
        let t = Tone::named("VIII.G").unwrap();
        assert_eq!(t.name, "8.G");
        assert_eq!(t.mediant.lead, ["g", "h"]);
        assert_eq!(t.mediant.tenor, "j");
        assert_eq!(t.mediant.to_string(), "g h jr 'k jr j.");
        assert_eq!(t.termination.preparatory(), 2);
        assert_eq!(t.termination.accents(), 1);
        assert_eq!(Tone::named("1.D").unwrap().mediant.accents(), 2);
        assert_eq!(Tone::named("8g").unwrap().name, "8.G");
        assert_eq!(Tone::named("tone 4 E").unwrap().name, "4.E");
        assert_eq!(Tone::named("per").unwrap().termination.tenor, "g");
        assert_eq!(Tone::named("9.a"), Err(ToneError::Unknown { name: "9.a".into() }));
        assert_eq!(Tone::named("9.a").unwrap_err().to_string(), "no built-in tone 9.a");
    }

    #[test]
    fn solesmes_variants() {
        let six = Tone::named("6.F").unwrap();
        assert_eq!(six.clef_gabc(), "c4");
        assert_eq!(six.mediant.to_string(), "f gh hr g 'h hr h.");
        assert_eq!(six.termination.to_string(), "hr f gh 'g fr f.");
        assert_eq!((six.mediant.accents(), six.mediant.preparatory()), (1, 1));
        assert_eq!(Tone::named("1.D2").unwrap().termination.to_string(), "hr g f gr 'gf d.");
        assert_eq!(Tone::named("4.E").unwrap().termination.to_string(), "hr g h ih gr 'gf e.");
        for t in Tone::builtin()
            .iter()
            .filter(|t| t.name.starts_with("3.") && !t.name.ends_with(".solemn"))
        {
            assert_eq!(t.mediant.to_string(), "g hj jr 'k jr 'ih j.");
        }
        for t in Tone::builtin()
            .iter()
            .filter(|t| t.name.contains('.') && !t.name.ends_with(".solemn"))
        {
            let solemn = Tone::named(&format!("{}.solemn", t.name)).unwrap();
            assert_eq!(solemn.clef_gabc(), t.clef_gabc());
            assert_eq!(solemn.termination, t.termination);
            assert_eq!(solemn.flex, t.flex);
            assert_eq!(solemn.mediant.tenor, t.mediant.tenor);
            assert_ne!(solemn.mediant, t.mediant);
        }
        assert_eq!(
            Tone::named("1.D.solemn").unwrap().mediant.to_string(),
            "f gh hr hg ixgi h hr 'hg gh.."
        );
        assert_eq!(
            Tone::named("8.G.solemn").unwrap().mediant.to_string(),
            "g hg gj jr ji jk k 'jk jr j."
        );
        let dir = Tone::named("dir").unwrap();
        assert_eq!(dir.label(), "Tonus in directum");
        assert_eq!(dir.clef_gabc(), "c3");
        assert_eq!(dir.mediant.to_string(), "hr g f 'h hr h.");
        assert_eq!(dir.termination.to_string(), "hr h.");
        assert_eq!(dir.termination.accents(), 0);
    }

    #[test]
    fn names_ignore_prefixes_case_and_extra_whitespace() {
        for name in ["T8g", "tVIII.G", "T  8   G", "Tone  VIII\t g", "tone8.g", "  Tone 8.G "] {
            assert_eq!(Tone::named(name).unwrap().name, "8.G", "{name}");
        }
        assert_eq!(normalize("Trinity"), "trinity");
        assert_eq!(Tone::named("T 1 D solemn").unwrap().label(), "Tone 1 D (solemn)");
    }

    #[test]
    fn labels() {
        let label = |n: &str| Tone::named(n).unwrap().label();
        assert_eq!(
            [label("1.D2"), label("8.G*"), label("4.A*")],
            ["Tone 1 D2", "Tone 8 G*", "Tone 4 A*"]
        );
        let mut custom = Tone::named("8.G").unwrap().clone();
        for (name, want) in [("2", "Tone 2"), ("Irish", "Irish"), ("2.", "Tone 2"), (".x", ".x")] {
            custom.name = name.to_string();
            assert_eq!(custom.label(), want);
        }
    }

    #[test]
    fn tone_as_a_line_of_notes() {
        let parsed = neuma::parse(&Tone::named("8.G").unwrap().gabc());
        assert!(parsed.diagnostics.iter().all(|d| d.severity != neuma::Severity::Error));
        // Every built-in tone reads as GABC with no errors, and has no words.
        for t in Tone::builtin() {
            let parsed = neuma::parse(&t.gabc());
            assert!(
                parsed.diagnostics.iter().all(|d| d.severity != neuma::Severity::Error),
                "{}",
                t.name
            );
            assert!(
                parsed
                    .score
                    .syllables
                    .iter()
                    .all(|s| matches!(s.text.plain().trim(), "" | "*" | "†")),
                "{}",
                t.name
            );
            let hollow = parsed
                .score
                .syllables
                .iter()
                .flat_map(|s| &s.notation)
                .filter(|f| matches!(f, neuma::score::Figure::Note(n) if n.cavum))
                .count();
            let open = [&t.flex, &t.mediant, &t.termination]
                .iter()
                .flat_map(|c| &c.slots)
                .filter(|s| matches!(s, Slot::Open(_)))
                .count();
            assert_eq!(hollow, open, "{}", t.name);
            // One acute accent above each accent slot, and nothing else carries one.
            let accents = parsed
                .score
                .syllables
                .iter()
                .flat_map(|s| &s.notation)
                .filter(|f| matches!(f, neuma::score::Figure::Note(n) if n.above_sign == Some(1)))
                .count();
            assert_eq!(
                accents,
                t.flex.accents() + t.mediant.accents() + t.termination.accents(),
                "{}",
                t.name
            );
        }
    }

    #[test]
    fn custom_flex_lead_follows_the_intonation() {
        let t = Tone::parse("name: mine\nmediant: f g hr 'g hr h\ntermination: hr g f 'g hr h\nflex: i j hr 'h hr h").unwrap();
        assert!(t.gabc().starts_with("(c4) (f) (g) (i) (j) (h) (hr1) (hr) (h) †(,)"));
    }

    #[test]
    fn an_accent_marks_the_first_note_past_any_alteration() {
        assert_eq!(accented("g"), "gr1");
        assert_eq!(accented("gh"), "gr1h");
        assert_eq!(accented("ixi"), "ixir1");
        assert_eq!(accented("gvFED"), "gr1vFED");
        assert_eq!(accented(""), "");
    }

    #[test]
    fn default_flex_drops_a_step_or_a_third() {
        // Tone 8 recites on do (j in c4): the flex drops a minor third to la.
        assert_eq!(Tone::named("8.G").unwrap().flex.slots[2], Slot::Fixed("h.".into()));
        // Tone 1 recites on la (h in c4): a step to sol.
        assert_eq!(Tone::named("1.D").unwrap().flex.slots[2], Slot::Fixed("g.".into()));
        // Tone 2 recites on fa (h in f3): a third.
        assert_eq!(Tone::named("2.D").unwrap().flex.slots[2], Slot::Fixed("f.".into()));
        // Tone 5 recites on do (h in c3): a third.
        assert_eq!(Tone::named("5.a").unwrap().flex.slots[2], Slot::Fixed("f.".into()));
    }

    #[test]
    fn rejects_bad_tones() {
        assert!(Tone::parse("name: x\nmediant: g h 'k\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("name: x\nclef: c5\nmediant: jr 'k\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("mediant: jr 'k\ntermination: jr 'k j").is_err());
        // Not neumes, a key twice, and a tenor too low for a flex.
        assert!(Tone::parse("name: x\nmediant: a)x(r 'k j\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("name: x\nmediant: hér 'k j\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("name: x\nmediant: jr 'z j\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("name: x\nname: y\nmediant: jr 'k j\ntermination: jr 'k j").is_err());
        assert!(Tone::parse("name: x\nmediant: ar 'b a\ntermination: ar 'b a").is_err());
        assert!(Tone::find(Tone::builtin(), "viii g").is_some_and(|t| t.name == "8.G"));
        let t = Tone::parse("name: mine\nclef: c4\nmediant: f g hr 'g hr h\ntermination: hr g f 'g hr h\nflex: hr 'h hr h").unwrap();
        assert_eq!(
            t.flex.slots,
            [Slot::Accent("h".into()), Slot::Open("h".into()), Slot::Fixed("h".into())]
        );
    }
}
