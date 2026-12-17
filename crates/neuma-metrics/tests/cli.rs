//! Exercise the installed command's argument handling and table writer.

use std::fs;
use std::path::Path;
use std::process::Command;

use neuma::{MetricsTable, TextMeasure, score::TextStyle};

fn metrics() -> Command {
    Command::new(env!("CARGO_BIN_EXE_neuma-metrics"))
}

#[test]
fn help_and_version() {
    for flag in ["--help", "-h", "--version", "-V"] {
        let out = metrics().arg(flag).output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{flag}");
        let text = String::from_utf8(out.stdout).unwrap();
        if matches!(flag, "-h" | "--help") {
            assert!(text.starts_with("usage: neuma-metrics") && text.contains("--regular"));
        } else {
            assert_eq!(text, format!("neuma-metrics {}\n", env!("CARGO_PKG_VERSION")));
        }
    }
}

#[test]
fn usage_errors_precede_font_io() {
    let cases: &[(&[&str], &str)] = &[
        (&["-o", "out.nmet"], "at least one font"),
        (&["--regular", "a", "--regular", "b", "-o", "out.nmet"], "duplicate --regular"),
        (
            &["--bold-italic", "a", "--bold-italic", "b", "-o", "out.nmet"],
            "duplicate --bold-italic",
        ),
        (&["--regular", "a"], "-o OUT is required"),
        (&["--italic", "-o", "out.nmet"], "--italic needs a path"),
        (&["--regular", "a", "-o"], "-o needs a path"),
        (&["--regular", "a", "-o", "a.nmet", "-o", "b.nmet"], "duplicate -o"),
        (&["--unknown"], "unknown option"),
    ];
    let dir = std::env::temp_dir().join(format!("neuma-metrics-usage-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (args, message) in cases {
        let out = metrics().current_dir(&dir).args(*args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains(message) && err.contains("usage: neuma-metrics"), "{err}");
        assert!(out.stdout.is_empty() && !dir.join("out.nmet").exists());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unreadable_and_invalid_fonts() {
    let dir = std::env::temp_dir().join(format!("neuma-metrics-errors-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("invalid.otf"), b"invalid font").unwrap();
    for path in ["missing.otf", "invalid.otf"] {
        let out = metrics()
            .current_dir(&dir)
            .args(["--regular", path, "-o", "out.nmet"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains(path), "{err}");
        if path == "invalid.otf" {
            assert!(err.contains("not a font"), "{err}");
        }
        assert!(!dir.join("out.nmet").exists());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn installed_garamond_round_trip() {
    let font = Path::new("/usr/share/fonts/opentype/ebgaramond/EBGaramond12-Regular.otf");
    if !font.is_file() {
        return;
    }
    let path = std::env::temp_dir().join(format!("neuma-metrics-{}.nmet", std::process::id()));
    let out = metrics().arg("--regular").arg(font).arg("-o").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    let table = MetricsTable::from_bytes(&bytes).unwrap();
    assert_eq!(table.faces.len(), 1);
    assert!(table.has_face(TextStyle::REGULAR));
    assert_eq!(table.to_bytes(), bytes);
    let shipped = MetricsTable::from_bytes(include_bytes!("../../neuma/fonts/eb-garamond-12.bin")).unwrap();
    if table.faces[0].sha256 == shipped.faces[0].sha256 {
        assert_eq!(table.faces[0], shipped.faces[0]);
    }
}
