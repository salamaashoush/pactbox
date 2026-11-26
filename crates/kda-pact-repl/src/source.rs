//! Loaded source files.

use std::path::Path;
use std::rc::Rc;

use kda_pact_ir::{SourceName, SourceText};
use kda_pact_syntax::{Entry, LineIndex};

/// The name the reference gives code typed at the prompt; `load` resolves
/// paths from it against the working directory.
pub const INTERACTIVE: &str = "(interactive)";

/// A file's text, under the name it was loaded by, which every span in it
/// carries.
#[derive(Debug)]
pub struct Source {
  pub name: SourceName,
  pub text: String,
  pub lines: LineIndex,
}

impl Source {
  #[must_use]
  pub fn new(name: &str, text: impl Into<String>) -> Rc<Self> {
    let text = text.into();
    let lines = LineIndex::new(&text);
    Rc::new(Self {
      name: SourceName::new(name),
      text,
      lines,
    })
  }

  #[must_use]
  pub fn source_text(&self) -> SourceText<'_> {
    SourceText {
      name: &self.name,
      text: &self.text,
      lines: &self.lines,
    }
  }

  /// `.pact` files are programs that see only the core natives; anything
  /// else is a REPL script.
  #[must_use]
  pub fn is_pact(&self) -> bool {
    Path::new(self.name.as_str()).extension().is_some_and(|e| e == "pact")
  }

  #[must_use]
  pub fn entry(&self) -> Entry {
    if self.is_pact() { Entry::Program } else { Entry::Repl }
  }

  /// The text of the zero-based line, without its line break.
  #[must_use]
  pub fn line(&self, line: u32) -> Option<&str> {
    self.text.split('\n').nth(line as usize)
  }
}
