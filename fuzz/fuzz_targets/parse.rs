//! The GABC parser and the catalogue summary: any text parses without panicking, and every
//! diagnostic points inside the source.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let parsed = neuma::parse(src);
    for d in &parsed.diagnostics {
        assert!(
            d.span.start <= d.span.end && src.is_char_boundary(d.span.start) && src.is_char_boundary(d.span.end),
            "{d}"
        );
        if let Some(fix) = &d.fix {
            assert!(src.get(fix.span.clone()).is_some(), "{fix:?}");
            assert!(fix.apply(src).is_some(), "{fix:?}");
        }
    }
    let _ = neuma::summarize(src);
});
