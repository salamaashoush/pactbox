//! Static checks of a source without running it: every syntax error, where
//! the evaluator stops at the first.

use std::rc::Rc;

use kda_pact_syntax::parse;

use crate::render;
use crate::source::Source;

/// Each syntax error of `text`, read as the file `name` (a `.pact` file as
/// a program, anything else as a REPL script), rendered as the REPL renders
/// a located error. Unlike the reference, which places an error at the end
/// of input at 1:0, these point at the end of the text; an error the
/// parser's recovery repeats is reported once.
#[must_use]
pub fn syntax_errors(name: &str, text: &str) -> Vec<String> {
  let src: Rc<Source> = Source::new(name, text);
  let parsed = parse(&src.text, src.entry());
  let end = u32::try_from(src.text.trim_end().len()).unwrap_or(u32::MAX);
  let mut out: Vec<String> = Vec::new();
  for e in &parsed.errors {
    let rendered = render::located(&render::syntax_error(&src, &parsed, e, end), &src, &[]);
    if !out.contains(&rendered) {
      out.push(rendered);
    }
  }
  out
}
