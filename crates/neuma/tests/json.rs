#![cfg(feature = "json")]

use neuma::{Chant, json};

#[path = "support/json.rs"]
mod strict;

#[test]
fn checks_the_grammar_inside_containers() {
    strict::check(r#" {"a": [-0.1E+3, {}, null, true, false, "\u00e9\t\"\\"]} "#);
    for bad in [
        "",
        "[1,]",
        r#"{"a":2,}"#,
        "{a:1}",
        r#"{"a" 1}"#,
        "[1 2]",
        "[}",
        "true false",
        "NaN",
        "-Infinity",
        "Infinity",
        "01",
        "+4",
        "1.",
        "2e-",
        r#""\q""#,
        r#""\u0abc\u0x00""#,
        "\"\n\"",
        "\u{a0}null",
    ] {
        assert!(!strict::valid(bad), "{bad:?}");
    }
}

#[test]
fn every_json_writer_emits_a_complete_value() {
    for src in [
        "",
        "name: \"Dó\" \\ 𝄞;\nmode: 8.G;\n%%\n(c4) Kŷ-(g)ri(hi) *() <i>e</i>(h.) (::) Amen()",
        "(c4) a\0\u{1f}(g) b(Q)",
        "(c4) <alt><b>2.</b></alt>a~b(g@h) (c3) <eu>e(gx?gO)u(fWi_0_1.0.1)</eu> (::)",
        include_str!("corpus/psalm-134.gabc"),
    ] {
        let chant = Chant::new(src);
        let layout = chant.layout(220.0);
        let timeline = layout.timeline();
        fn check(write: impl FnOnce(&mut String)) {
            let mut out = String::new();
            write(&mut out);
            strict::check(&out);
        }
        check(|s| json::summary(s, &chant.summary()));
        for utf16 in [None, Some(chant.utf16())] {
            check(|s| json::diagnostics(s, chant.diagnostics(), utf16));
            check(|s| json::timeline(s, &timeline, utf16));
            for map in [None, Some(&timeline)] {
                check(|s| json::layout(s, layout.size(), map, utf16));
            }
        }
        // The source map is serialized one element at a time.
        let map = layout.source_map();
        for element in map.notes.iter().chain(&map.bars).chain(&map.syllables) {
            check(|s| json::element(s, element, chant.utf16()));
        }
    }
}
