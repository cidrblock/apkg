//! Terminal progress: one line per pipeline step instead of the raw output
//! of `ansible-builder`, `podman` and `ansible-galaxy`.
//!
//! The mode is picked once at startup ([`Mode::detect`]):
//!
//! * **Interactive** (stderr is a terminal): a spinner per step showing the
//!   tool's latest output line, replaced by `✔ step  12.3s` when done.
//! * **Plain** (piped, CI): one line as each step starts and one as it ends.
//! * **Verbose** (`-v`): step headers plus the tools' full output.
//!
//! Tool output is always recorded. When a step fails its last lines are
//! printed and the whole record is saved to `.apkg-out/apkg.log`.
//! Everything goes to stderr; stdout carries only the report.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use console::style;
use indicatif::{ProgressBar, ProgressStyle};

/// Output lines kept for the failure excerpt.
const TAIL_LINES: usize = 25;
/// Failure log file name, written into the build directory.
pub const LOG_FILE: &str = "apkg.log";

/// How progress is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Interactive,
    Plain,
    Verbose,
}

impl Mode {
    /// Verbose with `-v`, otherwise interactive only on a real terminal.
    pub fn detect(verbose: u8) -> Self {
        let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
        Self::choose(verbose, console::Term::stderr().is_term(), dumb)
    }

    pub(crate) fn choose(verbose: u8, is_term: bool, dumb_term: bool) -> Self {
        if verbose > 0 {
            Mode::Verbose
        } else if is_term && !dumb_term {
            Mode::Interactive
        } else {
            Mode::Plain
        }
    }
}

#[derive(Default)]
struct State {
    /// Spinner of the running step (interactive mode).
    bar: Option<ProgressBar>,
    /// Everything the tools printed, for the failure log.
    log: Vec<u8>,
    tail: VecDeque<String>,
    log_dir: Option<PathBuf>,
}

struct Ui {
    mode: Mode,
    state: Mutex<State>,
}

static UI: OnceLock<Ui> = OnceLock::new();

fn ui() -> &'static Ui {
    UI.get_or_init(|| Ui {
        mode: Mode::Plain,
        state: Mutex::default(),
    })
}

fn state() -> MutexGuard<'static, State> {
    // A panic while holding the lock leaves only display state behind.
    ui().state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Set the mode. Call once, before any step starts.
pub fn init(mode: Mode) {
    let _ = UI.set(Ui {
        mode,
        state: Mutex::default(),
    });
}

pub fn mode() -> Mode {
    ui().mode
}

/// Directory the failure log is saved in.
pub fn set_log_dir(dir: &Path) {
    state().log_dir = Some(dir.to_path_buf());
}

/// Write to stderr without tearing the spinner.
fn eprint_raw(bytes: &[u8]) {
    let bar = state().bar.clone();
    let write = || {
        let _ = std::io::stderr().write_all(bytes);
    };
    match bar {
        Some(b) => b.suspend(write),
        None => write(),
    }
}

/// Record a command about to run.
pub fn command(display: &str) {
    state()
        .log
        .extend_from_slice(format!("$ {display}\n").as_bytes());
}

/// The text a raw output line shows: the last carriage-return frame,
/// without ANSI codes or trailing space.
pub(crate) fn visible(raw: &str) -> String {
    let frame = raw.rsplit('\r').next().unwrap_or(raw);
    console::strip_ansi_codes(frame).trim_end().to_owned()
}

/// One line of tool output (stdout or stderr).
pub fn output_line(raw: &str) {
    let line = visible(raw);
    let mut s = state();
    s.log.extend_from_slice(raw.as_bytes());
    s.log.push(b'\n');
    if line.is_empty() {
        return;
    }
    if s.tail.len() == TAIL_LINES {
        s.tail.pop_front();
    }
    s.tail.push_back(line.clone());
    match ui().mode {
        Mode::Verbose => {
            drop(s);
            eprint_raw(format!("{raw}\n").as_bytes());
        }
        Mode::Interactive => {
            if let Some(b) = &s.bar {
                b.set_message(line);
            }
        }
        Mode::Plain => {}
    }
}

/// After a failure: save the recorded output, if any, and return its
/// path. Nothing is saved in verbose mode; it was already shown.
pub fn save_log() -> Option<PathBuf> {
    let s = state();
    if ui().mode == Mode::Verbose || s.log.is_empty() {
        return None;
    }
    let dir = s.log_dir.clone().unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(LOG_FILE);
    std::fs::write(&path, &s.log).ok()?;
    Some(path)
}

/// A running pipeline step. Finish it with [`Step::done`]; dropping it
/// unfinished (an error returned with `?`) marks it failed.
#[must_use = "a step is marked failed when dropped without done()"]
pub struct Step {
    title: String,
    start: Instant,
    finished: bool,
}

/// Start a step.
pub fn step(title: impl Into<String>) -> Step {
    let title = title.into();
    let mut s = state();
    s.tail.clear();
    s.log.extend_from_slice(format!("==> {title}\n").as_bytes());
    match ui().mode {
        Mode::Interactive => {
            let bar = ProgressBar::new_spinner();
            bar.set_style(spinner_style());
            bar.set_prefix(title.clone());
            bar.enable_steady_tick(Duration::from_millis(80));
            s.bar = Some(bar);
        }
        Mode::Plain => eprintln!("{} {title}", style("•").for_stderr().cyan()),
        Mode::Verbose => {
            eprintln!(
                "{}",
                style(format!("==> {title}")).for_stderr().bold().cyan()
            );
        }
    }
    Step {
        title,
        start: Instant::now(),
        finished: false,
    }
}

fn spinner_style() -> ProgressStyle {
    ProgressStyle::with_template("{spinner:.cyan} {prefix:.bold} {elapsed:.dim}  {wide_msg:.dim}")
        .expect("static template is valid")
        .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ ")
}

impl Step {
    /// Drop the step without a result line (it turned out not to apply).
    pub fn cancel(mut self) {
        self.finished = true;
        if let Some(b) = state().bar.take() {
            b.finish_and_clear();
        }
    }

    /// Finish successfully.
    pub fn done(self) {
        self.done_with("");
    }

    /// Finish successfully with a short result after the title.
    pub fn done_with(mut self, detail: &str) {
        self.finished = true;
        let mark = style("✔").for_stderr().green().bold();
        let detail = if detail.is_empty() {
            String::new()
        } else {
            format!("  {}", style(detail).for_stderr().dim())
        };
        self.finish_line(&format!("{mark} {}{detail}", self.title));
    }

    /// Clear the spinner and print the final line with the elapsed time.
    fn finish_line(&self, line: &str) {
        let elapsed = human_duration(self.start.elapsed());
        let bar = state().bar.take();
        if let Some(b) = bar {
            b.finish_and_clear();
        }
        eprintln!("{line}  {}", style(elapsed).for_stderr().dim());
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mark = style("✖").for_stderr().red().bold();
        self.finish_line(&format!("{mark} {}", self.title));
        if ui().mode == Mode::Verbose {
            return;
        }
        let tail: Vec<String> = state().tail.drain(..).collect();
        let gutter = style("│").for_stderr().dim();
        for line in tail {
            eprintln!("  {gutter} {line}");
        }
    }
}

/// Compact elapsed time: `850ms`, `4.2s`, `2m 05s`, `1h 03m`.
pub fn human_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else if d.as_millis() >= 1000 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        format!("{}ms", d.as_millis())
    }
}

/// `tracing` writer that keeps log records from tearing the spinner.
#[derive(Clone, Copy, Default)]
pub struct LogWriter;

/// One buffered log record, printed on drop.
pub struct RecordBuf(Vec<u8>);

impl Write for RecordBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for RecordBuf {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            eprint_raw(&self.0);
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = RecordBuf;
    fn make_writer(&'a self) -> Self::Writer {
        RecordBuf(Vec::new())
    }
}

#[cfg(test)]
mod tests;
