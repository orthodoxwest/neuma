//! `neuma render | check | notes | info | psalm | point | tones`: the engine from the command line.

use std::io::{Read as _, Write as _};
use std::process::ExitCode;
use std::sync::Arc;

use neuma::{Chant, ChantOptions, Diagnostic, Hyphens, Initial, LayoutOptions, LyricFont, MetricsTable, ModeCase, Severity, SvgOptions};

const USAGE: &str = "usage: neuma render [LAYOUT] [--decorative] [--crisp-staff] [FILE|-]
       neuma notes  [LAYOUT] [FILE|-]
       neuma check  [--initial LINES] [--font FONT | --metrics FILE.nmet] [FILE...]
       neuma info   [FILE...]
       neuma psalm  [--tone TONE] [--tone-file FILE] [--intone first|every|never] [--name NAME]
                    [--no-auto-point] [--accents all|none|outside-flex] [--display]
                    [--metrics FILE.nmet] [FILE|-]
       neuma point  [--tone TONE] [--tone-file FILE] [--strict] [FILE|-]
       neuma tones
       neuma --help | --version

  render   write SVG to stdout
  notes    print the layout and playback timeline as JSON, as the browser package does
  check    print each file's diagnostics, in order of position, and the fix for each that has
           one; exit 1 if any file has errors
  info     print each score's library entry as one line of JSON, with its file name
  psalm    set psalm text (a verse per line, the mediant marked `*`) to a tone and print it
           as GABC. Half-verses without pointing marks are pointed automatically, unless
           --no-auto-point. Problems go to stderr. Pipe it to `neuma render -` to see it.
  point    print the text with pointing marks added for the tone; half-verses the pointer
           is unsure of are listed on stderr
  tones    list the built-in psalm tones

  psalm and point require --tone or --tone-file. A file alone selects its first tone.
  --display         print pointed psalter text, one verse per line, instead of GABC
  --accents         keep all acute accents (default), none, or only those outside the flex
  --strict          exit 1 also for any point::unsure diagnostic

  LAYOUT options for render and notes
  --width PX        the column width in pixels, above 0 and at most 1000000 (default 800)
  --scale PX        pixels per staff space, from 0.01 to 1000 (default 6)
  --initial LINES   drop-cap height in staves, 0 to 4; 0 for none
                    default auto follows initial-style, falling back to 1
  --max-lines N     keep only the first N lines, as broken for the whole score (an incipit);
                    0 keeps them all; a taller initial keeps its full size
  --font FONT       the EB Garamond the lyrics are measured for: google (Google Fonts,
                    the default) or eb-garamond-12
  --metrics FILE.nmet
                    measure lyrics with a neuma-metrics table instead of --font
                    (psalm checks engraving diagnostics when writing GABC; not with --display)
  --phrase-lines    start a new line at phrase breaks where possible
  --mode-case lower|upper
                    case of generated Roman mode numerals (default lower)
  --hyphens WHERE   gregoriotex (the default): a hyphen only where the notes hold two
                    syllables apart; every: one between every two syllables, centred

  SVG options for render
  --decorative      hide the SVG from assistive technology
  --crisp-staff     request crisp edges for staff and ledger lines

  --                end the options: what follows is a file, even if it starts with -

  A FILE of - means stdin. Without a FILE, every command except tones reads stdin.
  Diagnostics, from check on stdout and from psalm and point on stderr, are lines of
  FILE:LINE:COL: SEVERITY: CODE: MESSAGE. FILE is <stdin> for stdin.
  LINE and COL count from 1, COL in characters (Unicode scalar values; a tab is one), not
  counting a byte-order mark at the start of the file.
  Exit status: 0 on success, 1 for input errors or unsure pointing with --strict,
  2 for usage errors, invalid metrics or files that cannot be read or written.";

const COMMANDS: &[&str] = &["render", "check", "notes", "info", "psalm", "point", "tones"];

/// The largest `--width`: the widest column a layout lays out.
const MAX_WIDTH: f32 = 1.0e6;

/// The smallest `--scale`: below it a score is a speck, and its numbers lose their precision.
const MIN_SCALE: f32 = 0.01;

/// The largest `--scale`.
const MAX_SCALE: f32 = 1000.0;

/// Whether a supported flag takes a value. None means the command does not take it.
fn flag_value(cmd: &str, flag: &str) -> Option<bool> {
    match (cmd, flag) {
        ("render" | "notes" | "check", "--initial" | "--font") => Some(true),
        ("render" | "notes" | "check" | "psalm", "--metrics") => Some(true),
        ("render" | "notes", "--width" | "--scale" | "--hyphens" | "--max-lines" | "--mode-case") => Some(true),
        ("render" | "notes", "--phrase-lines") => Some(false),
        ("render", "--decorative" | "--crisp-staff") => Some(false),
        ("psalm" | "point", "--tone" | "--tone-file") => Some(true),
        ("psalm", "--intone" | "--name" | "--accents") => Some(true),
        ("psalm", "--no-auto-point" | "--display") | ("point", "--strict") => Some(false),
        _ => None,
    }
}

/// Stdout was closed by its reader (`neuma check *.gabc | head`): the output stops quietly.
struct Closed;

/// Writes a line to stdout. A closed pipe returns [`Closed`]; any other write error (a full
/// disk) is reported and exits with status 2.
fn emit(args: std::fmt::Arguments<'_>) -> Result<(), Closed> {
    match writeln!(std::io::stdout(), "{args}") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Err(Closed),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "neuma: can't write to stdout: {e}");
            std::process::exit(2);
        }
    }
}

/// Prints a line to stderr. A failed write is ignored: there is nowhere left to report it,
/// and `eprintln!` would panic.
macro_rules! say {
    ($($arg:tt)*) => {{
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

/// Prints a line to stdout; see [`emit`].
macro_rules! out {
    ($($arg:tt)*) => {
        emit(format_args!($($arg)*))
    };
}

/// Reports a usage error, with the usage, and returns the exit code for one.
fn usage_error(message: &str) -> ExitCode {
    say!("neuma: {message}\n{USAGE}");
    ExitCode::from(2)
}

/// `neuma --help`.
fn help() -> ExitCode {
    let _ = out!("{USAGE}");
    ExitCode::SUCCESS
}

/// `neuma --version`.
fn version() -> ExitCode {
    let _ = out!("neuma {}", env!("CARGO_PKG_VERSION"));
    ExitCode::SUCCESS
}

/// `--help` or `--version` among `cmd`'s arguments, whichever comes first, skipping the
/// values of its flags and stopping at `--`. Either answers at once, before anything is read.
fn help_or_version(cmd: &str, args: &[String]) -> Option<ExitCode> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--" => break,
            "-h" | "--help" => return Some(help()),
            "--version" => return Some(version()),
            f if flag_value(cmd, f) == Some(true) => {
                it.next();
            }
            _ => {}
        }
    }
    None
}

/// The value after `flag`, or a usage error if there is none.
fn value<'a>(it: &mut std::slice::Iter<'a, String>, flag: &str) -> Result<&'a str, ExitCode> {
    it.next()
        .map(String::as_str)
        .ok_or_else(|| usage_error(&format!("{flag} needs a value")))
}

/// `v` as a number of pixels for `flag`, above 0 and at most `max`, or a usage error.
fn pixels(flag: &str, v: &str, max: f32) -> Result<f32, ExitCode> {
    match v.parse::<f32>() {
        Ok(x) if x > 0.0 && x <= max => Ok(x),
        _ => Err(usage_error(&format!(
            "{flag} takes a number of pixels above 0 and at most {max}, not `{v}`"
        ))),
    }
}

/// `v` as `--scale`, from [`MIN_SCALE`] to [`MAX_SCALE`], or a usage error.
fn scale(v: &str) -> Result<f32, ExitCode> {
    match v.parse::<f32>() {
        Ok(x) if (MIN_SCALE..=MAX_SCALE).contains(&x) => Ok(x),
        _ => Err(usage_error(&format!(
            "--scale takes a number of pixels from {MIN_SCALE} to {MAX_SCALE}, not `{v}`"
        ))),
    }
}

fn main() -> ExitCode {
    let mut args = Vec::new();
    for a in std::env::args_os().skip(1) {
        match a.into_string() {
            Ok(a) => args.push(a),
            Err(a) => return usage_error(&format!("`{}` isn't valid UTF-8", a.to_string_lossy())),
        }
    }
    match args.first().map(String::as_str) {
        None => {
            say!("{USAGE}");
            ExitCode::from(2)
        }
        Some("-h" | "--help") => help(),
        Some("--version") => version(),
        Some(cmd) if COMMANDS.contains(&cmd) => {
            if let Some(code) = help_or_version(cmd, &args[1..]) {
                return code;
            }
            match run(cmd, &args[1..]) {
                Ok(code) | Err(code) => code,
            }
        }
        Some(other) if other.starts_with('-') => usage_error(&format!("unknown option `{other}`; a command comes first")),
        Some(other) => usage_error(&format!("unknown command `{other}`")),
    }
}

fn run(cmd: &str, args: &[String]) -> Result<ExitCode, ExitCode> {
    let mut width = 800.0f32;
    let mut layout = LayoutOptions::default();
    let mut options = ChantOptions::default();
    let mut svg = SvgOptions::default();
    let mut font = None;
    let mut metrics = None;
    let mut display = false;
    let mut strict = false;
    let mut files = Vec::new();
    let mut tone_name: Option<String> = None;
    let mut tone_file: Option<String> = None;
    let mut psalm = neuma_tones::PsalmOptions::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if a == "--" {
            files.extend(it.by_ref().cloned());
            break;
        }
        if a.starts_with('-') && a != "-" && flag_value(cmd, a).is_none() {
            return Err(usage_error(&format!("{cmd}: unknown option `{a}`")));
        }
        match a {
            "--width" => width = pixels(a, value(&mut it, a)?, MAX_WIDTH)?,
            "--scale" => layout = layout.with_scale(scale(value(&mut it, a)?)?),
            "--initial" => {
                let v = value(&mut it, a)?;
                match v.parse::<u8>().ok().filter(|n| *n <= 4) {
                    Some(n) => options = options.with_initial(Initial::from_staves(n.into())),
                    None => return Err(usage_error(&format!("--initial takes a number of staves from 0 to 4, not `{v}`"))),
                }
            }
            "--font" => match value(&mut it, a)? {
                "google" => font = Some(LyricFont::Google),
                "eb-garamond-12" => font = Some(LyricFont::Garamond12),
                v => return Err(usage_error(&format!("--font takes google or eb-garamond-12, not `{v}`"))),
            },
            "--metrics" => metrics = Some(value(&mut it, a)?),
            "--phrase-lines" => options = options.with_phrase_lines(true),
            "--mode-case" => match value(&mut it, a)? {
                "lower" => options = options.with_mode_case(ModeCase::Lower),
                "upper" => options = options.with_mode_case(ModeCase::Upper),
                v => return Err(usage_error(&format!("--mode-case takes lower or upper, not `{v}`"))),
            },
            "--decorative" => svg = svg.with_decorative(true),
            "--crisp-staff" => svg = svg.with_crisp_staff(true),
            "--hyphens" => match value(&mut it, a)? {
                "gregoriotex" => options = options.with_hyphens(Hyphens::GregorioTeX),
                "every" => options = options.with_hyphens(Hyphens::EverySyllable),
                v => return Err(usage_error(&format!("--hyphens takes gregoriotex or every, not `{v}`"))),
            },
            "--max-lines" => {
                let v = value(&mut it, a)?;
                match v.parse() {
                    Ok(n) => layout = layout.with_max_lines(n),
                    Err(_) => return Err(usage_error(&format!("--max-lines takes a number of lines, 0 for all, not `{v}`"))),
                }
            }
            "--tone" => tone_name = Some(value(&mut it, a)?.to_string()),
            "--tone-file" => tone_file = Some(value(&mut it, a)?.to_string()),
            "--name" => psalm.name = Some(value(&mut it, a)?.to_string()),
            "--no-auto-point" => psalm.auto_point = false,
            "--strict" => strict = true,
            "--display" => display = true,
            "--accents" => match value(&mut it, a)? {
                "all" => psalm.accents = neuma_tones::Accents::All,
                "none" => psalm.accents = neuma_tones::Accents::None,
                "outside-flex" => psalm.accents = neuma_tones::Accents::OutsideFlex,
                v => return Err(usage_error(&format!("--accents takes all, none or outside-flex, not `{v}`"))),
            },
            "--intone" => match value(&mut it, a)? {
                "first" => psalm.intone = neuma_tones::Intone::FirstVerse,
                "every" => psalm.intone = neuma_tones::Intone::EveryVerse,
                "never" => psalm.intone = neuma_tones::Intone::Never,
                v => return Err(usage_error(&format!("--intone takes first, every or never, not `{v}`"))),
            },
            f => files.push(f.to_string()),
        }
    }
    let many = matches!(cmd, "check" | "info");
    if cmd == "tones" && !files.is_empty() {
        return Err(usage_error("tones takes no arguments"));
    }
    if !many && files.len() > 1 {
        return Err(usage_error(&format!("{cmd} takes one file")));
    }
    if display && psalm.name.is_some() {
        return Err(usage_error("--name cannot be used with --display"));
    }
    if display && metrics.is_some() {
        return Err(usage_error("--metrics cannot be used with --display"));
    }
    match (font, metrics) {
        (Some(_), Some(_)) => return Err(usage_error("--font and --metrics cannot be used together")),
        (Some(font), None) => options = options.with_font(font),
        (None, Some(path)) => options = options.with_measure(Arc::new(read_metrics(path)?)),
        (None, None) => {}
    }
    if files.is_empty() {
        files.push("-".to_string());
    }
    if cmd == "tones" {
        for t in neuma_tones::Tone::builtin() {
            let line = out!(
                "{:<12} {}  mediant: {}  termination: {}",
                t.name,
                t.clef_gabc(),
                t.mediant,
                t.termination
            );
            if line.is_err() {
                break;
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if cmd == "psalm" || cmd == "point" {
        let tone = resolve_tone(tone_name, tone_file)?;
        let src = read(&files[0]).ok_or(ExitCode::from(2))?;
        let name = display_name(&files[0]);
        return Ok(if cmd == "point" {
            point_command(name, &src, &tone, strict)
        } else if display {
            display_command(name, &src, &tone, &psalm)
        } else {
            psalm_command(name, &src, &tone, &psalm, metrics.map(|_| options))
        });
    }
    if cmd == "info" {
        let mut status = ExitCode::SUCCESS;
        for path in &files {
            let Some(src) = read(path) else {
                status = ExitCode::from(2);
                continue;
            };
            // The entry's object, with the file name as its first field.
            let mut line = String::from("{\"file\":");
            neuma::json::string(&mut line, path);
            let mut entry = String::new();
            neuma::json::summary(&mut entry, &neuma::summarize(&src));
            line.push(',');
            line.push_str(&entry[1..]);
            if out!("{line}").is_err() {
                break;
            }
        }
        return Ok(status);
    }
    if cmd == "check" {
        return Ok(check_command(&files, &options));
    }
    let src = read(&files[0]).ok_or(ExitCode::from(2))?;
    let chant = Chant::with_options(&src, options);
    if cmd == "render" {
        let _ = out!("{}", chant.layout_with(width, &layout).svg_with(&svg));
    } else {
        // `notes`: the browser package's layout JSON, without the SVG, with the same note ids.
        let placed = chant.layout_with(width, &layout);
        let timeline = placed.timeline();
        let mut json = String::new();
        neuma::json::layout(&mut json, placed.size(), Some(&timeline), Some(chant.utf16()));
        let _ = out!("{json}");
    }
    Ok(ExitCode::SUCCESS)
}

/// The name diagnostics give the file at `path`: `<stdin>` for `-`.
fn display_name(path: &str) -> &str {
    if path == "-" { "<stdin>" } else { path }
}

/// The 1-based line and column of byte `offset` in `src`, the column in characters, not
/// counting a byte-order mark at the start, as editors don't.
fn position(src: &str, offset: usize) -> (usize, usize) {
    let (line, col) = neuma::diag::line_col(src, offset);
    let bom = '\u{feff}'.len_utf8();
    if line == 1 && src.starts_with('\u{feff}') && offset >= bom {
        (line, col - 1)
    } else {
        (line, col)
    }
}

/// `d` as `FILE:LINE:COL: SEVERITY: CODE: MESSAGE`, with its fix, if it has one, on the
/// next line.
fn diagnostic_lines(name: &str, src: &str, d: &Diagnostic) -> String {
    let (line, col) = position(src, d.span.start);
    let severity = match d.severity {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    };
    let mut s = format!("{name}:{line}:{col}: {severity}: {}: {}", d.code, d.message);
    if let Some(fix) = &d.fix {
        s.push_str("\n    fix: ");
        s.push_str(&fix.title);
    }
    s
}

/// `neuma check`: each file's diagnostics, in order of position. Exits 1 if any file has
/// errors, and 2 if any can't be read.
fn check_command(files: &[String], options: &ChantOptions) -> ExitCode {
    let mut errors = false;
    let mut unreadable = false;
    'files: for path in files {
        let Some(src) = read(path) else {
            unreadable = true;
            continue;
        };
        let chant = Chant::with_options(&src, options.clone());
        let mut diagnostics: Vec<&Diagnostic> = chant.diagnostics().iter().collect();
        diagnostics.sort_by_key(|d| d.span.start);
        for d in diagnostics {
            errors |= d.severity == Severity::Error;
            if out!("{}", diagnostic_lines(display_name(path), &src, d)).is_err() {
                break 'files;
            }
        }
    }
    if unreadable {
        ExitCode::from(2)
    } else if errors {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The tone `--tone` names, from `--tone-file` when given, else built in.
fn resolve_tone(name: Option<String>, file: Option<String>) -> Result<neuma_tones::Tone, ExitCode> {
    let custom = match &file {
        Some(f) => {
            let src = read(f).ok_or(ExitCode::from(2))?;
            neuma_tones::Tone::parse_all(&src).map_err(|e| {
                say!("neuma: {f}: {e}");
                ExitCode::from(2)
            })?
        }
        None => Vec::new(),
    };
    let found = match (&name, &file) {
        // A name not in the file falls back to the built-in tones.
        (Some(n), _) => neuma_tones::Tone::find(&custom, n).or_else(|| neuma_tones::Tone::named(n).ok()),
        (None, Some(_)) => custom.first(),
        (None, None) => {
            return Err(usage_error("this needs --tone or --tone-file"));
        }
    };
    found.cloned().ok_or_else(|| {
        match (&name, &file) {
            (Some(n), Some(f)) => say!("neuma: no tone {n} in {f} or built in"),
            (Some(n), None) => say!("neuma: no built-in tone {n}; `neuma tones` lists them"),
            (None, _) => say!("neuma: {} has no tones", file.as_deref().unwrap_or("")),
        }
        ExitCode::from(2)
    })
}

fn read_metrics(path: &str) -> Result<MetricsTable, ExitCode> {
    let bytes = std::fs::read(path).map_err(|e| {
        say!("neuma: {path}: {e}");
        ExitCode::from(2)
    })?;
    MetricsTable::from_bytes(&bytes).map_err(|e| {
        say!("neuma: {path}: {e}");
        ExitCode::from(2)
    })
}

fn report(name: &str, src: &str, diagnostics: &[Diagnostic]) -> ExitCode {
    let mut status = ExitCode::SUCCESS;
    for d in diagnostics {
        say!("{}", diagnostic_lines(name, src, d));
        if d.severity == Severity::Error {
            status = ExitCode::FAILURE;
        }
    }
    status
}

/// GABC does not encode font metrics. With --metrics also check the engraving.
fn psalm_command(
    name: &str,
    src: &str,
    tone: &neuma_tones::Tone,
    options: &neuma_tones::PsalmOptions,
    engraving: Option<ChantOptions>,
) -> ExitCode {
    let setting = neuma_tones::psalm(src, tone, options);
    let status = if let Some(options) = engraving {
        let chant = Chant::from_score(setting.score, src, setting.diagnostics, options);
        report(name, src, chant.diagnostics())
    } else {
        report(name, src, &setting.diagnostics)
    };
    let _ = out!("{}", setting.gabc);
    status
}

fn display_command(name: &str, src: &str, tone: &neuma_tones::Tone, options: &neuma_tones::PsalmOptions) -> ExitCode {
    let display = neuma_tones::PsalmDisplay::new(src, tone, options);
    let status = report(name, src, display.diagnostics());
    for verse in display.verses() {
        let mut line = String::new();
        if let Some(number) = verse.number {
            line.push_str(&format!("{number} "));
        }
        for run in &verse.runs {
            if matches!(run.kind, neuma_tones::PsalmRunKind::Rubric) {
                line.push('[');
                line.push_str(&run.text);
                line.push(']');
            } else {
                line.push_str(&run.text);
            }
        }
        if out!("{line}").is_err() {
            break;
        }
    }
    status
}

/// `neuma point`: psalm text with pointing marks added.
fn point_command(name: &str, src: &str, tone: &neuma_tones::Tone, strict: bool) -> ExitCode {
    let p = neuma_tones::point(src, tone);
    let mut status = report(name, src, &p.diagnostics);
    for d in p.halves.iter().filter_map(neuma_tones::HalfPointing::unsure) {
        say!("{}", diagnostic_lines(name, src, &d));
        if strict {
            status = ExitCode::FAILURE;
        }
    }
    let text = p.text.trim_end();
    if !text.is_empty() {
        let _ = out!("{text}");
    }
    status
}

/// The file at `path`, or stdin for `-`; reports a failure and returns `None`.
fn read(path: &str) -> Option<String> {
    if path == "-" {
        let mut s = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut s) {
            say!("neuma: can't read stdin: {e}");
            return None;
        }
        return Some(s);
    }
    match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) => {
            say!("neuma: {path}: {e}");
            None
        }
    }
}
