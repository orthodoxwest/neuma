//! `neuma-metrics --regular R.otf [--italic I.otf] [--bold B.otf] [--bold-italic BI.otf] -o OUT`
//!
//! Shapes every character, and every pair of characters lyrics are likely to set, with the
//! features renderers use for lyrics (`font-variant-ligatures: none`, kerning on), and writes
//! a neuma metrics table.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use neuma::metrics::{FaceMetrics, MetricsTable};
use rustybuzz::{Feature, UnicodeBuffer, ttf_parser::Tag};
use sha2::{Digest, Sha256};

/// Characters to record advances for, when the font has them.
fn coverage() -> impl Iterator<Item = char> {
    let ranges = [
        (0x20, 0x7E),
        (0xA0, 0x24F),
        (0x300, 0x36F),
        // Greek, with its accented letters, and Cyrillic, which some chant texts use.
        (0x370, 0x45F),
        (0x1F00, 0x1FFF),
        (0x1E00, 0x1EFF),
        (0x2010, 0x205E),
        (0x2070, 0x209F),
        (0x2100, 0x2135),
        (0x2190, 0x2195),
    ];
    ranges
        .into_iter()
        .flat_map(|(a, b)| (a..=b).filter_map(char::from_u32))
        .chain(['−', '✝', '✠'])
}

/// Characters to measure kerning between: letters, digits and punctuation common in lyrics.
fn kerning_set(face: &rustybuzz::Face) -> Vec<char> {
    let mut out: Vec<char> = (0x21u32..=0x7E)
        .chain(0xC0..=0xFF)
        .chain([0x152, 0x153, 0x1FC, 0x1FD, 0x2019, 0x201C, 0x201D, 0x2018])
        .filter_map(char::from_u32)
        .filter(|c| face.glyph_index(*c).is_some())
        .collect();
    out.push(' ');
    out
}

/// The size of the capital a browser draws for a small capital the font lacks.
const SYNTHETIC_SMALL_CAP: f32 = 0.7;

fn features(small_caps: bool) -> Vec<Feature> {
    let mut f: Vec<Feature> = ["liga", "clig", "dlig", "hlig", "calt"]
        .iter()
        .map(|t| Feature::new(Tag::from_bytes_lossy(t.as_bytes()), 0, ..))
        .collect();
    f.push(Feature::new(Tag::from_bytes(b"kern"), 1, ..));
    if small_caps {
        f.push(Feature::new(Tag::from_bytes(b"smcp"), 1, ..));
    }
    f
}

fn shape(face: &rustybuzz::Face, text: &str, feats: &[Feature]) -> i32 {
    let mut buf = UnicodeBuffer::new();
    buf.push_str(text);
    let out = rustybuzz::shape(face, feats, buf);
    out.glyph_positions().iter().map(|p| p.x_advance).sum()
}

fn build_face(path: &Path, italic: bool, bold: bool) -> Result<FaceMetrics, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let hash: [u8; 32] = Sha256::digest(&data).into();
    let face = rustybuzz::Face::from_slice(&data, 0).ok_or_else(|| format!("{}: not a font", path.display()))?;
    let upem = face.units_per_em() as f32;
    let ascent = face.ascender() as f32 / upem;
    let descent = -(face.descender() as f32) / upem;
    let mut out = FaceMetrics::new(italic, bold, hash, ascent, descent);
    let plain = features(false);
    let smcp = features(true);
    // Without small capitals of its own, a browser draws a capital at this size instead
    // (Chromium's and WebKit's synthesis).
    let has_smcp = face
        .tables()
        .gsub
        .is_some_and(|g| g.features.find(Tag::from_bytes(b"smcp")).is_some());
    for c in coverage() {
        if face.glyph_index(c).is_none() {
            continue;
        }
        let s = c.to_string();
        out.set_advance(c, shape(&face, &s, &plain) as f32 / upem);
        if c.is_lowercase() {
            let em = if has_smcp {
                shape(&face, &s, &smcp) as f32 / upem
            } else {
                SYNTHETIC_SMALL_CAP * shape(&face, &c.to_uppercase().to_string(), &plain) as f32 / upem
            };
            out.set_small_cap(c, em);
        }
    }
    let set = kerning_set(&face);
    let single: Vec<i32> = set.iter().map(|c| shape(&face, &c.to_string(), &plain)).collect();
    let mut pairs = 0;
    for (i, a) in set.iter().enumerate() {
        for (j, b) in set.iter().enumerate() {
            let both = shape(&face, &format!("{a}{b}"), &plain);
            let k = both - single[i] - single[j];
            if k != 0 {
                out.set_kern(*a, *b, k as f32 / upem);
                pairs += 1;
            }
        }
    }
    eprintln!("{}: {pairs} kerning pairs", path.display());
    Ok(out)
}

const USAGE: &str = "usage: neuma-metrics [--regular FILE] [--italic FILE] [--bold FILE] [--bold-italic FILE] -o OUT.nmet
       neuma-metrics --help | --version

Supply at least one OpenType or TrueType font, at most one per face.";

fn usage_error(message: &str) -> ExitCode {
    eprintln!("neuma-metrics: {message}\n{USAGE}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut fonts: Vec<((bool, bool), PathBuf)> = Vec::new();
    let mut out_path: Option<PathBuf> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            return usage_error(&format!("unknown option `{}`", arg.to_string_lossy()));
        };
        let style = match flag {
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("neuma-metrics {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--regular" => Some((false, false)),
            "--italic" => Some((true, false)),
            "--bold" => Some((false, true)),
            "--bold-italic" => Some((true, true)),
            "-o" => None,
            _ => return usage_error(&format!("unknown option `{flag}`")),
        };
        let Some(path) = args
            .next()
            .filter(|p| !p.to_str().is_some_and(|s| s.starts_with('-')))
            .map(PathBuf::from)
        else {
            return usage_error(&format!("{flag} needs a path"));
        };
        if let Some(style) = style {
            if fonts.iter().any(|(s, _)| *s == style) {
                return usage_error(&format!("duplicate {flag}"));
            }
            fonts.push((style, path));
        } else if out_path.replace(path).is_some() {
            return usage_error("duplicate -o");
        }
    }
    let Some(out_path) = out_path else {
        return usage_error("-o OUT is required");
    };
    if fonts.is_empty() {
        return usage_error("at least one font is required");
    }
    // Validate all arguments before reading or shaping any font.
    let mut faces = Vec::new();
    for ((italic, bold), path) in fonts {
        match build_face(&path, italic, bold) {
            Ok(f) => faces.push(f),
            Err(e) => {
                eprintln!("neuma-metrics: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let bytes = MetricsTable { faces }.to_bytes();
    if let Err(e) = std::fs::write(&out_path, &bytes) {
        eprintln!("neuma-metrics: {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    eprintln!("wrote {} ({} bytes)", out_path.display(), bytes.len());
    ExitCode::SUCCESS
}

#[test]
fn office_signs_are_requested_even_when_the_local_font_lacks_them() {
    for c in ['✠', '✝', '−', '⁰', '₉', '←', '↕'] {
        assert!(coverage().any(|ch| ch == c), "{c}");
    }
}
