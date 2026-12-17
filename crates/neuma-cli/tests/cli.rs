//! The `neuma` command's arguments, its diagnostics and its output: help, unknown commands
//! and flags, numeric flags, `--` and `-`, `neuma check` over several files, and write errors.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn neuma() -> Command {
    Command::new(env!("CARGO_BIN_EXE_neuma"))
}

/// Runs `neuma args` with `stdin` as its input (closed after writing). A command that exits
/// without reading it, as a usage error does, may close the pipe first; that is no failure.
fn run(args: &[&str], stdin: &str) -> Output {
    let mut child = neuma()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Err(e) = child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    child.wait_with_output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("neuma-cli-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn golden(name: &str) -> String {
    format!("{}/../neuma/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// Help and the version answer at once, with stdin left open and never written to: a command
/// that read stdin first would wait for it forever.
#[test]
fn help_and_version_never_read_stdin() {
    let cases: &[&[&str]] = &[
        &["--help"],
        &["-h"],
        &["--version"],
        &["render", "--help"],
        &["check", "-h"],
        &["notes", "--version"],
        &["info", "--help"],
        &["psalm", "--help"],
        &["point", "--version"],
        &["tones", "--help"],
        // Help wins over a bad flag before it.
        &["render", "--width", "abc", "--help"],
        // Only the command's own flags take the next argument as their value.
        &["render", "--name", "--help"],
        &["info", "--tone", "-h"],
        &["tones", "--intone", "--help"],
        &["psalm", "--name", "-h", "--version"],
    ];
    for args in cases {
        let mut child = neuma()
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _stdin = child.stdin.take(); // held open until the end of this iteration
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(20) {
                child.kill().ok();
                panic!("neuma {args:?} waited for stdin");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "neuma {args:?}: {}", stderr(&out));
        let text = stdout(&out);
        if args.contains(&"--version") {
            assert_eq!(text, format!("neuma {}\n", env!("CARGO_PKG_VERSION")), "neuma {args:?}");
        } else {
            assert!(text.starts_with("usage: neuma"), "neuma {args:?}: {text}");
        }
    }
}

#[test]
fn unknown_commands_and_flags_are_usage_errors() {
    let cases: &[(&[&str], &str)] = &[
        (&["frobnicate"], "unknown command `frobnicate`"),
        (&["--bogus"], "unknown option `--bogus`"),
        (&["render", "--bogus"], "render: unknown option `--bogus`"),
        (&["check", "-x"], "check: unknown option `-x`"),
        // The layout options don't apply to check.
        (&["check", "--width", "500"], "check: unknown option `--width`"),
        (&["check", "--scale", "8"], "check: unknown option `--scale`"),
        (&["check", "--max-lines", "1"], "check: unknown option `--max-lines`"),
        // Flags that belong to another command.
        (&["info", "--width", "500"], "info: unknown option `--width`"),
        (&["render", "--tone", "8.G"], "render: unknown option `--tone`"),
        (&["point", "--intone", "every"], "point: unknown option `--intone`"),
        (&["notes", "--decorative"], "notes: unknown option `--decorative`"),
        (&["notes", "--crisp-staff"], "notes: unknown option `--crisp-staff`"),
        (&["render", "--metrics", "a", "--font", "google"], "--font and --metrics"),
        (&["notes", "--font", "google", "--metrics", "a"], "--font and --metrics"),
        (&["tones", "extra"], "tones takes no arguments"),
        (&["render", "a.gabc", "b.gabc"], "render takes one file"),
        (&["psalm", "--tone", "8.G", "a.txt", "b.txt"], "psalm takes one file"),
    ];
    for (args, message) in cases {
        let out = run(args, "");
        assert_eq!(out.status.code(), Some(2), "neuma {args:?}");
        let err = stderr(&out);
        assert!(err.contains(message), "neuma {args:?}: {err}");
        assert!(err.contains("usage: neuma"), "neuma {args:?}: {err}");
        assert!(out.stdout.is_empty(), "neuma {args:?}");
    }
}

#[test]
fn flag_values_are_validated() {
    let cases: &[&[&str]] = &[
        &["render", "--width", "abc"],
        &["render", "--width", "-5"],
        &["render", "--width", "0"],
        &["render", "--width", "NaN"],
        &["render", "--width", "inf"],
        &["notes", "--scale", "0"],
        &["notes", "--scale", "-2"],
        &["notes", "--scale", "nan"],
        &["render", "--max-lines", "-1"],
        &["render", "--max-lines", "two"],
        &["render", "--initial", "5"],
        &["render", "--initial", "-1"],
        &["check", "--initial", "x"],
        &["render", "--font", "times"],
        &["render", "--mode-case", "title"],
        &["notes", "--hyphens", "none"],
        &["psalm", "--accents", "some"],
    ];
    let gabc = "(c4) a(f)";
    for args in cases {
        let out = run(args, gabc);
        assert_eq!(out.status.code(), Some(2), "neuma {args:?}");
        let err = stderr(&out);
        let (flag, v) = (args[1], args[2]);
        assert!(
            err.contains(&format!("neuma: {flag} takes")) && err.contains(&format!("`{v}`")),
            "neuma {args:?}: {err}"
        );
        assert!(out.stdout.is_empty(), "neuma {args:?}");
    }
}

/// The width and scale have upper bounds, so the output stays finite.
#[test]
fn width_and_scale_are_bounded() {
    for (flag, ok, too_big, max) in [("--width", "1000000", "1000001", "1000000"), ("--scale", "1000", "1000.5", "1000")] {
        let out = run(&["render", flag, too_big], "(c4) a(f)");
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(stderr(&out).contains(&format!(" {max}, not `{too_big}`")), "{}", stderr(&out));
        let out = run(&["render", "--width", "1000000", flag, ok], "(c4) a(f) b(g) c(h) (::)");
        assert!(out.status.success(), "{flag}: {}", stderr(&out));
        let svg = stdout(&out);
        assert!(!svg.contains("inf") && !svg.contains("NaN"), "{flag}");
    }
}

/// The scale has a lower bound too, with an error that says so.
#[test]
fn scale_has_a_lower_bound() {
    for v in ["0.009", "0.001", "1e-30"] {
        let out = run(&["render", "--scale", v], "(c4) a(f)");
        assert_eq!(out.status.code(), Some(2), "{v}");
        assert!(
            stderr(&out).contains(&format!("--scale takes a number of pixels from 0.01 to 1000, not `{v}`")),
            "{}",
            stderr(&out)
        );
    }
    let out = run(&["render", "--scale", "0.01"], "(c4) a(f) (::)");
    assert!(out.status.success(), "{}", stderr(&out));
}

/// `point` words an unsure half-verse as `psalm` does.
#[test]
fn point_words_unsure_pointing_as_psalm_does() {
    let text = "Blessed is the man that hath not walked in the counsel of the ungodly * nor stood in the way of sinners\n";
    let point = stderr(&run(&["point", "--tone", "1.D"], text));
    let psalm = stderr(&run(&["psalm", "--tone", "1.D"], text));
    assert!(point.contains("point::unsure: pointed automatically, but only "), "{point}");
    let unsure = |s: &str| {
        s.lines()
            .filter(|l| l.contains("point::unsure"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(unsure(&point), unsure(&psalm));
}

/// A failed write to stderr is no panic.
#[cfg(target_os = "linux")]
#[test]
fn stderr_write_errors_are_no_panic() {
    let full = || std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
    let out = neuma()
        .args(["render", "--scale", "0"])
        .stdin(Stdio::null())
        .stderr(full())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = neuma().args(["check", "/nonexistent.gabc"]).stderr(full()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn flags_without_a_value_are_usage_errors() {
    for flag in [
        "--width",
        "--scale",
        "--initial",
        "--font",
        "--max-lines",
        "--metrics",
        "--mode-case",
        "--hyphens",
    ] {
        let out = run(&["render", flag], "(c4) a(f)");
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(
            stderr(&out).contains(&format!("neuma: {flag} needs a value")),
            "{flag}: {}",
            stderr(&out)
        );
    }
    for flag in ["--tone", "--tone-file", "--name", "--intone", "--accents", "--metrics"] {
        let out = run(&["psalm", flag], "");
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(
            stderr(&out).contains(&format!("neuma: {flag} needs a value")),
            "{flag}: {}",
            stderr(&out)
        );
    }
}

/// Valid flags still take effect, from a file or from stdin.
#[test]
fn valid_flags_render() {
    let file = golden("adoro-te.gabc");
    let src = std::fs::read_to_string(&file).unwrap();
    let narrow = run(
        &[
            "render",
            "--width",
            "400",
            "--scale",
            "8",
            "--initial",
            "2",
            "--max-lines",
            "1",
            &file,
        ],
        "",
    );
    assert!(narrow.status.success(), "{}", stderr(&narrow));
    assert!(stdout(&narrow).starts_with("<svg"));
    let piped = run(
        &[
            "render",
            "--width",
            "400",
            "--scale",
            "8",
            "--initial",
            "2",
            "--max-lines",
            "1",
            "-",
        ],
        &src,
    );
    assert_eq!(narrow.stdout, piped.stdout);
    let default = run(&["render"], &src);
    assert!(default.status.success());
    assert_ne!(narrow.stdout, default.stdout);
}

#[test]
fn check_takes_several_files() {
    let dir = scratch("check");
    let warn = dir.join("warn.gabc");
    let bad = dir.join("bad.gabc");
    let clean = dir.join("clean.gabc");
    std::fs::write(&warn, "name: A;\n%%\n(c4) Al-(f)le(gf)lú(gh)ia.(g.) (::)\n").unwrap();
    std::fs::write(&bad, "(c4) a(f\n").unwrap();
    std::fs::write(&clean, "(c4) a(f) (::)\n").unwrap();
    let (warn, bad, clean) = (warn.to_str().unwrap(), bad.to_str().unwrap(), clean.to_str().unwrap());

    let out = run(&["check", warn, clean], "");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "{warn}:3:8: warning: gabc::hyphen-in-syllable: a hyphen at the end of a syllable prints in addition to the hyphen the engine draws; remove it\n    fix: Remove the hyphen\n"
        )
    );

    let out = run(&["check", warn, bad, clean], "");
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    assert!(text.contains(&format!("{warn}:3:8: warning: gabc::hyphen-in-syllable: ")), "{text}");
    assert!(text.contains(&format!("{bad}:1:7: error: gabc::unclosed-notes: ")), "{text}");
    assert!(text.find(warn).unwrap() < text.find(bad).unwrap(), "in the order given: {text}");

    // A file that can't be read is reported, the others are still checked, and the exit is 2.
    let missing = dir.join("missing.gabc");
    let missing = missing.to_str().unwrap();
    let out = run(&["check", missing, bad], "");
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains(missing));
    assert!(stdout(&out).contains(&format!("{bad}:1:7: error: ")));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn check_reads_stdin_without_files() {
    let out = run(&["check"], "(c4) a(f\n");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).starts_with("<stdin>:1:7: error: gabc::unclosed-notes: "),
        "{}",
        stdout(&out)
    );
    let out = run(&["check", "-"], "(c4) a(f) (::)\n");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "");
}

/// The diagnostics are in order of position, whatever order the engine found them in.
#[test]
fn check_sorts_by_position() {
    // Engraving finds the first diagnostic (synthetic bold) after parsing
    // both translations, so sorting has to move it ahead of them.
    let out = run(&["check"], "(c4) <b>Ky</b>(g)ri[Lord](h)\ne[mercy](g) (::)");
    let positions: Vec<(usize, usize)> = stdout(&out)
        .lines()
        .filter(|l| !l.starts_with(' '))
        .map(|l| {
            let mut parts = l.split(':').skip(1).map(|n| n.parse::<usize>().unwrap());
            (parts.next().unwrap(), parts.next().unwrap())
        })
        .collect();
    assert!(positions.len() > 2, "{}", stdout(&out));
    assert!(positions.is_sorted(), "{positions:?}");
}

/// A byte-order mark at the start isn't a column, as in editors; a tab and an accented
/// letter are one each.
#[test]
fn columns_count_characters() {
    let out = run(&["check"], "\u{feff}(c4) a(f\n");
    assert!(stdout(&out).starts_with("<stdin>:1:7: error: "), "{}", stdout(&out));
    let out = run(&["check"], "(c4)\tá(f\n");
    assert!(stdout(&out).starts_with("<stdin>:1:7: error: "), "{}", stdout(&out));
}

/// psalm and point report on stderr in check's form.
#[test]
fn psalm_and_point_report_like_check() {
    let out = run(&["psalm", "--tone", "8.G"], "");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stderr(&out), "<stdin>:1:1: warning: apply::empty: there is no verse to sing\n");
    let out = run(&["point", "--tone", "8.G", "-"], "");
    assert!(out.stdout.is_empty());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// `--` ends the options, so a file may start with `-`; `-` is stdin wherever a file is read.
#[test]
fn double_dash_and_stdin() {
    let dir = scratch("dash");
    std::fs::write(dir.join("-x.gabc"), "(c4) a(f\n").unwrap();
    let out = neuma().current_dir(&dir).args(["check", "--", "-x.gabc"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("-x.gabc:1:7: error: "), "{}", stdout(&out));
    let out = neuma().current_dir(&dir).args(["render", "--", "-x.gabc"]).output().unwrap();
    assert!(out.status.success() && stdout(&out).starts_with("<svg"), "{}", stderr(&out));
    // After `--`, `--help` is a file name.
    let out = neuma()
        .current_dir(&dir)
        .args(["render", "--", "--help"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("neuma: --help: "), "{}", stderr(&out));
    std::fs::remove_dir_all(&dir).ok();

    let out = run(&["info", "-"], "name: A;\n%%\n(c4) a(f)\n");
    assert!(stdout(&out).starts_with("{\"file\":\"-\",\"name\":\"A\""), "{}", stdout(&out));
    let out = run(&["point", "--tone", "8.G", "-"], "Blessed is the man * that hath not walked\n");
    assert!(out.status.success() && !out.stdout.is_empty(), "{}", stderr(&out));
}

/// A reader that stops early ends the output quietly; any other write error is reported.
#[test]
fn write_errors() {
    let file = golden("text-styles.gabc");
    let files = vec![file.as_str(); 500];
    let mut child = neuma()
        .arg("check")
        .args(&files)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr(&out), "");

    #[cfg(target_os = "linux")]
    {
        let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
        let out = neuma().args(["render", &golden("adoro-te.gabc")]).stdout(full).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(stderr(&out).contains("neuma: can't write to stdout: "), "{}", stderr(&out));
    }
}

/// An argument that isn't UTF-8 is an error, not a panic.
#[cfg(unix)]
#[test]
fn non_utf8_arguments_are_errors() {
    use std::os::unix::ffi::OsStrExt as _;
    let out = neuma()
        .arg("render")
        .arg(std::ffi::OsStr::from_bytes(b"\xff.gabc"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    assert!(err.contains("isn't valid UTF-8") && !err.contains("panicked"), "{err}");
    assert!(err.contains("usage: neuma"), "{err}");
}

const SCORE: &str = "mode: 4;\n%%\n(c4) Al(f)le(g)lu(h)ia(g) (:) A(f)men(g) (::)";

#[test]
fn notes_prints_layout_and_timeline() {
    let out = run(&["notes", "--width", "600", "--mode-case", "upper", "--phrase-lines"], SCORE);
    assert!(out.status.success(), "{}", stderr(&out));
    let page: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(page["width"], 600);
    assert!(page["height"].as_f64().unwrap() > 0.0);
    let notes = page["timeline"]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 6);
    assert_eq!(notes[0]["syllableText"], "Al");
    assert_eq!(notes[0]["line"], 0);
    assert_eq!(notes[5]["line"], 1);
    assert!(notes[5]["start"].as_f64().unwrap() > 0.0);
}

#[test]
fn tones_lists_simple_and_solemn_forms() {
    let out = run(&["tones"], "");
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    for name in ["6.F", "dir", "1.D.solemn"] {
        assert!(
            text.lines()
                .any(|l| l.split_whitespace().next() == Some(name) && l.contains("mediant:") && l.contains("termination:")),
            "{name}"
        );
    }
}

#[test]
fn render_style_and_svg_options() {
    let default = run(&["render"], SCORE);
    let explicit = run(&["render", "--mode-case", "lower", "--hyphens", "gregoriotex"], SCORE);
    assert!(default.status.success());
    assert_eq!(default.stdout, explicit.stdout);
    let plain = stdout(&default);
    assert!(plain.contains(">iv</text>"));
    assert!(!plain.contains("aria-hidden") && !plain.contains("crispEdges"));

    let out = run(
        &["render", "--mode-case", "upper", "--phrase-lines", "--decorative", "--crisp-staff"],
        SCORE,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let svg = stdout(&out);
    assert!(svg.contains(">IV</text>"));
    assert!(svg.contains(r#"aria-hidden="true""#));
    assert!(svg.contains(r#"shape-rendering="crispEdges""#));
    assert_eq!(plain.matches("neuma-clef").count(), 1);
    assert_eq!(svg.matches("neuma-clef").count(), 2);

    let every = run(&["render", "--hyphens", "every"], SCORE);
    assert!(every.status.success(), "{}", stderr(&every));
    assert!(stdout(&every).matches("neuma-hyphen").count() > plain.matches("neuma-hyphen").count());
}

#[test]
fn custom_metrics_match_the_same_builtin_table() {
    let dir = scratch("metrics");
    let path = dir.join("lyrics.nmet");
    let bytes = include_bytes!("../../neuma/fonts/eb-garamond-12.bin");
    std::fs::write(&path, bytes).unwrap();
    let file = path.to_str().unwrap();
    for cmd in ["render", "notes"] {
        let custom = run(&[cmd, "--metrics", file], SCORE);
        assert!(custom.status.success(), "{}", stderr(&custom));
        assert_eq!(custom.stdout, run(&[cmd, "--font", "eb-garamond-12"], SCORE).stdout);
        assert_ne!(custom.stdout, run(&[cmd], SCORE).stdout);
    }
    let text = "Praise the Lord * Praise the Lord";
    let custom = run(&["psalm", "--tone", "8.G", "--metrics", file], text);
    assert!(custom.status.success(), "{}", stderr(&custom));
    assert_eq!(custom.stdout, run(&["psalm", "--tone", "8.G"], text).stdout);

    let checked = run(&["check", "--metrics", file], SCORE);
    assert!(checked.status.success(), "{}", stderr(&checked));

    // Psalm engraving uses the supplied faces even though GABC itself carries no widths.
    let mut italic_only = neuma::MetricsTable::from_bytes(bytes).unwrap();
    italic_only.faces.retain(|face| face.italic);
    std::fs::write(&path, italic_only.to_bytes()).unwrap();
    let synthetic = run(&["psalm", "--tone", "8.G", "--metrics", file], text);
    assert!(synthetic.status.success() && stderr(&synthetic).contains("text::synthetic-face"));
    assert_eq!(synthetic.stdout, custom.stdout);

    std::fs::write(&path, b"not a table").unwrap();
    for cmd in ["render", "notes", "psalm"] {
        let out = run(&[cmd, "--metrics", file], "");
        assert_eq!(out.status.code(), Some(2));
        assert!(stderr(&out).contains(file) && stderr(&out).contains("not a neuma metrics table"));
        assert!(out.stdout.is_empty());
    }
    std::fs::remove_dir_all(dir).unwrap();
    let missing = run(&["notes", "--metrics", file], SCORE);
    assert_eq!(missing.status.code(), Some(2));
    assert!(stderr(&missing).contains(file) && missing.stdout.is_empty());
}

#[test]
fn psalm_accents_and_display() {
    let text = "1 Know this also, that the Lord hath chosen to · himsélf † the man that is · gódly * when I call upon the Lord, · hé will hear me.";
    let gabc = run(&["psalm", "--tone", "8.G", "--accents", "outside-flex"], text);
    assert!(gabc.status.success(), "{}", stderr(&gabc));
    let score = stdout(&gabc);
    assert!(
        score.contains("self(") && score.contains("gód(") && score.contains("hé("),
        "{score}"
    );
    for (accents, expected) in [
        ("all", text.to_owned()),
        ("outside-flex", text.replace("himsélf", "himself")),
        ("none", text.replace('é', "e").replace('ó', "o")),
    ] {
        let verses = format!("{text}\n{}", text.replacen('1', "2", 1));
        let out = run(&["psalm", "--tone", "8.G", "--accents", accents, "--display"], &verses);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(
            stdout(&out).replace('\u{a0}', " "),
            format!("{expected}\n{}\n", expected.replacen('1', "2", 1))
        );
    }
    // Rubrics keep their brackets in plain-text display output, and GABC-only flags are rejected.
    let rubric = run(
        &["psalm", "--tone", "8.G", "--display"],
        "1 [Stand.] Praise the Lord * all ye nations.",
    );
    assert!(rubric.status.success(), "{}", stderr(&rubric));
    assert!(stdout(&rubric).contains("[Stand.]"), "{}", stdout(&rubric));
    assert_eq!(
        run(&["psalm", "--tone", "8.G", "--display", "--name", "Ps 116"], "").status.code(),
        Some(2)
    );
    assert_eq!(
        run(&["psalm", "--tone", "8.G", "--display", "--metrics", "x.nmet"], "")
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn strict_pointing_preserves_output_and_fails_only_when_unsure() {
    let args = ["point", "--tone", "8.G", "--strict"];
    let empty = run(&args, "");
    assert!(empty.status.success() && empty.stdout.is_empty() && empty.stderr.is_empty());
    let sure = run(&args, "Praise the Lord * Praise the Lord");
    assert!(sure.status.success() && !stderr(&sure).contains("point::unsure"));
    assert!(stdout(&sure).contains("Lórd"));

    let text = "O praise the Lord, all ye heathen * praise him, all ye nations.";
    let normal = run(&args[..3], text);
    let strict = run(&args, text);
    assert!(normal.status.success());
    assert_eq!(strict.status.code(), Some(1));
    assert!(stderr(&strict).contains("point::unsure"));
    assert_eq!(strict.stdout, normal.stdout);
    assert_eq!(strict.stderr, normal.stderr);
}
