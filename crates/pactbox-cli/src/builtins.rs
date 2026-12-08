//! `pact builtins` and `pact doc`.

use std::process::ExitCode;

use pactbox_ir::Builtin;
use pactbox_repl::ReplNative;

use crate::ui;

/// Every native source code can name, with each argument count it accepts,
/// core natives first.
pub(crate) fn print() {
  if ui::is_rich_tty() {
    print_rich();
    return;
  }
  crate::outln!("core natives:");
  for b in Builtin::ALL.iter().filter(|b| !b.is_overload()) {
    let overloads = Builtin::ALL.iter().filter(|o| o.overload_of() == Some(*b));
    let mut arities: Vec<usize> = std::iter::once(b).chain(overloads).map(|o| o.arity()).collect();
    arities.sort_unstable();
    let arities: Vec<String> = arities.iter().map(ToString::to_string).collect();
    crate::outln!("  {:<32} {}", b.name(), arities.join(", "));
  }
  crate::outln!("repl natives:");
  for n in ReplNative::ALL.iter().filter(|n| n.overload_of().is_none()) {
    let arities: Vec<String> = n.family().map(|f| f.arity().to_string()).collect();
    crate::outln!("  {:<32} {}", n.name(), arities.join(", "));
  }
}

fn print_rich() {
  ui::print_header("Core natives");
  let mut core = ui::Table::new(&["Native", "Arities"]).flex(1);
  for b in Builtin::ALL.iter().filter(|b| !b.is_overload()) {
    let overloads = Builtin::ALL.iter().filter(|o| o.overload_of() == Some(*b));
    let mut arities: Vec<usize> = std::iter::once(b).chain(overloads).map(|o| o.arity()).collect();
    arities.sort_unstable();
    let arities: Vec<String> = arities.iter().map(ToString::to_string).collect();
    core.row([ui::code(b.name()), arities.join(", ")]);
  }
  core.print();

  ui::print_section("REPL natives");
  let mut repl = ui::Table::new(&["Native", "Arities"]).flex(1);
  for n in ReplNative::ALL.iter().filter(|n| n.overload_of().is_none()) {
    let arities: Vec<String> = n.family().map(|f| f.arity().to_string()).collect();
    repl.row([ui::code(n.name()), arities.join(", ")]);
  }
  repl.print();
}

/// `pact doc NATIVE`: the native's documentation page.
pub(crate) fn doc(name: &str) -> ExitCode {
  let Some(page) = pactbox_repl::docs::markdown(name) else {
    ui::print_error(&format!(
      "no documentation for `{name}`; `pact builtins` lists the natives"
    ));
    return ExitCode::from(2);
  };
  if ui::is_rich_tty() {
    print_rich_markdown(page);
    return ExitCode::SUCCESS;
  }
  crate::out!("{page}");
  if !page.ends_with('\n') {
    crate::outln!();
  }
  ExitCode::SUCCESS
}

fn print_rich_markdown(page: &str) {
  let mut in_code = false;
  for line in page.lines() {
    let trimmed = line.trim();
    if trimmed.starts_with("```") {
      in_code = !in_code;
      continue;
    }
    if in_code {
      crate::outln!("  {}", ui::code(line));
      continue;
    }
    if let Some(title) = trimmed.strip_prefix("## ") {
      ui::print_header(title.trim());
    } else if let Some(title) = trimmed.strip_prefix("### ") {
      crate::outln!("{} {}", ui::glyph_arrow(), ui::bold(title.trim()));
    } else if let Some(title) = trimmed.strip_prefix("# ") {
      ui::print_header(title.trim());
    } else if is_table_rule(trimmed) {
      crate::outln!("{}", ui::dim(line));
    } else if let Some(rest) = line.strip_prefix("- ") {
      crate::outln!("  {} {}", ui::cyan("•"), style_inline_code(rest));
    } else {
      crate::outln!("{}", style_inline_code(line));
    }
  }
}

fn is_table_rule(line: &str) -> bool {
  line.starts_with('|') && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn style_inline_code(line: &str) -> String {
  if !line.contains('`') {
    return line.to_owned();
  }
  let mut out = String::with_capacity(line.len());
  let mut rest = line;
  while let Some((before, after)) = rest.split_once('`') {
    out.push_str(before);
    if let Some((code, tail)) = after.split_once('`') {
      out.push_str(&ui::cyan(code));
      rest = tail;
    } else {
      out.push('`');
      out.push_str(after);
      return out;
    }
  }
  out.push_str(rest);
  out
}
