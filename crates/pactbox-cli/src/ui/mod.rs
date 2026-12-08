//! Unified terminal presentation facade for `pact`, modeled on `ferridriver`.
//!
//! Resolves color, TTY, coding-agent (`CLAUDECODE`, `CURSOR_AGENT`,
//! `PACT_IN_AGENT_SESSION`), `NO_COLOR`, and `--quiet` once at process start
//! and pushes them into `console`'s global switches so every formatter obeys
//! the same policy.

pub(crate) mod table;

use std::io::IsTerminal as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use clap::ValueEnum;
use console::{Style as ConsoleStyle, Term};

pub(crate) use table::Table;

/// Global `--color` flag value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum ColorMode {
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

/// Detects whether `pact` is running inside an AI coding agent harness that
/// parses terminal text token-by-token (even when it allocates a PTY).
pub(crate) fn in_agent_session() -> bool {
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
pub(crate) fn init(color: ColorMode, quiet: bool) {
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
}

/// Returns true when human-focused structured TTY formatting (tables, banners,
/// collapsed lists, badges) should be used instead of plain line-oriented output.
pub(crate) fn is_rich_tty() -> bool {
  RICH_TTY.load(Ordering::Relaxed)
}

/// Returns true when `--quiet` was passed.
pub(crate) fn is_quiet() -> bool {
  QUIET.load(Ordering::Relaxed)
}

/// Readable terminal measure clamped to `40..=120` columns (`100` when piped).
pub(crate) fn width() -> usize {
  Term::stdout()
    .size_checked()
    .map_or(100, |(_, w)| usize::from(w).clamp(40, 120))
}

/// Consistent `clap` help styling matching `PactBox`'s Emerald & Cyan palette.
pub(crate) fn clap_styles() -> clap::builder::Styles {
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

pub(crate) fn bold(text: &str) -> String {
  ConsoleStyle::new().bold().apply_to(text).to_string()
}

pub(crate) fn dim(text: &str) -> String {
  ConsoleStyle::new().dim().apply_to(text).to_string()
}

pub(crate) fn green(text: &str) -> String {
  ConsoleStyle::new().green().bold().apply_to(text).to_string()
}

pub(crate) fn red(text: &str) -> String {
  ConsoleStyle::new().red().bold().apply_to(text).to_string()
}

pub(crate) fn yellow(text: &str) -> String {
  ConsoleStyle::new().yellow().bold().apply_to(text).to_string()
}

pub(crate) fn cyan(text: &str) -> String {
  ConsoleStyle::new().cyan().apply_to(text).to_string()
}

pub(crate) fn code(text: &str) -> String {
  ConsoleStyle::new().green().apply_to(text).to_string()
}

pub(crate) fn path(text: &str) -> String {
  ConsoleStyle::new().cyan().apply_to(text).to_string()
}

pub(crate) fn url(text: &str) -> String {
  ConsoleStyle::new().blue().underlined().apply_to(text).to_string()
}

pub(crate) fn number(text: &str) -> String {
  ConsoleStyle::new().yellow().bold().apply_to(text).to_string()
}

pub(crate) fn badge_ok(text: &str) -> String {
  ConsoleStyle::new()
    .on_green()
    .black()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

pub(crate) fn badge_info(text: &str) -> String {
  ConsoleStyle::new()
    .on_cyan()
    .black()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

pub(crate) fn badge_fail(text: &str) -> String {
  ConsoleStyle::new()
    .on_red()
    .white()
    .bold()
    .apply_to(format!(" {text} "))
    .to_string()
}

pub(crate) fn glyph_ok() -> String {
  ConsoleStyle::new().green().bold().apply_to("✓").to_string()
}

pub(crate) fn glyph_fail() -> String {
  ConsoleStyle::new().red().bold().apply_to("✗").to_string()
}

pub(crate) fn glyph_warn() -> String {
  ConsoleStyle::new().yellow().bold().apply_to("!").to_string()
}

pub(crate) fn glyph_info() -> String {
  ConsoleStyle::new().dim().apply_to("·").to_string()
}

pub(crate) fn glyph_arrow() -> String {
  ConsoleStyle::new().cyan().apply_to("▸").to_string()
}

pub(crate) fn success(msg: &str) -> String {
  format!("{} {msg}", glyph_ok())
}

pub(crate) fn failure(msg: &str) -> String {
  format!("{} {msg}", glyph_fail())
}

pub(crate) fn warning(msg: &str) -> String {
  format!("{} {msg}", glyph_warn())
}

pub(crate) fn info(msg: &str) -> String {
  format!("{} {msg}", glyph_info())
}

/// Prints a section heading (`\n▸ Title`).
pub(crate) fn print_section(title: &str) {
  crate::outln!("\n{} {}", glyph_arrow(), bold(title));
}

/// Prints a top-level section heading without a leading blank line (`▸ Title`).
pub(crate) fn print_header(title: &str) {
  crate::outln!("{} {}", glyph_arrow(), bold(title));
}

/// Prints an indented aligned key-value pair (`  Key:  value`).
pub(crate) fn print_kv(key: &str, value: &str, key_width: usize) {
  let label = format!("{key}:");
  let padded = format!("{label:<key_width$}");
  crate::outln!("  {} {}", dim(&padded), value);
}

/// Prints a `▸ Next` action block with runnable green commands.
pub(crate) fn print_next_steps(steps: &[(&str, &str)]) {
  if steps.is_empty() || is_quiet() {
    return;
  }
  print_section("Next");
  let max_w = steps.iter().map(|(w, _)| w.chars().count() + 1).max().unwrap_or(0);
  for &(what, cmd) in steps {
    print_kv(what, &code(cmd), max_w);
  }
}

/// Formats an error for stderr (`✗ msg` with red glyph on TTY, `pact: msg` off-TTY).
pub(crate) fn print_error(msg: &str) {
  if console::colors_enabled_stderr() {
    let g = ConsoleStyle::new().for_stderr().red().bold().apply_to("✗");
    let text = ConsoleStyle::new().for_stderr().red().bold().apply_to(msg);
    eprintln!("{g} {text}");
  } else {
    eprintln!("pact: {msg}");
  }
}

/// Formats an error on stderr followed by actionable `▸ Try` hints on TTY.
pub(crate) fn print_error_with_try(msg: &str, hints: &[(&str, &str)]) {
  print_error(msg);
  if hints.is_empty() {
    return;
  }
  if console::colors_enabled_stderr() {
    let arrow = ConsoleStyle::new().for_stderr().cyan().apply_to("▸");
    let heading = ConsoleStyle::new().for_stderr().bold().apply_to("Try");
    eprintln!("\n{arrow} {heading}");
    let max_w = hints.iter().map(|(w, _)| w.chars().count() + 1).max().unwrap_or(0);
    for &(what, cmd) in hints {
      let label = format!("{what}:");
      let padded = format!("{label:<max_w$}");
      let k = ConsoleStyle::new().for_stderr().dim().apply_to(padded);
      let c = ConsoleStyle::new().for_stderr().green().apply_to(cmd);
      eprintln!("  {k} {c}");
    }
  } else {
    for &(what, cmd) in hints {
      eprintln!("  {what}: {cmd}");
    }
  }
}

// ---------------------------------------------------------------------------
// Compact human-friendly value helpers
// ---------------------------------------------------------------------------

/// Collapses contiguous chain IDs into compact ranges: `[0,1,2,3,4,5,6,7,8,9]` -> `"0–9"`.
pub(crate) fn collapse_chains(chains: &[u16]) -> String {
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
pub(crate) fn format_int(n: u64) -> String {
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
pub(crate) fn format_bytes(bytes: u64) -> String {
  if bytes < 1024 {
    return format!("{bytes} B");
  }
  let kb_tenths = (bytes * 10) / 1024;
  if kb_tenths < 10_240 {
    return format!("{}.{} KB", kb_tenths / 10, kb_tenths % 10);
  }
  let mb_tenths = (bytes * 10) / (1024 * 1024);
  format!("{}.{} MB", mb_tenths / 10, mb_tenths % 10)
}

/// Shortens long hex keys or principals for scannable TTY tables while keeping
/// recognizable prefix and suffix (`k:177ee714…ab4ff594`).
pub(crate) fn short_hex(text: &str, head: usize, tail: usize) -> String {
  let total = text.chars().count();
  if total <= head + tail + 1 {
    return text.to_owned();
  }
  let prefix: String = text.chars().take(head).collect();
  let suffix: String = text.chars().skip(total - tail).collect();
  format!("{prefix}…{suffix}")
}

/// Renders a path relative to the current working directory when possible.
pub(crate) fn rel_path(p: &Path) -> String {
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
    assert!(agent_session_from_env(
      |k| (k == "PACT_IN_AGENT_SESSION").then(|| "1".to_owned())
    ));
  }

  #[test]
  fn collapse_chains_formats_contiguous_and_sparse_sets() {
    assert_eq!(collapse_chains(&[0]), "0");
    assert_eq!(collapse_chains(&[0, 1]), "0, 1");
    assert_eq!(collapse_chains(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]), "0–9");
    assert_eq!(collapse_chains(&[9, 0, 1, 2, 5, 7, 8]), "0–2, 5, 7–9");
  }

  #[test]
  fn format_int_and_bytes_and_short_hex() {
    assert_eq!(format_int(251), "251");
    assert_eq!(format_int(5897), "5,897");
    assert_eq!(format_int(1_234_567), "1,234,567");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(
      short_hex("k:177ee714d1103ae991994ee1b20f58ca3d4f985d", 10, 8),
      "k:177ee714…3d4f985d"
    );
    assert_eq!(short_hex("short", 10, 8), "short");
  }
}
