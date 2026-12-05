//! What the language server reads from the builtin documentation
//! (`kda_pact_repl::docs`): the natives it documents, each page's syntax
//! and the argument table signature help reads.

pub(crate) use kda_pact_repl::docs::markdown;
use kda_pact_repl::docs::{native_of, page, pages};

/// Every native documented as one all code sees, which includes the
/// special forms (`if`, `with-capability`, ...) that are not builtins.
pub(crate) fn core_natives() -> impl Iterator<Item = &'static str> {
  pages().iter().filter(|e| e.1 != "Repl").map(|e| native_of(e.0))
}

pub(crate) fn is_core(name: &str) -> bool {
  page(name).is_some_and(|e| e.1 != "Repl" && native_of(e.0) == name)
}

/// The forms the page's "Basic syntax" section shows, such as
/// `(fold app init [list])`.
pub(crate) fn syntax(native: &str) -> Vec<&'static str> {
  let Some(doc) = markdown(native) else {
    return Vec::new();
  };
  let Some(section) = section(doc, "Basic syntax") else {
    return Vec::new();
  };
  let mut forms = Vec::new();
  let mut in_code = false;
  for line in section.lines() {
    let line = line.trim();
    if line.starts_with("```") {
      in_code = !in_code;
    } else if in_code && line.starts_with('(') && !forms.contains(&line) {
      forms.push(line);
    }
  }
  forms
}

/// One row of the page's argument table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Argument {
  pub(crate) name: &'static str,
  pub(crate) ty: &'static str,
  pub(crate) description: &'static str,
}

pub(crate) fn arguments(native: &str) -> Vec<Argument> {
  let Some(section) = markdown(native).and_then(|d| section(d, "Arguments")) else {
    return Vec::new();
  };
  section
    .lines()
    .filter_map(|line| {
      let mut cells = line
        .trim()
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .map(str::trim);
      let name = cells.next()?.strip_prefix('`')?.strip_suffix('`')?;
      Some(Argument {
        name,
        ty: cells.next()?,
        description: cells.next()?,
      })
    })
    .collect()
}

/// The body of the `### title` section.
fn section<'d>(doc: &'d str, title: &str) -> Option<&'d str> {
  let mut start = None;
  let mut offset = 0;
  for line in doc.split_inclusive('\n') {
    if let Some(heading) = line.trim_end().strip_prefix("### ") {
      if let Some(s) = start {
        return Some(&doc[s..offset]);
      }
      if heading.eq_ignore_ascii_case(title) {
        start = Some(offset + line.len());
      }
    }
    offset += line.len();
  }
  start.map(|s| &doc[s..])
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn pages_resolve_aliases_and_sections() {
    assert!(markdown("+").is_some_and(|d| d.starts_with("## add")));
    assert!(markdown("expect-failure-match").is_some());
    assert!(markdown("no-such-native").is_none());
    assert!(is_core("if") && is_core("+") && is_core("with-capability"));
    assert!(!is_core("add") && !is_core("expect"));
    assert_eq!(syntax("fold"), ["(fold app init [list])"]);
    let args = arguments("fold");
    assert_eq!(args.iter().map(|a| a.name).collect::<Vec<_>>(), ["app", "init", "list"]);
    assert_eq!(args[1].ty, "`<a>`");
  }

  /// The reference's `DocsTests`: every core and REPL native but the
  /// overloads has a page (but `env-stackframe`, which it exempts), and
  /// every page reads. The natives the reference lacks have theirs too.
  #[test]
  fn every_native_has_a_page() {
    use kda_pact_repl::ReplNative;
    let natives = kda_pact_ir::Builtin::ALL
      .iter()
      .filter(|b| !b.is_overload())
      .map(|b| b.name())
      .chain(
        ReplNative::ALL
          .iter()
          .filter(|n| n.overload_of().is_none())
          .map(|n| n.name()),
      );
    let missing: Vec<&str> = natives
      .filter(|&n| n != "env-stackframe" && markdown(n).is_none())
      .collect();
    assert_eq!(missing, Vec::<&str>::new());
    for &(name, ..) in pages() {
      let doc = markdown(native_of(name)).unwrap();
      assert!(doc.starts_with("## "), "{name}");
    }
  }
}
