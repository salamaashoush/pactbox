//! Clack-style interactive terminal prompts for `pact new` and future wizards:
//! arrow-key selection, horizontal yes/no toggles, inline-validated text input,
//! live collapsing rails, and `PactBox` Emerald & Braided Cyan styling.

use std::io::{self, IsTerminal as _};

use console::{Key, Term};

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

/// Outcome of an interactive prompt when cancelled or when terminal I/O fails.
#[derive(Debug)]
pub(crate) enum PromptError {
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
pub(crate) struct SelectItem<'a> {
  pub(crate) label: &'a str,
  pub(crate) hint: Option<&'a str>,
  pub(crate) badge: Option<&'a str>,
}

impl<'a> SelectItem<'a> {
  pub(crate) const fn new(label: &'a str, hint: Option<&'a str>) -> Self {
    Self {
      label,
      hint,
      badge: None,
    }
  }

  pub(crate) const fn with_badge(mut self, badge: &'a str) -> Self {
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

/// Interactive terminal wizard with Emerald & Cyan rails and keyboard navigation.
pub(crate) struct Wizard {
  term: Term,
  color: bool,
}

impl Wizard {
  pub(crate) fn new() -> Self {
    let term = Term::stdout();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let force_color = std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0");
    let color = !no_color && (force_color || (std::io::stdout().is_terminal() && term.features().colors_supported()));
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

  /// Prints the opening `PactBox` banner and rail.
  pub(crate) fn intro(&self, badge: &str, version: &str, subtitle: &str) {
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

  /// Prints a cancelled footer cleanly.
  pub(crate) fn cancel(&self, message: &str) {
    let mark = self.paint(AMBER, "■");
    let msg = self.paint(DIM, message);
    let _ = self.term.write_line(&format!("{mark}  {msg}"));
    let _ = self.term.write_line("");
  }

  /// Prints a completed post-wizard action step on the rail.
  pub(crate) fn step_done(&self, message: &str) {
    let tick = self.paint(EMERALD_BOLD, "✓");
    let _ = self.term.write_line(&format!("{}  {tick} {message}", self.rail("│")));
  }

  /// Prints a warning step on the rail.
  pub(crate) fn step_warn(&self, message: &str) {
    let mark = self.paint(AMBER, "!");
    let text = self.paint(AMBER, message);
    let _ = self.term.write_line(&format!("{}  {mark} {text}", self.rail("│")));
  }

  /// Prints the closing summary and highlighted next-step commands.
  pub(crate) fn outro(&self, heading: &str, commands: &[String]) {
    let _ = self.term.write_line(&self.rail("│"));
    let done = self.paint(EMERALD_BOLD, heading);
    let _ = self.term.write_line(&format!("{}  {done}", self.rail("└")));
    if !commands.is_empty() {
      let _ = self.term.write_line("");
      for cmd in commands {
        let prompt = self.paint(DIM, "$");
        let styled = self.paint(CYAN_BOLD, cmd);
        let _ = self.term.write_line(&format!("   {prompt} {styled}"));
      }
    }
    let _ = self.term.write_line("");
  }

  /// Interactive single-line text input with placeholder and inline validation.
  pub(crate) fn text<F>(&self, question: &str, placeholder: &str, mut validate: F) -> Result<String, PromptError>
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
  pub(crate) fn select(&self, question: &str, items: &[SelectItem<'_>], default: usize) -> Result<usize, PromptError> {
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
  pub(crate) fn confirm(&self, question: &str, default: bool) -> Result<bool, PromptError> {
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
      // Reserve prefix width: "│  ❯ ● " (7 cols) + padded label + gap (2 cols)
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

/// Steps an index forward or backward with wrap-around.
pub(crate) const fn step_index(current: usize, len: usize, delta: isize) -> usize {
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

/// Truncates a string to at most `max_chars` Unicode scalar values, appending `…` if trimmed.
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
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
  fn step_index_wraps_both_ways() {
    assert_eq!(step_index(0, 4, -1), 3);
    assert_eq!(step_index(3, 4, 1), 0);
    assert_eq!(step_index(1, 4, 1), 2);
    assert_eq!(step_index(2, 4, -1), 1);
    assert_eq!(step_index(0, 0, 1), 0);
  }

  #[test]
  fn truncate_chars_preserves_short_and_clips_long() {
    assert_eq!(truncate_chars("hello", 10), "hello");
    assert_eq!(truncate_chars("hello", 5), "hello");
    assert_eq!(truncate_chars("hello world", 6), "hello…");
    assert_eq!(truncate_chars("hello", 0), "");
  }

  #[test]
  fn select_block_renders_aligned_rows_without_color() {
    let wizard = Wizard {
      term: Term::stdout(),
      color: false,
    };
    let items = [
      SelectItem::new("React", Some("Modern SPA")).with_badge("recommended"),
      SelectItem::new("Next.js", Some("App Router")),
    ];
    let lines = wizard.render_select_block("Framework", &items, 0, 80);
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("Framework"));
    assert!(lines[1].contains("❯ ● React"));
    assert!(lines[1].contains("[recommended]"));
    assert!(lines[2].contains("○ Next.js"));
  }

  #[test]
  fn confirm_block_highlights_selected_branch() {
    let wizard = Wizard {
      term: Term::stdout(),
      color: false,
    };
    let yes_lines = wizard.render_confirm_block("Install?", true);
    assert!(yes_lines[1].contains("● Yes"));
    assert!(yes_lines[1].contains("○ No"));

    let no_lines = wizard.render_confirm_block("Install?", false);
    assert!(no_lines[1].contains("○ Yes"));
    assert!(no_lines[1].contains("● No"));
  }
}
