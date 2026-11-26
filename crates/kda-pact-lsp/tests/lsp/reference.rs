//! The reference language server's tests (`pact-tests/Pact/Core/Test/LanguageServer.hs`)
//! over its own files (`pact-tests/pact-tests-lsp`), mapped onto this
//! server's equivalent answers: the same documents, positions and goldens.
//!
//! Hover contents and definition ranges are this server's own, so where the
//! reference compares exact protocol output these check the behaviour
//! behind it: a builtin's hover carries its documentation page, an
//! overload's hover equals its base native's, a user definition's hover
//! carries its `@doc`, a definition request lands on the definition, and a
//! file's failure is reported once it runs.

use std::path::PathBuf;

use lsp_types::request::{CodeLensRequest, ExecuteCommand, Rename};
use lsp_types::{
  CodeLensParams, DiagnosticSeverity, DocumentChanges, ExecuteCommandParams, OneOf, PartialResultParams, Position,
  Range, RenameParams, Uri, WorkDoneProgressParams,
};

use crate::support::{Client, apply, document, position, workspace};

const FILES: &[&str] = &[
  "builtin-hover.repl",
  "builtin-overloads-hover.repl",
  "definition-request.repl",
  "dependency-load.repl",
  "jump-to-definition-other-file.repl",
  "rename-test.repl",
  "syntax-failure.repl",
  "syntax-ok.repl",
  "userdocs-hover.repl",
];

struct Reference {
  dir: PathBuf,
  docs: PathBuf,
}

impl Reference {
  fn find(test: &str) -> Option<Self> {
    let refs = kda_pact_conformance::refs(test)?;
    Some(Self {
      dir: refs.join("pact-5/pact-tests/pact-tests-lsp"),
      docs: refs.join("pact-5/docs/builtins"),
    })
  }

  fn read(&self, name: &str) -> String {
    std::fs::read_to_string(self.dir.join(name)).unwrap()
  }

  /// A client over a copy of the reference's files.
  fn client(&self, name: &str) -> Client {
    let texts: Vec<(&str, String)> = FILES.iter().map(|f| (*f, self.read(f))).collect();
    let files: Vec<(&str, &str)> = texts.iter().map(|(f, t)| (*f, t.as_str())).collect();
    Client::start(workspace(name, &files))
  }

  /// A builtin's documentation page, as the reference's `builtinDocs`
  /// holds it.
  fn doc_page(&self, page: &str) -> String {
    for category in std::fs::read_dir(&self.docs).unwrap() {
      let path = category.unwrap().path().join(format!("{page}.md"));
      if let Ok(text) = std::fs::read_to_string(path) {
        return text;
      }
    }
    panic!("no page {page}")
  }
}

fn open(c: &mut Client, r: &Reference, name: &str) -> lsp_types::Uri {
  let text = r.read(name);
  c.open(name, &text)
}

/// Runs a script through its "Run file" lens; the result names the error
/// that stopped it, if any.
fn run_file(c: &mut Client, uri: &Uri) -> serde_json::Value {
  let lenses = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(uri),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let run = lenses
    .iter()
    .filter_map(|l| l.command.as_ref())
    .find(|c| c.title == "Run file")
    .unwrap();
  c.request::<ExecuteCommand>(ExecuteCommandParams {
    command: run.command.clone(),
    arguments: run.arguments.clone().unwrap(),
    work_done_progress_params: WorkDoneProgressParams::default(),
  })
  .unwrap()
}

/// The reference server evaluates a file it opens and reports where it
/// failed. Here the check does not lower a script's top-level expressions,
/// whose names depend on what the script ran before them, so `(moooo)`
/// shows nothing until the file runs, and running it reports the failure.
#[test]
fn diagnostics() {
  let Some(r) = Reference::find("lsp diagnostics") else {
    return;
  };
  let mut c = r.client("reference-diagnostics");
  let failure = open(&mut c, &r, "syntax-failure.repl");
  assert_eq!(c.diagnostics(&failure), []);
  let result = run_file(&mut c, &failure);
  assert!(result["error"].is_string(), "{result}");
  let failed = c.diagnostics(&failure);
  assert_eq!(failed.len(), 1, "{failed:?}");
  assert_eq!(failed[0].severity, Some(DiagnosticSeverity::ERROR));
  let ok = open(&mut c, &r, "syntax-ok.repl");
  assert_eq!(c.diagnostics(&ok), []);
  let result = run_file(&mut c, &ok);
  assert!(result["error"].is_null(), "{result}");
  c.shutdown();
}

#[test]
fn builtin_hovers_show_their_pages() {
  let Some(r) = Reference::find("lsp builtin hovers") else {
    return;
  };
  let mut c = r.client("reference-builtin-hover");
  let doc = open(&mut c, &r, "builtin-hover.repl");
  for (page, line) in [
    ("neq", 5),
    ("bitwise-and", 8),
    ("mult", 11),
    ("add", 14),
    ("sub", 17),
    ("div", 20),
    ("leq", 26),
    ("eq", 29),
    ("gt", 32),
    ("geq", 35),
  ] {
    let hover = c
      .hover(&doc, Position::new(line, 2))
      .unwrap_or_else(|| panic!("no hover for {page}"));
    let expected = r.doc_page(page);
    assert!(hover.contains(expected.trim()), "{page}: {hover}");
  }
  c.shutdown();
}

#[test]
fn overloads_hover_as_their_base_native() {
  let Some(r) = Reference::find("lsp overload hovers") else {
    return;
  };
  let mut c = r.client("reference-overload-hover");
  let doc = open(&mut c, &r, "builtin-overloads-hover.repl");
  for line in (14..=50).step_by(4) {
    let first = c.hover(&doc, Position::new(line, 8));
    let second = c.hover(&doc, Position::new(line + 1, 8));
    assert!(first.is_some(), "line {line}");
    assert_eq!(first, second, "line {line}");
  }
  c.shutdown();
}

/// The reference resolves `test.my-fun` as one name wherever the cursor is
/// in it; this server resolves the part under the cursor, so at the
/// reference's position (on `test`) it shows the module, and on `my-fun`
/// the function with its `@doc`.
#[test]
fn user_docs_hover() {
  let Some(r) = Reference::find("lsp user doc hover") else {
    return;
  };
  let mut c = r.client("reference-user-hover");
  let doc = open(&mut c, &r, "userdocs-hover.repl");
  let module = c.hover(&doc, Position::new(11, 2)).unwrap();
  assert!(module.contains("(module test G)"), "{module}");
  let member = c.hover(&doc, Position::new(11, 7)).unwrap();
  assert!(member.contains("This is my-fun documentation"), "{member}");
  c.shutdown();
}

/// As for hovers, the reference's first position (on `test` of
/// `test.my-fun-1`) finds the module here; on `my-fun-1` both positions
/// land on the defun, at its name.
#[test]
fn definitions() {
  let Some(r) = Reference::find("lsp definitions") else {
    return;
  };
  let mut c = r.client("reference-definition");
  let doc = open(&mut c, &r, "definition-request.repl");
  let module = c.definition(&doc, Position::new(13, 2)).unwrap();
  assert_eq!(module.range.start, Position::new(2, 8));
  let defun = Range::new(Position::new(5, 2), Position::new(6, 6));
  for at in [Position::new(13, 7), Position::new(9, 6)] {
    let location = c
      .definition(&doc, at)
      .unwrap_or_else(|| panic!("no definition at {at:?}"));
    assert_eq!(location.uri, doc);
    let r = location.range;
    assert!(
      defun.start <= r.start && r.end <= defun.end,
      "{at:?}: {r:?} is not within the defun {defun:?}"
    );
  }
  c.shutdown();
}

#[test]
fn renames_match_the_goldens() {
  let Some(r) = Reference::find("lsp renames") else {
    return;
  };
  let text = r.read("rename-test.repl");
  for (at, golden) in [
    (Position::new(12, 7), "rename-test.golden"),
    (Position::new(7, 6), "rename-test1.golden"),
  ] {
    let mut c = r.client("reference-rename");
    let doc = open(&mut c, &r, "rename-test.repl");
    let edit = c
      .request::<Rename>(RenameParams {
        text_document_position: position(&doc, at),
        new_name: "new-def".to_owned(),
        work_done_progress_params: WorkDoneProgressParams::default(),
      })
      .unwrap();
    let edits: Vec<lsp_types::TextEdit> = match edit.document_changes {
      Some(DocumentChanges::Edits(docs)) => docs
        .into_iter()
        .filter(|d| d.text_document.uri == doc)
        .flat_map(|d| d.edits)
        .map(|e| match e {
          OneOf::Left(e) => e,
          OneOf::Right(e) => e.text_edit,
        })
        .collect(),
      _ => edit.changes.and_then(|mut c| c.remove(&doc)).unwrap_or_default(),
    };
    assert_eq!(apply(&text, &edits), r.read(golden), "{golden}");
    c.shutdown();
  }
}

#[test]
fn dependencies_across_files() {
  let Some(r) = Reference::find("lsp dependencies") else {
    return;
  };
  let mut c = r.client("reference-dependency");
  let load = open(&mut c, &r, "dependency-load.repl");
  assert_eq!(c.diagnostics(&load), []);
  let jump = open(&mut c, &r, "jump-to-definition-other-file.repl");
  let location = c.definition(&jump, Position::new(3, 7)).unwrap();
  assert_eq!(location.uri, c.uri("definition-request.repl"));
  c.shutdown();
}
