//! Read arbitrary NMET bytes. A valid table survives conversion to the current format.
#![no_main]

use libfuzzer_sys::fuzz_target;
use neuma::{MetricsTable, TextMeasure, TextStyle};

fuzz_target!(|data: &[u8]| {
    let Ok(table) = MetricsTable::from_bytes(data) else { return };
    let copy = MetricsTable::from_bytes(&table.to_bytes()).unwrap();
    assert_eq!(copy, table);
    for flags in 0..8 {
        let style = TextStyle {
            italic: flags & 1 != 0,
            bold: flags & 2 != 0,
            small_caps: flags & 4 != 0,
            ..TextStyle::REGULAR
        };
        assert_eq!(table.has_face(style), copy.has_face(style));
        let measure = |t: &MetricsTable| t.advance("AV Té æ Œ 𝄞", style).to_bits();
        assert_eq!(measure(&table), measure(&copy));
    }
});
