//! Exercise both parsers independently so even an invalid tone reaches the pointer and setter.
#![no_main]

use libfuzzer_sys::fuzz_target;
use neuma_tones::{PsalmDisplay, PsalmOptions, Tone, point, psalm};

fuzz_target!(|src: &str| {
    let parsed = Tone::parse(src);
    let tone = parsed.as_ref().unwrap_or_else(|_| Tone::named("8.G").unwrap());
    // point, psalm and PsalmDisplay each call the private Pointed::parse.
    let _ = point(src, tone);
    let options = PsalmOptions::default();
    let _ = psalm(src, tone, &options);
    let _ = PsalmDisplay::new(src, tone, &options);
});
