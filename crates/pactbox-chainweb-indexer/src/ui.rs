//! Unified terminal presentation facade for `pactbox-chainweb-indexer`,
//! matching `PactBox`'s Emerald & Cyan visual language.
//!
//! Resolves color, TTY, coding-agent (`CLAUDECODE`, `CURSOR_AGENT`, `CODEX_CI`,
//! `CODEX_SANDBOX`, `PACT_IN_AGENT_SESSION`), `NO_COLOR`, and `--quiet` once at
//! process start and pushes them into `console`'s global switches so every
//! formatter obeys the same policy.

use std::io::{IsTerminal as _, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use clap::ValueEnum;
use console::{Alignment, Style as ConsoleStyle, Term, measure_text_width, pad_str, truncate_str};

const GUTTER: usize = 2;
const MIN_COL: usize = 8;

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

static RICH_TTY: AtomicBool = AtomicBool::new(false);
static QUIET: AtomicBool = AtomicBool::new(false);

/// Writes one line to stdout without panicking on a closed pipe.
pub fn write_line(line: &str) {
  let _ = writeln!(std::io::stdout().lock(), "{line}");
}

/// Writes one line to stderr without panicking on a closed pipe.
pub fn write_err_line(line: &str) {
  let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Detects whether the process is running inside an AI coding agent harness
/// that parses terminal text token-by-token (even when it allocates a PTY).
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorEnv {
  Default,
  NoColor,
  ForceColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
  Human,
  Ci,
  Agent,
}

fn detect_color_env() -> ColorEnv {
  if no_color_requested() {
    ColorEnv::NoColor
  } else if force_color_requested() {
    ColorEnv::ForceColor
  } else {
    ColorEnv::Default
  }
}

fn detect_session() -> Session {
  if in_agent_session() {
    Session::Agent
  } else if in_ci() {
    Session::Ci
  } else {
    Session::Human
  }
}

fn resolve_policy(
  color: ColorMode,
  env: ColorEnv,
  session: Session,
  out_tty: bool,
  err_tty: bool,
) -> (bool, bool, bool) {
  match color {
    ColorMode::Always => (true, true, true),
    ColorMode::Never => (false, false, false),
    ColorMode::Auto => {
      let forced = env == ColorEnv::ForceColor;
      let allowed = env != ColorEnv::NoColor && session != Session::Agent;
      let out_c = forced || (allowed && out_tty);
      let err_c = forced || (allowed && err_tty);
      let rich = forced || (allowed && out_tty && session != Session::Ci);
      (out_c, err_c, rich)
    },
  }
}

/// Initializes global CLI presentation policy once from top-level flags.
pub fn init(color: ColorMode, quiet: bool) {
  let (out_color, err_color, rich) = resolve_policy(
    color,
    detect_color_env(),
    detect_session(),
    std::io::stdout().is_terminal(),
    std::io::stderr().is_terminal(),
  );
  console::set_colors_enabled(out_color);
  console::set_colors_enabled_stderr(err_color);
  RICH_TTY.store(rich, Ordering::Relaxed);
  QUIET.store(quiet, Ordering::Relaxed);
}

/// Returns `true` when human-focused structured TTY formatting (banners,
/// badges, tables, aligned summaries) should be used instead of plain
/// line-oriented output.
#[must_use]
pub fn is_rich_tty() -> bool {
  RICH_TTY.load(Ordering::Relaxed)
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
  write_line(&format!("\n{} {}", glyph_arrow(), bold(title)));
}

/// Prints a top-level section heading without a leading blank line (`▸ Title`).
pub fn print_header(title: &str) {
  write_line(&format!("{} {}", glyph_arrow(), bold(title)));
}

/// Formats an indented aligned key-value pair (`  Key:  value`).
#[must_use]
pub fn format_kv(key: &str, value: &str, key_width: usize) -> String {
  let label = format!("{key}:");
  let padded = format!("{label:<key_width$}");
  format!("  {} {value}", dim(&padded))
}

/// Prints an indented aligned key-value pair (`  Key:  value`).
pub fn print_kv(key: &str, value: &str, key_width: usize) {
  write_line(&format_kv(key, value, key_width));
}

/// Formats an error line for stderr (`✗ msg` when styled, `<prefix>: msg` when plain).
#[must_use]
pub fn format_error_line(prefix: &str, msg: &str, styled: bool) -> String {
  if styled {
    let g = ConsoleStyle::new()
      .for_stderr()
      .force_styling(true)
      .red()
      .bold()
      .apply_to("✗");
    let text = ConsoleStyle::new()
      .for_stderr()
      .force_styling(true)
      .red()
      .bold()
      .apply_to(msg);
    format!("{g} {text}")
  } else {
    format!("{prefix}: {msg}")
  }
}

/// Prints an error to stderr (`✗ msg` on TTY, `pactbox-chainweb-indexer: msg` off-TTY).
pub fn print_error(msg: &str) {
  write_err_line(&format_error_line(
    "pactbox-chainweb-indexer",
    msg,
    console::colors_enabled_stderr(),
  ));
}

/// Prints an error on stderr followed by actionable `▸ Try` hints on TTY.
pub fn print_error_with_try(msg: &str, hints: &[(&str, &str)]) {
  print_error(msg);
  if hints.is_empty() {
    return;
  }
  if console::colors_enabled_stderr() {
    let arrow = ConsoleStyle::new().for_stderr().cyan().apply_to("▸");
    let heading = ConsoleStyle::new().for_stderr().bold().apply_to("Try");
    write_err_line(&format!("\n{arrow} {heading}"));
    let max_w = hints.iter().map(|(w, _)| w.chars().count() + 1).max().unwrap_or(0);
    for &(what, cmd) in hints {
      let label = format!("{what}:");
      let padded = format!("{label:<max_w$}");
      let k = ConsoleStyle::new().for_stderr().dim().apply_to(padded);
      let c = ConsoleStyle::new().for_stderr().green().apply_to(cmd);
      write_err_line(&format!("  {k} {c}"));
    }
  } else {
    for &(what, cmd) in hints {
      write_err_line(&format!("  {what}: {cmd}"));
    }
  }
}

/// Prints a background writer error to stderr (`✗ indexer: msg` on TTY,
/// `indexer: msg` off-TTY).
pub fn print_writer_error(msg: &str) {
  if console::colors_enabled_stderr() {
    let g = ConsoleStyle::new().for_stderr().red().bold().apply_to("✗");
    let label = ConsoleStyle::new().for_stderr().dim().apply_to("indexer:");
    let text = ConsoleStyle::new().for_stderr().red().bold().apply_to(msg);
    write_err_line(&format!("{g} {label} {text}"));
  } else {
    write_err_line(&format!("indexer: {msg}"));
  }
}

// ---------------------------------------------------------------------------
// Compact human-friendly value helpers (integer-only, zero floats)
// ---------------------------------------------------------------------------

/// Collapses contiguous chain IDs into compact ranges: `[0,1,2,3,4,5,6,7,8,9]` -> `"0–9"`.
#[must_use]
pub fn collapse_chains(chains: &[u16]) -> String {
  if chains.is_empty() {
    return String::new();
  }
  let mut sorted = chains.to_vec();
  sorted.sort_unstable();
  sorted.dedup();
  let mut parts = Vec::new();
  let mut start = sorted[0];
  let mut end = sorted[0];
  for &c in &sorted[1..] {
    if c == end.saturating_add(1) {
      end = c;
    } else {
      parts.push(format_range(start, end));
      start = c;
      end = c;
    }
  }
  parts.push(format_range(start, end));
  parts.join(", ")
}

fn format_range(start: u16, end: u16) -> String {
  if start == end {
    start.to_string()
  } else if end == start + 1 {
    format!("{start}, {end}")
  } else {
    format!("{start}–{end}")
  }
}

/// Formats a `u64` with thousands separators (`5897` -> `"5,897"`).
#[must_use]
pub fn format_int(n: u64) -> String {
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

/// Formats a byte count in human units (`148293` -> `"144.8 KB"`).
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
  const KB: u128 = 1024;
  const MB: u128 = 1024 * 1024;
  const GB: u128 = 1024 * 1024 * 1024;
  let b = u128::from(bytes);
  if b < KB {
    return format!("{bytes} B");
  }
  let kb_tenths = (b * 10) / KB;
  if kb_tenths < 10_240 {
    return format!("{}.{} KB", kb_tenths / 10, kb_tenths % 10);
  }
  let mb_tenths = (b * 10) / MB;
  if mb_tenths < 10_240 {
    return format!("{}.{} MB", mb_tenths / 10, mb_tenths % 10);
  }
  let gb_tenths = (b * 10) / GB;
  format!("{}.{} GB", gb_tenths / 10, gb_tenths % 10)
}

/// Formats a duration in seconds (`192` -> `"3m 12s"`).
#[must_use]
pub fn format_duration(secs: u64) -> String {
  if secs < 60 {
    return format!("{secs}s");
  }
  let mins = secs / 60;
  let rem_secs = secs % 60;
  if mins < 60 {
    return format!("{mins}m {rem_secs:02}s");
  }
  let hours = mins / 60;
  let rem_mins = mins % 60;
  format!("{hours}h {rem_mins:02}m")
}

/// Renders a path relative to the current working directory when possible.
#[must_use]
pub fn rel_path(p: &Path) -> String {
  if let Ok(cwd) = std::env::current_dir()
    && let Ok(rel) = p.strip_prefix(&cwd)
  {
    let s = rel.display().to_string();
    if !s.is_empty() {
      return s;
    }
  }
  p.display().to_string()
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
      write_line(&line);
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
      |k| (k == "CODEX_SANDBOX").then(|| "seatbelt".to_owned())
    ));
    assert!(agent_session_from_env(|k| {
      (k == "PACT_IN_AGENT_SESSION").then(|| "1".to_owned())
    }));
  }

  #[test]
  fn color_policy_disables_ansi_for_agents_no_color_and_pipes() {
    // Interactive human TTY: color + rich
    assert_eq!(
      resolve_policy(ColorMode::Auto, ColorEnv::Default, Session::Human, true, true),
      (true, true, true)
    );
    // Coding agent even on PTY: zero ANSI, plain mode
    assert_eq!(
      resolve_policy(ColorMode::Auto, ColorEnv::Default, Session::Agent, true, true),
      (false, false, false)
    );
    // NO_COLOR disables color everywhere
    assert_eq!(
      resolve_policy(ColorMode::Auto, ColorEnv::NoColor, Session::Human, true, true),
      (false, false, false)
    );
    // Piped stdout/stderr
    assert_eq!(
      resolve_policy(ColorMode::Auto, ColorEnv::Default, Session::Human, false, false),
      (false, false, false)
    );
    // CI with TTY keeps color off rich banners
    assert_eq!(
      resolve_policy(ColorMode::Auto, ColorEnv::Default, Session::Ci, true, true),
      (true, true, false)
    );
    // Explicit Always / Never
    assert_eq!(
      resolve_policy(ColorMode::Always, ColorEnv::NoColor, Session::Agent, false, false),
      (true, true, true)
    );
    assert_eq!(
      resolve_policy(ColorMode::Never, ColorEnv::ForceColor, Session::Human, true, true),
      (false, false, false)
    );
  }

  #[test]
  fn formatting_helpers_handle_ints_bytes_durations_and_chains() {
    assert_eq!(format_int(251), "251");
    assert_eq!(format_int(5897), "5,897");
    assert_eq!(format_int(1_234_567), "1,234,567");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GB");
    assert_eq!(format_duration(42), "42s");
    assert_eq!(format_duration(192), "3m 12s");
    assert_eq!(format_duration(3840), "1h 04m");
    assert_eq!(collapse_chains(&[0]), "0");
    assert_eq!(collapse_chains(&[0, 1]), "0, 1");
    assert_eq!(collapse_chains(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]), "0–9");
    assert_eq!(collapse_chains(&[9, 0, 1, 2, 5, 7, 8]), "0–2, 5, 7–9");
  }

  #[test]
  fn error_line_is_plain_when_unstyled_and_has_glyph_when_styled() {
    let plain = format_error_line("pactbox-chainweb-indexer", "unknown network `foo`", false);
    assert_eq!(plain, "pactbox-chainweb-indexer: unknown network `foo`");
    assert!(!plain.contains('\x1b'));

    let styled = format_error_line("pactbox-chainweb-indexer", "unknown network `foo`", true);
    assert!(styled.contains('✗'));
    assert!(styled.contains("unknown network `foo`"));
    assert!(styled.contains('\x1b'));
  }

  #[test]
  fn table_renders_borderless_aligned_columns() {
    let mut table = Table::new(&["Chain", "Height", "Lag"]).right_align(1).right_align(2);
    table.row(["0", "5,120,400", "0"]);
    table.row(["1", "5,120,398", "2"]);
    let lines = table.render_for_width(80);
    assert_eq!(lines.len(), 3);
    assert!(console::strip_ansi_codes(&lines[0]).contains("CHAIN"));
    assert!(console::strip_ansi_codes(&lines[0]).contains("HEIGHT"));
    assert!(console::strip_ansi_codes(&lines[1]).contains("5,120,400"));
  }
}
