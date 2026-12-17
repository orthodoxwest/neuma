#![cfg(feature = "font-google")]

//! Nothing collides: no note, stem or ledger line over a lyric's letters, and no ink off the
//! page. Letters are boxed by their advances and a height per kind of letter, which is
//! cruder than their outlines (`crates/neuma-metrics/examples/collisions.rs` uses those, over
//! a whole corpus) but needs no font file.

use std::path::Path;

use neuma::glyphs::{GlyphId, UNITS_PER_SPACE};
use neuma::{Hyphens, Initial, Ink, Item, LyricFont, StyleOptions, TextMeasure, TextRole, parse};

fn scores() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut out: Vec<(String, String)> = ["golden", "corpus"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join(d)).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "gabc"))
        .map(|p| (p.display().to_string(), std::fs::read_to_string(&p).unwrap()))
        .collect();
    // Notes under the staff over letters of every height, and a tall initial over them.
    out.push((
        "low notes".into(),
        "(c4) Lá(b)l(a)ti(b)ò(c)nem(a) Ál(b)tí(a)ssi(b)mi(a) (,) ge(bab)ni(a)tus(b.) (::)".into(),
    ));
    // Initials with tails over a second line that starts high (GregoBase 14123 and 6402).
    out.push((
        "q tail".into(),
        "mode: 4;\n%%\n(c2)Quem(dv) quǽ(cb)ri(cd)tis(d) in(c) se(e)púl(fgf~)chro(edf) chri(d)stí(cb)co(cd)le.(d.) (:) Je(cd)sum(d) Na(c)za(ev)ré(fg)num(f) cru(fe)ci(d)fí(ed)xum(cd,) o(cf) cæ(f)lí(ed)co(cd)læ.(d.) (::)".into(),
    ));
    out.push((
        "j tail".into(),
        "%%\n(c2) Jo(cfe)seph,(f) (::) fi(g)li(f) Da(df)vid,(f) (;) no(f)li(f) ti(e)mé(c!dfd)re(efe) (;1) ac(ef)cí(gh)pe(g)re(ghg) Ma(f)rí(d)am(c) cón(d)ju(f)gem(e) tu(c)am:(c) (::)".into(),
    ));
    // Dotted notes before a neighbour on the next pitch up, the same pitch and two up, each
    // from a line and from a space (Ite VIII, `h.iv`, put the dot under the `i`).
    out.push((
        "dotted neighbours".into(),
        "(c3) I(gxd!fgh)te,(h.ivHGh.kvIH'Ghih.) (,) mis(e')sa(e) est.(d.) (::) a(g.hv)b(h.iv)c(g.gv)d(h.hv)e(g.iv)f(h.jv)g(fv.ff)h(g.h)i(h.i) (::)".into(),
    ));
    out.push((
        "descenders over high notes".into(),
        "(c4) A(g) gjpqy(g) (z) a(m) b(m) c(m) (::)".into(),
    ));
    out.push((
        "tail over text".into(),
        "(c4) Qui(g) (z) est(g) (z) hic(g) (z) rex(g) (::z) Amen()".into(),
    ));
    out.push((
        "annotations and cautionaries".into(),
        "initial-style: 2;\n%%\n(c4) Qui(g) gjpqy(h) (z) <alt><i>Hígh</i></alt>a(pr1_1) <alt>gyp</alt>b(mx?m) c(ay?a) d(g#?g) (c3) eli~son(a) (::)".into(),
    ));
    out.push((
        "joined heads, signs and euouae".into(),
        "(c4) a(g@gi@f) b(@[gihg]) c(goh@h) d(gqi) e(gWh) f(aO) g(g_0_1.0.1) h(h_3g_5) i(f_4) (z) <eu>E(h)u(g)o(h)u(h)a(g)e(g)</eu> (::)"
            .into(),
    ));
    out.sort();
    out
}

/// How high a letter reaches above the baseline, in ems: generous for each kind.
fn top(c: char) -> f32 {
    match c {
        'a' | 'c' | 'e' | 'g' | 'm' | 'n' | 'o' | 'q' | 'r' | 's' | 'u' | 'v' | 'w' | 'x' | 'y' | 'z' | 'æ' | 'œ' => 0.45,
        '-' | '.' | ',' | ' ' => 0.3,
        c if c.is_ascii() => 0.73,
        c if c.is_lowercase() => 0.7,
        _ => 0.88,
    }
}

type Bounds = [f32; 4];

fn overlap(a: Bounds, b: Bounds) -> f32 {
    (a[2].min(b[2]) - a[0].max(b[0])).min(a[3].min(b[3]) - a[1].max(b[1]))
}

// EB Garamond's initial outlines, including how far a Q runs past its advance.
fn initial_reach(c: char) -> (f32, f32) {
    match c {
        'Q' => (0.25, 0.13),
        'J' => (0.21, 0.0),
        'g' | 'j' | 'p' | 'q' | 'y' => (0.3, 0.0),
        _ => (0.02, 0.0),
    }
}

fn check(list: &neuma::DisplayList, metrics: &impl TextMeasure, ctx: &str) {
    let sp = list.staff_space;
    let mut ink = Vec::new();
    let mut letters = Vec::new();
    let mut advances = Vec::new();
    for (index, item) in list.items.iter().enumerate() {
        match item {
            Item::Glyph {
                glyph, x, y, scale, role, ..
            } => {
                let (a, b, c, d) = GlyphId::from_id(*glyph).unwrap().ink();
                let k = scale * UNITS_PER_SPACE;
                ink.push((*role, [x + a * k, y + b * k, x + c * k, y + d * k]));
            }
            Item::Rect { x, y, w, h, role, .. } => ink.push((*role, [*x, *y, x + w, y + h])),
            Item::Text {
                x,
                baseline,
                size,
                runs,
                role,
                ..
            } => {
                let mut pen = *x;
                for r in runs {
                    advances.clear();
                    metrics.prefix_advances(&r.text, r.style, &mut advances);
                    assert_eq!(advances.len(), r.text.chars().count());
                    let start = pen;
                    for (c, advance) in r.text.chars().zip(&advances) {
                        let left = pen;
                        pen = start + advance * size;
                        let (height, depth, tail) = if *role == TextRole::Initial {
                            let (depth, tail) = initial_reach(c);
                            (0.65, depth, tail)
                        } else {
                            let depth = if "gjpqy".contains(c) { metrics.vertical(r.style).1 } else { 0.0 };
                            (top(c), depth, 0.0)
                        };
                        let bounds = [left, baseline - height * size, pen + tail * size, baseline + depth * size];
                        assert!(
                            left >= -0.1 * sp && bounds[2] <= list.width + 0.1 * sp,
                            "{ctx}: {c:?} at {bounds:?} outside width {}",
                            list.width
                        );
                        assert!(
                            bounds[1] >= -0.1 * sp && bounds[3] <= list.height + 0.1 * sp,
                            "{ctx}: {c:?} at {bounds:?} outside height {}",
                            list.height
                        );
                        if !c.is_whitespace() {
                            letters.push((index, *role, c, bounds));
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    for &(role, b) in &ink {
        let inside = b[0] >= -0.1 * sp && b[1] >= -0.1 * sp && b[2] <= list.width + 0.1 * sp && b[3] <= list.height + 0.1 * sp;
        assert!(inside, "{ctx}: {role:?} at {b:?} off a {} x {} page", list.width, list.height);
        if matches!(role, Ink::Mora | Ink::Accidental | Ink::Bar | Ink::Clef) {
            for &(other, n) in &ink {
                if other == Ink::Note {
                    assert!(overlap(b, n) <= 0.05 * sp, "{ctx}: {role:?} {b:?} under note {n:?}");
                }
            }
        }
    }
    for (i, &(item, role, c, l)) in letters.iter().enumerate() {
        for &(music, b) in &ink {
            assert!(
                overlap(l, b) <= 0.05 * sp,
                "{ctx}: {role:?} {c:?} at {l:?} under {music:?} at {b:?}"
            );
        }
        for &(other, r, d, b) in &letters[..i] {
            if item != other {
                assert!(
                    overlap(l, b) <= 0.05 * sp,
                    "{ctx}: {role:?} {c:?} at {l:?} under {r:?} {d:?} at {b:?}"
                );
            }
        }
    }
}

#[test]
fn music_and_text_clear_their_neighbours_and_stay_on_the_page() {
    let metrics = LyricFont::Google.metrics();
    let styles = [
        ("default", StyleOptions::default()),
        ("phrase", StyleOptions::default().with_phrase_lines(true)),
        ("hyphens", StyleOptions::default().with_hyphens(Hyphens::EverySyllable)),
        ("close lyrics", StyleOptions::default().with_lyric_drop(2.7)),
        ("two lines", StyleOptions::default().with_initial(Initial::Lines(2))),
        ("three lines", StyleOptions::default().with_initial(Initial::Lines(3))),
        ("four lines", StyleOptions::default().with_initial(Initial::Lines(4))),
    ];
    for (name, src) in scores() {
        let score = parse(&src).score;
        for (label, style) in &styles {
            let eng = score.engrave(metrics, style);
            let phone = (33..=42).map(|spaces| spaces as f32 * neuma::LayoutOptions::default().scale);
            for width in phone.chain([180.0, 220.0, 260.0, 300.0, 500.0, 800.0, 1200.0]) {
                check(&eng.layout(width).display(), metrics, &format!("{name} at {width} ({label})"));
            }
        }
    }
}
