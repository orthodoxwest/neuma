//! The shipped EB Garamond 12 table. Expected widths were measured in Chromium with the same
//! OTF files, `font-variant-ligatures: none` and kerning on.

use neuma::score::TextStyle;
use neuma::{MetricsTable, TextMeasure};

const TABLE: &[u8] = include_bytes!("../../neuma/fonts/eb-garamond-12.bin");

#[test]
fn matches_chromium() {
    let t = MetricsTable::from_bytes(TABLE).unwrap();
    assert!(t.has_face(TextStyle::REGULAR));
    assert!(t.has_face(TextStyle {
        italic: true,
        ..TextStyle::REGULAR
    }));
    assert!(!t.has_face(TextStyle {
        bold: true,
        ..TextStyle::REGULAR
    }));
    for (word, em) in [
        ("BEHOLD", 4.0241),
        ("Lift", 1.4611),
        ("office", 2.2131),
        ("AVAWAY", 3.5470),
        ("Wave,", 2.2511),
        ("℣", 0.5981),
    ] {
        let got = t.advance(word, TextStyle::REGULAR);
        assert!((got - em).abs() < 0.001, "{word}: {got} vs {em}");
    }
}

/// The Google Fonts EB Garamond (v33, static 400 instances), which web pages load.
const GOOGLE: &[u8] = include_bytes!("../../neuma/fonts/eb-garamond-google.bin");

#[test]
fn google_table_matches_chromium() {
    let t = MetricsTable::from_bytes(GOOGLE).unwrap();
    assert!(t.has_face(TextStyle::REGULAR));
    for (word, em) in [
        ("BEHOLD", 4.0620),
        ("Lift", 1.4611),
        ("office", 2.2231),
        ("AVAWAY", 3.6270),
        ("Wave,", 2.2281),
        ("cleanse", 2.6770),
        ("ledge", 1.9511),
    ] {
        let got = t.advance(word, TextStyle::REGULAR);
        assert!((got - em).abs() < 0.001, "{word}: {got} vs {em}");
    }
}

#[test]
fn garamond_12_extended_lyrics_and_signs() {
    assert_eq!(&TABLE[..6], b"NMET\x02\x00");
    let t = MetricsTable::from_bytes(TABLE).unwrap();
    for (text, regular, italic) in [
        ("Ź", 0.603, 0.636),
        ("Ḁ", 0.692, 0.772),
        ("Ω", 0.830, 0.770),
        ("ἀ", 0.502, 0.562),
        ("Ж", 0.958, 0.948),
        ("⁴", 0.300, 0.278),
        ("←", 1.000, 1.000),
        ("↕", 0.438, 0.438),
        ("−", 0.600, 0.600),
        ("†", 0.440, 0.407),
    ] {
        assert_eq!(t.advance(text, TextStyle::REGULAR), regular, "{text}");
        assert_eq!(
            t.advance(
                text,
                TextStyle {
                    italic: true,
                    ..TextStyle::REGULAR
                }
            ),
            italic,
            "{text}"
        );
    }
    assert_eq!(t.advance("℣", TextStyle::REGULAR), 0.598);
    assert_eq!(t.advance("℟", TextStyle::REGULAR), 0.619);
    // Neither OTF contains these crosses. Both use the documented missing-glyph width.
    for face in &t.faces {
        assert_eq!(face.advance("✠", false), 0.5);
        assert_eq!(face.advance("✝", false), 0.5);
        assert_ne!(face.advance("ź", true), face.advance("ź", false));
    }
}
