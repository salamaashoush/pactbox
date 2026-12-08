//! Unified terminal presentation facade for `pactbox-chainweb-miner`, matching
//! `PactBox`'s visual language (`pact`, `pactup`).
//!
//! Resolves color, TTY, coding-agent (`CLAUDECODE`, `CURSOR_AGENT`, `CODEX_CI`,
//! `CODEX_SANDBOX`, `PACT_IN_AGENT_SESSION`), `NO_COLOR`, and `--quiet` once at
//! process start and pushes them into `console`'s global switches so every
//! formatter obeys the same policy.

use std::io::IsTerminal as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::ValueEnum;
use console::{Alignment, Style as ConsoleStyle, Term, measure_text_width, pad_str, truncate_str};

const GUTTER: usize = 2;
const MIN_COL: usize = 8;

/// `println!` that ignores a closed stdout: output piped into `head` must not
/// panic.
#[macro_export]
macro_rules! outln {
  ($($arg:tt)*) => {{
    use ::std::io::Write as _;
    let _ = ::std::writeln!(::std::io::stdout().lock(), $($arg)*);
  }};
}

/// `print!` that ignores a closed stdout.
#[macro_export]
macro_rules! out {
  ($($arg:tt)*) => {{
    use ::std::io::Write as _;
    let _ = ::std::write!(::std::io::stdout().lock(), $($arg)*);
  }};
}

/// Global `--color` flag value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
  /// Enable color on interactive human terminals; disable on pipes, CI, and coding agents.
  #[default]
  Auto,
  /// Always emit ANSI color codes, even when piped.
  Always,
  /// Never emit ANSI color codes.
  Never,
}

static INITIALIZED: AtomicBool = AtomicBool::new(false);
static RICH_TTY: AtomicBool = AtomicBool::new(false);
static QUIET: AtomicBool = AtomicBool::new(false);

/// Detects whether `pactbox-chainweb-miner` is running inside an AI coding
/// agent harness that parses terminal text token-by-token (even when it
/// allocates a PTY).
#[must_use]
pub fn in_agent_session() -> bool {
  agent_session_from_env(|key| std::env::var(key).ok())
}

fn agent_session_from_env<F>(get: F) -> bool
where
  F: Fn(&str) -> Option<String>,
{
  get("CLAUDECODE").as_deref() == Some("1")
    || get("CURSOR_AGENT").is_some()
    || get("CODEX_CI").is_some()
    || get("CODEX_SANDBOX").is_some()
    || get("PACT_IN_AGENT_SESSION").as_deref() == Some("1")
}

fn no_color_requested() -> bool {
  std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) || std::env::var("TERM").is_ok_and(|t| t == "dumb")
}

fn force_color_requested() -> bool {
  std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0")
    || std::env::var_os("FORCE_COLOR").is_some_and(|v| !v.is_empty() && v != "0")
}

fn in_ci() -> bool {
  std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "0" && v != "false")
}

/// Initializes global CLI presentation policy once from top-level flags.
pub fn init(color: ColorMode, quiet: bool) {
  let agent = in_agent_session();
  let (out_color, err_color, rich) = match color {
    ColorMode::Always => (true, true, true),
    ColorMode::Never => (false, false, false),
    ColorMode::Auto => {
      let forced = force_color_requested() && !no_color_requested();
      let allowed = !no_color_requested() && !agent;
      let out_tty = std::io::stdout().is_terminal();
      let err_tty = std::io::stderr().is_terminal();
      let out_c = forced || (allowed && out_tty);
      let err_c = forced || (allowed && err_tty);
      let rich = forced || (allowed && out_tty && !in_ci());
      (out_c, err_c, rich)
    },
  };
  console::set_colors_enabled(out_color);
  console::set_colors_enabled_stderr(err_color);
  RICH_TTY.store(rich, Ordering::Relaxed);
  QUIET.store(quiet, Ordering::Relaxed);
  INITIALIZED.store(true, Ordering::Relaxed);
}

/// Returns `true` when human-focused structured TTY formatting (tables,
/// banners, badges) should be used instead of plain line-oriented output.
#[must_use]
pub fn is_rich_tty() -> bool {
  RICH_TTY.load(Ordering::Relaxed)
}

/// Returns `true` when stdout color emission is active.
#[must_use]
pub fn colors_enabled() -> bool {
  if INITIALIZED.load(Ordering::Relaxed) {
    console::colors_enabled()
  } else {
    console::colors_enabled() && !in_agent_session() && !no_color_requested()
  }
}

/// Returns `true` when `--quiet` was passed.
#[must_use]
pub fn is_quiet() -> bool {
  QUIET.load(Ordering::Relaxed)
}

/// Readable terminal measure clamped to `40..=120` columns (`100` when piped).
#[must_use]
pub fn width() -> usize {
  Term::stdout()
    .size_checked()
    .map_or(100, |(_, w)| usize::from(w).clamp(40, 120))
}

/// Consistent `clap` help styling matching `PactBox`'s Emerald & Cyan palette.
#[must_use]
pub fn clap_styles() -> clap::builder::Styles {
  use clap::builder::styling::{AnsiColor, Effects, Styles};
  Styles::styled()
    .header(AnsiColor::Cyan.on_default() | Effects::BOLD)
    .usage(AnsiColor::Cyan.on_default() | Effects::BOLD)
    .literal(AnsiColor::Green.on_default() | Effects::BOLD)
    .placeholder(AnsiColor::Cyan.on_default())
    .valid(AnsiColor::Green.on_default())
    .invalid(AnsiColor::Red.on_default() | Effects::BOLD)
    .error(AnsiColor::Red.on_default() | Effects::BOLD)
}

// ---------------------------------------------------------------------------
// Semantic text formatters (stdout)
// ---------------------------------------------------------------------------

#[must_use]
pub fn bold(text: &str) -> String {
  ConsoleStyle::new().bold().apply_to(text).to_string()
}

#[must_use]
pub fn dim(text: &str) -> String {
  ConsoleStyle::new().dim().apply_to(text).to_string()
}

#[must_use]
pub fn green(text: &str) -> String {
  ConsoleStyle::new().green().bold().apply_to(text).to_string()
}

#[must_use]
pub fn red(text: &str) -> String {
  ConsoleStyle::new().red().bold().apply_to(text).to_string()
}

#[must_use]
pub fn yellow(text: &str) -> String {
  ConsoleStyle::new().yellow().bold().apply_to(text).to_string()
}

#[must_use]
pub fn cyan(text: &str) -> String {
  ConsoleStyle::new().cyan().apply_to(text).to_string()
}

#[must_use]
pub fn code(text: &str) -> String {
  ConsoleStyle::new().green().apply_to(text).to_string()
}

#[must_use]
pub fn path(text: &str) -> String {
  ConsoleStyle::new().cyan().apply_to(text).to_string()
}

#[must_use]
pub fn url(text: &str) -> String {
  ConsoleStyle::new().blue().underlined().apply_to(text).to_string()
}

#[must_use]
pub fn number(text: &str) -> String {
  ConsoleStyle::new().yellow().bold().apply_to(text).to_string()
}

#[must_use]
pub fn badge_ok(text: &str) -> String {
  ConsoleStyle::new()
    .on_green()
    .black()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

#[must_use]
pub fn badge_info(text: &str) -> String {
  ConsoleStyle::new()
    .on_cyan()
    .black()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

#[must_use]
pub fn badge_warn(text: &str) -> String {
  ConsoleStyle::new()
    .on_yellow()
    .black()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

#[must_use]
pub fn badge_fail(text: &str) -> String {
  ConsoleStyle::new()
    .on_red()
    .white()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

#[must_use]
pub fn glyph_ok() -> String {
  ConsoleStyle::new().green().bold().apply_to("✓").to_string()
}

#[must_use]
pub fn glyph_fail() -> String {
  ConsoleStyle::new().red().bold().apply_to("✗").to_string()
}

#[must_use]
pub fn glyph_warn() -> String {
  ConsoleStyle::new().yellow().bold().apply_to("!").to_string()
}

#[must_use]
pub fn glyph_info() -> String {
  ConsoleStyle::new().dim().apply_to("·").to_string()
}

#[must_use]
pub fn glyph_arrow() -> String {
  ConsoleStyle::new().cyan().apply_to("▸").to_string()
}

#[must_use]
pub fn success(msg: &str) -> String {
  format!("{} {msg}", glyph_ok())
}

#[must_use]
pub fn failure(msg: &str) -> String {
  format!("{} {msg}", glyph_fail())
}

#[must_use]
pub fn warning(msg: &str) -> String {
  format!("{} {msg}", glyph_warn())
}

#[must_use]
pub fn info(msg: &str) -> String {
  format!("{} {msg}", glyph_info())
}

/// Prints a section heading (`\n▸ Title`).
pub fn print_section(title: &str) {
  crate::outln!("\n{} {}", glyph_arrow(), bold(title));
}

/// Prints a top-level section heading without a leading blank line (`▸ Title`).
pub fn print_header(title: &str) {
  crate::outln!("{} {}", glyph_arrow(), bold(title));
}

/// Prints an indented aligned key-value pair (`  Key:  value`).
pub fn print_kv(key: &str, value: &str, key_width: usize) {
  let label = format!("{key}:");
  let padded = format!("{label:<key_width$}");
  crate::outln!("  {} {}", dim(&padded), value);
}

/// Prints a `▸ Next` action block with runnable green commands.
pub fn print_next_steps(steps: &[(&str, &str)]) {
  if steps.is_empty() || is_quiet() {
    return;
  }
  print_section("Next");
  let max_w = steps.iter().map(|(w, _)| w.chars().count() + 1).max().unwrap_or(0);
  for &(what, cmd) in steps {
    print_kv(what, &code(cmd), max_w);
  }
}

/// Formats an error for stderr (`✗ msg` with red glyph on TTY,
/// `pactbox-chainweb-miner: msg` off-TTY).
pub fn print_error(msg: &str) {
  if console::colors_enabled_stderr() {
    let g = ConsoleStyle::new().for_stderr().red().bold().apply_to("✗");
    let text = ConsoleStyle::new().for_stderr().red().bold().apply_to(msg);
    eprintln!("{g} {text}");
  } else {
    eprintln!("pactbox-chainweb-miner: {msg}");
  }
}

// ---------------------------------------------------------------------------
// Mining-specific integer-only human formatters (no float arithmetic)
// ---------------------------------------------------------------------------

/// Formats a `u64` with thousands separators (`5897` -> `"5,897"`).
#[must_use]
pub fn format_int(n: u64) -> String {
  format_u128(u128::from(n))
}

/// Formats a `u128` with thousands separators (`1234567` -> `"1,234,567"`).
#[must_use]
pub fn format_u128(n: u128) -> String {
  let digits = n.to_string();
  let len = digits.len();
  let mut out = String::with_capacity(len + len / 3);
  for (i, ch) in digits.chars().enumerate() {
    if i > 0 && (len - i).is_multiple_of(3) {
      out.push(',');
    }
    out.push(ch);
  }
  out
}

/// Formats a hash rate in human SI units using integer arithmetic only
/// (`25_400_000` -> `"25.40 MH/s"`, `4_900_000_000` -> `"4.90 GH/s"`).
#[must_use]
pub fn format_hashrate(hashes_per_sec: u128) -> String {
  const UNITS: [(u128, &str); 5] = [
    (1_000_000_000_000_000, "PH/s"),
    (1_000_000_000_000, "TH/s"),
    (1_000_000_000, "GH/s"),
    (1_000_000, "MH/s"),
    (1_000, "KH/s"),
  ];
  for (scale, unit) in UNITS {
    if hashes_per_sec >= scale {
      let whole = hashes_per_sec / scale;
      let hundredths = (hashes_per_sec % scale) / (scale / 100);
      return format!("{}.{hundredths:02} {unit}", format_u128(whole));
    }
  }
  format!("{hashes_per_sec} H/s")
}

/// Formats a duration concisely (`420 µs`, `84 ms`, `1.4s`, `2m 05s`).
#[must_use]
pub fn format_duration(d: Duration) -> String {
  let micros = d.as_micros();
  if micros < 1_000 {
    return format!("{micros} us");
  }
  let millis = d.as_millis();
  if millis < 1_000 {
    return format!("{millis} ms");
  }
  let secs = d.as_secs();
  if secs < 60 {
    let tenths = (millis % 1_000) / 100;
    return format!("{secs}.{tenths}s");
  }
  let mins = secs / 60;
  let rem_s = secs % 60;
  if mins < 60 {
    return format!("{mins}m {rem_s:02}s");
  }
  let hours = mins / 60;
  let rem_m = mins % 60;
  format!("{hours}h {rem_m:02}m")
}

/// Shortens long hex keys or principals for scannable TTY output while keeping
/// recognizable prefix and suffix (`k:177ee714…ab4ff594`).
#[must_use]
pub fn short_hex(text: &str, head: usize, tail: usize) -> String {
  let total = text.chars().count();
  if total <= head + tail + 1 {
    return text.to_owned();
  }
  let prefix: String = text.chars().take(head).collect();
  let suffix: String = text.chars().skip(total - tail).collect();
  format!("{prefix}…{suffix}")
}

// ---------------------------------------------------------------------------
// Borderless, width-aware, ANSI-safe columnar table
// ---------------------------------------------------------------------------

/// A borderless columnar table with `ALL CAPS` dim bold headers.
pub struct Table {
  headers: Vec<String>,
  rows: Vec<Vec<String>>,
  indent: usize,
  flex: Option<usize>,
  right_align: Vec<bool>,
}

impl Table {
  #[must_use]
  pub fn new(headers: &[&str]) -> Self {
    Self {
      headers: headers.iter().map(|h| h.to_ascii_uppercase()).collect(),
      rows: Vec::new(),
      indent: 2,
      flex: None,
      right_align: vec![false; headers.len()],
    }
  }

  /// Sets left margin spaces (defaults to 2).
  #[must_use]
  pub const fn indent(mut self, spaces: usize) -> Self {
    self.indent = spaces;
    self
  }

  /// Marks a column to absorb horizontal overflow first when the terminal is narrow.
  #[must_use]
  pub const fn flex(mut self, col: usize) -> Self {
    self.flex = Some(col);
    self
  }

  /// Right-aligns a numeric column.
  #[must_use]
  pub fn right_align(mut self, col: usize) -> Self {
    if let Some(slot) = self.right_align.get_mut(col) {
      *slot = true;
    }
    self
  }

  /// Appends a row of pre-styled or plain cells.
  pub fn row<I, S>(&mut self, cells: I)
  where
    I: IntoIterator<Item = S>,
    S: Into<String>,
  {
    self.rows.push(cells.into_iter().map(Into::into).collect());
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.rows.is_empty()
  }

  /// Renders the table into lines for the current terminal width.
  #[must_use]
  pub fn render(&self) -> Vec<String> {
    self.render_for_width(width())
  }

  /// Renders the table for an explicit column budget.
  #[must_use]
  pub fn render_for_width(&self, max_width: usize) -> Vec<String> {
    if self.rows.is_empty() || self.headers.is_empty() {
      return Vec::new();
    }
    let cols = self.headers.len();
    let mut widths: Vec<usize> = self.headers.iter().map(|h| measure_text_width(h)).collect();
    for row in &self.rows {
      for (i, cell) in row.iter().take(cols).enumerate() {
        widths[i] = widths[i].max(measure_text_width(cell));
      }
    }

    let gutter_total = GUTTER.saturating_mul(cols.saturating_sub(1));
    let budget = max_width.saturating_sub(self.indent + gutter_total);
    shrink_widths(&mut widths, budget, self.flex);

    let header_style = ConsoleStyle::new().dim().bold();
    let mut lines = Vec::with_capacity(self.rows.len() + 1);

    let header_cells: Vec<String> = self
      .headers
      .iter()
      .map(|h| header_style.apply_to(h).to_string())
      .collect();
    lines.push(format_row(&header_cells, &widths, &self.right_align, self.indent));

    for row in &self.rows {
      lines.push(format_row(row, &widths, &self.right_align, self.indent));
    }
    lines
  }

  /// Prints the rendered table directly to stdout (broken-pipe safe).
  pub fn print(&self) {
    for line in self.render() {
      crate::outln!("{line}");
    }
  }
}

fn shrink_widths(widths: &mut [usize], budget: usize, flex: Option<usize>) {
  let total: usize = widths.iter().sum();
  if total <= budget {
    return;
  }
  let mut overflow = total - budget;

  if let Some(col) = flex
    && let Some(w) = widths.get_mut(col)
  {
    let reducible = w.saturating_sub(MIN_COL);
    let cut = overflow.min(reducible);
    *w -= cut;
    overflow -= cut;
  }

  while overflow > 0 {
    let Some((idx, &widest)) = widths
      .iter()
      .enumerate()
      .filter(|&(_, &w)| w > MIN_COL)
      .max_by_key(|&(_, &w)| w)
    else {
      break;
    };
    let cut = overflow.min(widest - MIN_COL).min(1);
    widths[idx] -= cut;
    overflow -= cut;
  }
}

fn format_row(cells: &[String], widths: &[usize], right_align: &[bool], indent: usize) -> String {
  let mut line = String::new();
  for _ in 0..indent {
    line.push(' ');
  }
  let last = widths.len().saturating_sub(1);
  for (i, &w) in widths.iter().enumerate() {
    if i > 0 {
      for _ in 0..GUTTER {
        line.push(' ');
      }
    }
    let raw = cells.get(i).map_or("", String::as_str);
    let fitted = if measure_text_width(raw) > w {
      truncate_str(raw, w, "…")
    } else {
      std::borrow::Cow::Borrowed(raw)
    };
    let right = right_align.get(i).copied().unwrap_or(false);
    if i == last && !right {
      line.push_str(&fitted);
    } else {
      let align = if right { Alignment::Right } else { Alignment::Left };
      line.push_str(&pad_str(&fitted, w, align, None));
    }
  }
  line.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn agent_session_detects_known_harnesses() {
    assert!(!agent_session_from_env(|_| None));
    assert!(agent_session_from_env(|k| (k == "CLAUDECODE").then(|| "1".to_owned())));
    assert!(!agent_session_from_env(|k| (k == "CLAUDECODE").then(|| "0".to_owned())));
    assert!(agent_session_from_env(
      |k| (k == "CURSOR_AGENT").then(|| "true".to_owned())
    ));
    assert!(agent_session_from_env(|k| (k == "CODEX_CI").then(|| "1".to_owned())));
    assert!(agent_session_from_env(
      |k| (k == "CODEX_SANDBOX").then(|| "1".to_owned())
    ));
    assert!(agent_session_from_env(|k| {
      (k == "PACT_IN_AGENT_SESSION").then(|| "1".to_owned())
    }));
  }

  #[test]
  fn format_numbers_hashrates_and_durations() {
    assert_eq!(format_int(251), "251");
    assert_eq!(format_int(5_897), "5,897");
    assert_eq!(format_int(1_234_567), "1,234,567");
    assert_eq!(format_hashrate(0), "0 H/s");
    assert_eq!(format_hashrate(950), "950 H/s");
    assert_eq!(format_hashrate(12_340), "12.34 KH/s");
    assert_eq!(format_hashrate(25_400_000), "25.40 MH/s");
    assert_eq!(format_hashrate(4_900_000_000), "4.90 GH/s");
    assert_eq!(format_hashrate(1_250_000_000_000), "1.25 TH/s");
    assert_eq!(format_duration(Duration::from_micros(450)), "450 us");
    assert_eq!(format_duration(Duration::from_millis(84)), "84 ms");
    assert_eq!(format_duration(Duration::from_millis(1_450)), "1.4s");
    assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
    assert_eq!(
      short_hex("k:177ee714d1103ae991994ee1b20f58ca3d4f985d", 10, 8),
      "k:177ee714…3d4f985d"
    );
    assert_eq!(short_hex("short", 10, 8), "short");
  }

  #[test]
  fn table_empty_and_alignment() {
    let empty = Table::new(&["Index", "Device"]);
    assert!(empty.is_empty());
    assert_eq!(empty.render_for_width(80), Vec::<String>::new());

    console::set_colors_enabled(false);
    let mut table = Table::new(&["Index", "Device", "Rate"]).flex(1).right_align(2);
    table.row(["0", "Apple M5 Max Integrated GPU Very Long Name", "4.90 GH/s"]);
    table.row(["1", "CPU (18 cores)", "335.00 MH/s"]);
    let lines = table.render_for_width(50);
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("  INDEX"));
    assert!(lines[1].contains("…"));
    assert!(lines[1].ends_with("  4.90 GH/s"));
    assert!(lines[2].ends_with("335.00 MH/s"));
    for line in &lines {
      assert!(measure_text_width(line) <= 50, "line exceeded width: {line}");
      assert!(!line.contains('\x1b'), "unexpected ANSI escape: {line}");
    }
  }
}
