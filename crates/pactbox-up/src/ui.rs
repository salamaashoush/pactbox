//! Unified terminal presentation facade and Clack-style interactive prompts for
//! `pactup`, modeled on `ferridriver` and `pact new`'s Emerald & Braided Cyan
//! visual language.
//!
//! Resolves color, TTY, coding-agent (`CLAUDECODE`, `CURSOR_AGENT`,
//! `PACT_IN_AGENT_SESSION`), `NO_COLOR`, and `--quiet` once at process start
//! and pushes them into `console`'s global switches so every formatter obeys
//! the same policy.

use std::io::{self, IsTerminal as _};
use std::sync::atomic::{AtomicBool, Ordering};

use clap::ValueEnum;
use console::{Alignment, Key, Style as ConsoleStyle, Term, measure_text_width, pad_str, truncate_str};

const GUTTER: usize = 2;
const MIN_COL: usize = 8;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const EMERALD_BG: &str = "\x1b[1;30;48;5;42m";
const EMERALD_BOLD: &str = "\x1b[1;38;5;42m";
const CYAN_BOLD: &str = "\x1b[1;38;5;39m";
const CYAN: &str = "\x1b[38;5;39m";
const AMBER: &str = "\x1b[38;5;214m";
const RED_BOLD: &str = "\x1b[1;31m";
const RAIL: &str = "\x1b[38;5;240m";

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

static RICH_TTY: AtomicBool = AtomicBool::new(false);
static QUIET: AtomicBool = AtomicBool::new(false);

/// Detects whether `pactup` is running inside an AI coding agent harness that
/// parses terminal text token-by-token (even when it allocates a PTY).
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
}

/// Returns `true` when human-focused structured TTY formatting (tables,
/// interactive wizard, badges) should be used instead of plain line output.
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

/// Formats an error for stderr (`✗ msg` with red glyph on TTY, `pactup: msg` off-TTY).
pub fn print_error(msg: &str) {
  if console::colors_enabled_stderr() {
    let g = ConsoleStyle::new().for_stderr().red().bold().apply_to("✗");
    let text = ConsoleStyle::new().for_stderr().red().bold().apply_to(msg);
    eprintln!("{g} {text}");
  } else {
    eprintln!("pactup: {msg}");
  }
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

// ---------------------------------------------------------------------------
// Clack-style interactive TTY prompts (`pactup init`, `pactup self uninstall`)
// ---------------------------------------------------------------------------

/// Outcome of an interactive prompt when cancelled or when terminal I/O fails.
#[derive(Debug)]
pub enum PromptError {
  Cancelled,
  Io(io::Error),
}

impl From<io::Error> for PromptError {
  fn from(err: io::Error) -> Self {
    if err.kind() == io::ErrorKind::Interrupted {
      Self::Cancelled
    } else {
      Self::Io(err)
    }
  }
}

/// One option inside an arrow-key select menu.
#[derive(Clone, Copy, Debug)]
pub struct SelectItem<'a> {
  pub label: &'a str,
  pub hint: Option<&'a str>,
  pub badge: Option<&'a str>,
}

impl<'a> SelectItem<'a> {
  #[must_use]
  pub const fn new(label: &'a str, hint: Option<&'a str>) -> Self {
    Self {
      label,
      hint,
      badge: None,
    }
  }

  #[must_use]
  pub const fn with_badge(mut self, badge: &'a str) -> Self {
    self.badge = Some(badge);
    self
  }
}

/// RAII guard that always restores the terminal cursor on scope exit or panic.
struct CursorGuard<'a> {
  term: &'a Term,
}

impl<'a> CursorGuard<'a> {
  fn hide(term: &'a Term) -> Self {
    let _ = term.hide_cursor();
    Self { term }
  }
}

impl Drop for CursorGuard<'_> {
  fn drop(&mut self) {
    let _ = self.term.show_cursor();
  }
}

/// Interactive terminal wizard with Emerald & Braided Cyan rails and keyboard navigation.
pub struct Prompt {
  term: Term,
  color: bool,
}

impl Default for Prompt {
  fn default() -> Self {
    Self::new()
  }
}

impl Prompt {
  #[must_use]
  pub fn new() -> Self {
    let term = Term::stdout();
    let color = console::colors_enabled() && term.features().colors_supported();
    Self { term, color }
  }

  fn paint(&self, code: &str, text: &str) -> String {
    if self.color {
      format!("{code}{text}{RESET}")
    } else {
      text.to_owned()
    }
  }

  fn rail(&self, ch: &str) -> String {
    self.paint(RAIL, ch)
  }

  fn cols(&self) -> usize {
    let (_, cols) = self.term.size();
    usize::from(cols).max(40)
  }

  /// Prints the opening `PactBox` Emerald header pill and rail.
  pub fn intro(&self, badge: &str, version: &str, subtitle: &str) {
    let pill = if self.color {
      format!("{EMERALD_BG} ◆ {badge} {RESET}")
    } else {
      format!("[{badge}]")
    };
    let ver = self.paint(CYAN, &format!("v{version}"));
    let sub = self.paint(DIM, subtitle);
    let _ = self.term.write_line("");
    let _ = self
      .term
      .write_line(&format!("{}  {pill}  {ver}  {sub}", self.rail("┌")));
    let _ = self.term.write_line(&self.rail("│"));
  }

  /// Prints a titled summary card of aligned key-value pairs on the rail.
  pub fn card(&self, title: &str, rows: &[(&str, String)]) {
    let icon = self.paint(CYAN_BOLD, "◇");
    let heading = self.paint(BOLD, title);
    let _ = self.term.write_line(&format!("{icon}  {heading}"));
    let key_w = rows.iter().map(|(k, _)| k.chars().count() + 1).max().unwrap_or(0);
    for (k, v) in rows {
      let label = format!("{k}:");
      let padded = format!("{label:<key_w$}");
      let styled_k = self.paint(DIM, &padded);
      let _ = self.term.write_line(&format!("{}  {styled_k} {v}", self.rail("│")));
    }
    let _ = self.term.write_line(&self.rail("│"));
  }

  /// Prints a completed action step on the rail.
  pub fn step_done(&self, message: &str) {
    let tick = self.paint(EMERALD_BOLD, "✓");
    let _ = self.term.write_line(&format!("{}  {tick} {message}", self.rail("│")));
  }

  /// Prints an informational progress line on the rail.
  pub fn step_info(&self, message: &str) {
    let dot = self.paint(CYAN, "·");
    let _ = self.term.write_line(&format!("{}  {dot} {message}", self.rail("│")));
  }

  /// Prints a warning/tip step on the rail.
  pub fn step_warn(&self, message: &str) {
    let mark = self.paint(AMBER, "!");
    let text = self.paint(AMBER, message);
    let _ = self.term.write_line(&format!("{}  {mark} {text}", self.rail("│")));
  }

  /// Prints a cancelled footer cleanly.
  pub fn cancel(&self, message: &str) {
    let mark = self.paint(AMBER, "■");
    let msg = self.paint(DIM, message);
    let _ = self.term.write_line(&format!("{mark}  {msg}"));
    let _ = self.term.write_line("");
  }

  /// Closes the rail with a highlighted completion heading.
  pub fn finish(&self, heading: &str) {
    let _ = self.term.write_line(&self.rail("│"));
    let done = self.paint(EMERALD_BOLD, heading);
    let _ = self.term.write_line(&format!("{}  {done}", self.rail("└")));
  }

  /// Interactive single-line text input with placeholder and inline validation.
  ///
  /// # Errors
  ///
  /// Returns [`PromptError::Cancelled`] on `Esc` / `Ctrl+C`, or [`PromptError::Io`]
  /// on terminal read failure.
  pub fn text<F>(&self, question: &str, placeholder: &str, mut validate: F) -> Result<String, PromptError>
  where
    F: FnMut(&str) -> Result<(), String>,
  {
    let mut input = String::new();
    let mut error: Option<String> = None;
    let mut rendered_lines = 0usize;

    loop {
      if rendered_lines > 0 {
        let _ = self.term.clear_last_lines(rendered_lines);
      }
      let lines = self.render_text_block(question, placeholder, &input, error.as_deref());
      rendered_lines = lines.len();
      for line in &lines {
        let _ = self.term.write_line(line);
      }

      match self.term.read_key_raw()? {
        Key::Enter => {
          let candidate = if input.trim().is_empty() {
            placeholder.to_owned()
          } else {
            input.trim().to_owned()
          };
          match validate(&candidate) {
            Ok(()) => {
              let _ = self.term.clear_last_lines(rendered_lines);
              self.write_completed(question, &candidate);
              return Ok(candidate);
            },
            Err(msg) => error = Some(msg),
          }
        },
        Key::Backspace => {
          input.pop();
          error = None;
        },
        Key::Escape | Key::CtrlC | Key::Char('\x03') => {
          let _ = self.term.clear_last_lines(rendered_lines);
          return Err(PromptError::Cancelled);
        },
        Key::Char('\x15') => {
          input.clear();
          error = None;
        },
        Key::Char(ch) if !ch.is_control() => {
          input.push(ch);
          error = None;
        },
        _ => {},
      }
    }
  }

  /// Interactive arrow-key select menu that collapses cleanly once confirmed.
  ///
  /// # Errors
  ///
  /// Returns [`PromptError::Cancelled`] on `Esc` / `Ctrl+C`, or [`PromptError::Io`]
  /// on terminal read failure.
  pub fn select(&self, question: &str, items: &[SelectItem<'_>], default: usize) -> Result<usize, PromptError> {
    if items.is_empty() {
      return Ok(0);
    }
    let _guard = CursorGuard::hide(&self.term);
    let mut selected = default.min(items.len() - 1);
    let mut rendered_lines = 0usize;

    loop {
      if rendered_lines > 0 {
        let _ = self.term.clear_last_lines(rendered_lines);
      }
      let lines = self.render_select_block(question, items, selected, self.cols());
      rendered_lines = lines.len();
      for line in &lines {
        let _ = self.term.write_line(line);
      }

      match self.term.read_key_raw()? {
        Key::ArrowUp | Key::Char('k' | 'K') => {
          selected = step_index(selected, items.len(), -1);
        },
        Key::ArrowDown | Key::Char('j' | 'J') => {
          selected = step_index(selected, items.len(), 1);
        },
        Key::Home => selected = 0,
        Key::End => selected = items.len() - 1,
        Key::Char(c) if c.is_ascii_digit() && c != '0' => {
          let idx = usize::from((c as u8) - b'1');
          if idx < items.len() {
            selected = idx;
          }
        },
        Key::Enter => {
          let _ = self.term.clear_last_lines(rendered_lines);
          self.write_completed(question, items[selected].label);
          return Ok(selected);
        },
        Key::Escape | Key::CtrlC | Key::Char('\x03') => {
          let _ = self.term.clear_last_lines(rendered_lines);
          return Err(PromptError::Cancelled);
        },
        _ => {},
      }
    }
  }

  /// Interactive horizontal Yes/No confirm toggle with arrow keys and `y`/`n`.
  ///
  /// # Errors
  ///
  /// Returns [`PromptError::Cancelled`] on `Esc` / `Ctrl+C`, or [`PromptError::Io`]
  /// on terminal read failure.
  pub fn confirm(&self, question: &str, default: bool) -> Result<bool, PromptError> {
    let _guard = CursorGuard::hide(&self.term);
    let mut value = default;
    let mut rendered_lines = 0usize;

    loop {
      if rendered_lines > 0 {
        let _ = self.term.clear_last_lines(rendered_lines);
      }
      let lines = self.render_confirm_block(question, value);
      rendered_lines = lines.len();
      for line in &lines {
        let _ = self.term.write_line(line);
      }

      match self.term.read_key_raw()? {
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Tab | Key::Char(' ') => {
          value = !value;
        },
        Key::Char('y' | 'Y') => {
          let _ = self.term.clear_last_lines(rendered_lines);
          self.write_completed(question, "Yes");
          return Ok(true);
        },
        Key::Char('n' | 'N') => {
          let _ = self.term.clear_last_lines(rendered_lines);
          self.write_completed(question, "No");
          return Ok(false);
        },
        Key::Enter => {
          let _ = self.term.clear_last_lines(rendered_lines);
          self.write_completed(question, if value { "Yes" } else { "No" });
          return Ok(value);
        },
        Key::Escape | Key::CtrlC | Key::Char('\x03') => {
          let _ = self.term.clear_last_lines(rendered_lines);
          return Err(PromptError::Cancelled);
        },
        _ => {},
      }
    }
  }

  fn write_completed(&self, question: &str, answer: &str) {
    let icon = self.paint(EMERALD_BOLD, "◇");
    let title = self.paint(BOLD, question);
    let val = self.paint(CYAN, answer);
    let _ = self.term.write_line(&format!("{icon}  {title}"));
    let _ = self.term.write_line(&format!("{}  {val}", self.rail("│")));
    let _ = self.term.write_line(&self.rail("│"));
  }

  fn render_text_block(&self, question: &str, placeholder: &str, input: &str, error: Option<&str>) -> Vec<String> {
    let icon = if error.is_some() {
      self.paint(RED_BOLD, "▲")
    } else {
      self.paint(CYAN_BOLD, "◆")
    };
    let title = self.paint(BOLD, question);
    let hint = self.paint(DIM, "type & ↵ confirm · esc cancel");
    let header = format!("{icon}  {title}  {hint}");

    let rail = if error.is_some() {
      self.paint(RED_BOLD, "│")
    } else {
      self.paint(CYAN, "│")
    };
    let cursor = self.paint(EMERALD_BOLD, "▌");
    let body = if input.is_empty() {
      let ghost = self.paint(DIM, placeholder);
      format!("{rail}  {cursor}{ghost}")
    } else {
      let typed = self.paint(BOLD, input);
      format!("{rail}  {typed}{cursor}")
    };

    let footer = if let Some(msg) = error {
      let err_rail = self.paint(RED_BOLD, "└");
      let err_text = self.paint(RED_BOLD, msg);
      format!("{err_rail}  {err_text}")
    } else {
      self.paint(CYAN, "└")
    };

    vec![header, body, footer]
  }

  fn render_select_block(&self, question: &str, items: &[SelectItem<'_>], selected: usize, cols: usize) -> Vec<String> {
    let icon = self.paint(CYAN_BOLD, "◆");
    let title = self.paint(BOLD, question);
    let controls = self.paint(DIM, "↑↓ move · ↵ select · esc cancel");
    let header = format!("{icon}  {title}  {controls}");

    let max_label = items.iter().map(|i| i.label.chars().count()).max().unwrap_or(0);
    let rail = self.paint(CYAN, "│");

    let mut lines = Vec::with_capacity(items.len() + 2);
    lines.push(header);

    for (idx, item) in items.iter().enumerate() {
      let active = idx == selected;
      let pad = max_label.saturating_sub(item.label.chars().count());
      let prefix_width = 7 + max_label + 2;
      let badge_len = item.badge.map_or(0, |b| b.chars().count() + 3);
      let hint_budget = cols.saturating_sub(prefix_width + badge_len + 1);

      let mut row = String::new();
      row.push_str(&rail);
      row.push_str("  ");
      if active {
        row.push_str(&self.paint(EMERALD_BOLD, "❯ ●"));
        row.push(' ');
        row.push_str(&self.paint(EMERALD_BOLD, item.label));
      } else {
        row.push_str(&self.paint(DIM, "  ○"));
        row.push(' ');
        row.push_str(item.label);
      }

      if let Some(hint) = item.hint
        && hint_budget >= 8
      {
        for _ in 0..(pad + 2) {
          row.push(' ');
        }
        let clipped = truncate_chars(hint, hint_budget);
        if active {
          row.push_str(&clipped);
        } else {
          row.push_str(&self.paint(DIM, &clipped));
        }
      }

      if let Some(badge) = item.badge {
        row.push(' ');
        let tag = format!("[{badge}]");
        if active {
          row.push_str(&self.paint(CYAN, &tag));
        } else {
          row.push_str(&self.paint(DIM, &tag));
        }
      }

      lines.push(row);
    }

    lines.push(self.paint(CYAN, "└"));
    lines
  }

  fn render_confirm_block(&self, question: &str, value: bool) -> Vec<String> {
    let icon = self.paint(CYAN_BOLD, "◆");
    let title = self.paint(BOLD, question);
    let controls = self.paint(DIM, "←→ toggle · y/n · ↵ confirm");
    let header = format!("{icon}  {title}  {controls}");

    let rail = self.paint(CYAN, "│");
    let yes = if value {
      self.paint(EMERALD_BOLD, "● Yes")
    } else {
      self.paint(DIM, "○ Yes")
    };
    let no = if value {
      self.paint(DIM, "○ No")
    } else {
      self.paint(EMERALD_BOLD, "● No")
    };
    let sep = self.paint(DIM, "/");
    let body = format!("{rail}  {yes}  {sep}  {no}");
    let footer = self.paint(CYAN, "└");

    vec![header, body, footer]
  }
}

/// Standalone arrow-key select helper for one-off TTY menus.
///
/// # Errors
///
/// Returns [`PromptError::Cancelled`] on `Esc` / `Ctrl+C`, or [`PromptError::Io`]
/// on terminal read failure.
pub fn select(question: &str, items: &[SelectItem<'_>], default: usize) -> Result<usize, PromptError> {
  Prompt::new().select(question, items, default)
}

/// Standalone arrow-key Yes/No confirm helper for one-off TTY confirmations.
///
/// # Errors
///
/// Returns [`PromptError::Cancelled`] on `Esc` / `Ctrl+C`, or [`PromptError::Io`]
/// on terminal read failure.
pub fn confirm(question: &str, default: bool) -> Result<bool, PromptError> {
  Prompt::new().confirm(question, default)
}

const fn step_index(current: usize, len: usize, delta: isize) -> usize {
  if len == 0 {
    return 0;
  }
  if delta < 0 {
    if current == 0 { len - 1 } else { current - 1 }
  } else if current + 1 >= len {
    0
  } else {
    current + 1
  }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
  if max_chars == 0 {
    return String::new();
  }
  let count = text.chars().count();
  if count <= max_chars {
    return text.to_owned();
  }
  let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
  out.push('…');
  out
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
  fn empty_table_produces_no_lines() {
    let table = Table::new(&["Tool", "Active"]);
    assert!(table.is_empty());
    assert_eq!(table.render_for_width(80), Vec::<String>::new());
  }

  #[test]
  fn table_aligns_columns_and_shrinks_flex_column() {
    console::set_colors_enabled(false);
    let mut table = Table::new(&["Tool", "Active", "Installed"]).flex(2);
    table.row(["pact", "0.2.0", "0.2.0, 0.1.9, 0.1.8, 0.1.7, 0.1.6"]);
    table.row(["chainweb-node", "0.2.0", "0.2.0"]);

    let lines = table.render_for_width(48);
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("  TOOL"));
    assert!(lines[1].contains("…"));
    for line in &lines {
      assert!(measure_text_width(line) <= 48, "line exceeded width: {line}");
    }
  }

  #[test]
  fn step_index_wraps_and_truncate_clips() {
    assert_eq!(step_index(0, 3, -1), 2);
    assert_eq!(step_index(2, 3, 1), 0);
    assert_eq!(truncate_chars("hello world", 6), "hello…");
    assert_eq!(truncate_chars("short", 10), "short");
  }

  #[test]
  fn prompt_blocks_render_without_color() {
    let prompt = Prompt {
      term: Term::stdout(),
      color: false,
    };
    let items = [
      SelectItem::new("Install now", Some("selected binaries")).with_badge("recommended"),
      SelectItem::new("Cancel", None),
    ];
    let lines = prompt.render_select_block("Proceed?", &items, 0, 80);
    assert_eq!(lines.len(), 4);
    assert!(lines[1].contains("❯ ● Install now"));
    assert!(lines[1].contains("[recommended]"));
    assert!(lines[2].contains("○ Cancel"));

    let confirm_yes = prompt.render_confirm_block("Continue?", true);
    assert!(confirm_yes[1].contains("● Yes"));
    assert!(confirm_yes[1].contains("○ No"));
  }
}
