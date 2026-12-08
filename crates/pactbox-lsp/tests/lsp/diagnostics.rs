//! Pinpoint syntax errors, delimiter quick fixes, REPL & top-level
//! undefined-symbol detection, and zero-false-positive verification.

use lsp_types::request::CodeActionRequest;
use lsp_types::{
  CodeAction, CodeActionContext, CodeActionOrCommand, CodeActionParams, Diagnostic, DiagnosticSeverity, NumberOrString,
  PartialResultParams, Range, Uri, WorkDoneProgressParams,
};

use crate::support::{Client, apply, document, workspace};

const FREE_TOKEN: &str = "(namespace 'free)
(module token GOV
  (defcap GOV () true)
  (defcap TRANSFER (sender:string receiver:string amount:decimal)
    @managed amount TRANSFER-mgr
    true)
  (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal)
    (- managed requested))
  (defun transfer:string (sender:string receiver:string amount:decimal)
    (with-capability (TRANSFER sender receiver amount)
      receiver)))
";

fn code_of(d: &Diagnostic) -> &str {
  match &d.code {
    Some(NumberOrString::String(c)) => c,
    _ => "",
  }
}

fn quick_fixes(c: &mut Client, uri: &Uri, d: &Diagnostic) -> Vec<CodeAction> {
  c.request::<CodeActionRequest>(CodeActionParams {
    text_document: document(uri),
    range: d.range,
    context: CodeActionContext {
      diagnostics: vec![d.clone()],
      only: None,
      trigger_kind: None,
    },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  })
  .unwrap_or_default()
  .into_iter()
  .filter_map(|a| match a {
    CodeActionOrCommand::CodeAction(a) => Some(a),
    CodeActionOrCommand::Command(_) => None,
  })
  .collect()
}

fn applied(text: &str, uri: &Uri, action: &CodeAction) -> String {
  let edits = action
    .edit
    .as_ref()
    .and_then(|e| e.changes.as_ref())
    .and_then(|c| c.get(uri))
    .unwrap();
  apply(text, edits)
}

#[test]
fn unclosed_paren_before_use_pinpoints_opening_line_and_flags_undefined_symbols() {
  let repl = "\
(begin-tx \"Setup\")
(use free.token)
(commit-tx)
(ss ss
(begin-tx \"Refusals\")
(use free.token)
(env-sigs [{ \"key\": \"bob-key\", \"caps\": [(TRANSFER \"bob\" \"alice\" 50.0)] }])
";
  let root = workspace("unclosed-before-use", &[("token.pact", FREE_TOKEN)]);
  let mut c = Client::start(root);
  let uri = c.open("test.repl", repl);
  let ds = c.diagnostics(&uri);

  // Unclosed `(` must be reported on line 3 (`(ss ss`), NOT raw parser token soup on line 5 (`use`).
  let unclosed = ds
    .iter()
    .find(|d| code_of(d) == "unclosed-delimiter")
    .unwrap_or_else(|| panic!("expected unclosed-delimiter diagnostic, got: {ds:#?}"));
  assert_eq!(unclosed.range.start.line, 3, "{unclosed:#?}");
  assert!(unclosed.message.contains("Unclosed `(`"), "{}", unclosed.message);
  assert!(unclosed.message.contains("missing `)`"), "{}", unclosed.message);
  assert!(!unclosed.message.contains("letstar"), "{}", unclosed.message);
  assert!(!unclosed.message.contains("IDENT"), "{}", unclosed.message);
  let related = unclosed.related_information.as_ref().expect("related info");
  assert_eq!(related[0].location.range.start.line, 5, "{related:#?}");

  // Quick fix inserts `)` at the end of line 3 (`(ss ss)`), leaving line 4 intact.
  let fixes = quick_fixes(&mut c, &uri, unclosed);
  let insert_fix = fixes
    .iter()
    .find(|a| a.title == "Insert missing `)`")
    .unwrap_or_else(|| panic!("expected Insert missing `)` quick fix, got: {fixes:#?}"));
  let updated = applied(repl, &uri, insert_fix);
  assert!(updated.contains("(ss ss)\n(begin-tx \"Refusals\")"), "{updated}");

  // Both undefined `ss` symbols on line 3 are reported even though line 3 has an unclosed `(`.
  let unbound_ss: Vec<&Diagnostic> = ds
    .iter()
    .filter(|d| code_of(d) == "unbound-name" && d.message.contains("`ss`"))
    .collect();
  assert_eq!(unbound_ss.len(), 2, "{ds:#?}");
  assert!(unbound_ss.iter().all(|d| d.range.start.line == 3), "{unbound_ss:#?}");
  assert!(
    unbound_ss.iter().all(|d| d.severity == Some(DiagnosticSeverity::ERROR)),
    "{unbound_ss:#?}"
  );

  // `TRANSFER` on line 6 is NOT falsely flagged as undefined.
  assert!(
    !ds.iter().any(|d| d.message.contains("TRANSFER")),
    "unexpected diagnostic on TRANSFER: {ds:#?}"
  );
  c.shutdown();
}

#[test]
fn mismatched_unclosed_eof_and_extra_delimiters_have_clear_messages_and_quick_fixes() {
  let root = workspace("delims", &[]);
  let mut c = Client::start(root);

  // Mismatched delimiter: `[x)` -> expected `]`, found `)`.
  let mismatched_src = "(module m g (defcap g () true) (defun f (x) [x))";
  let mismatched_uri = c.open("mismatched.pact", mismatched_src);
  let ds = c.diagnostics(&mismatched_uri);
  let mm = ds
    .iter()
    .find(|d| code_of(d) == "mismatched-delimiter")
    .unwrap_or_else(|| panic!("expected mismatched-delimiter, got: {ds:#?}"));
  assert!(
    mm.message.contains("expected `]`, found `)`"),
    "unexpected message: {}",
    mm.message
  );
  assert!(mm.related_information.is_some());
  let fixes = quick_fixes(&mut c, &mismatched_uri, mm);
  let replace = fixes
    .iter()
    .find(|a| a.title == "Replace `)` with `]`")
    .unwrap_or_else(|| panic!("missing replace fix: {fixes:#?}"));
  assert!(applied(mismatched_src, &mismatched_uri, replace).contains("[x])"));

  // Unclosed delimiter at EOF.
  let eof_src = "(+ 1 2";
  let eof_uri = c.open("eof.repl", eof_src);
  let ds = c.diagnostics(&eof_uri);
  let unclosed = ds
    .iter()
    .find(|d| code_of(d) == "unclosed-delimiter")
    .unwrap_or_else(|| panic!("expected unclosed-delimiter at EOF, got: {ds:#?}"));
  assert_eq!(unclosed.range.start.character, 0);
  let fixes = quick_fixes(&mut c, &eof_uri, unclosed);
  let insert = fixes.iter().find(|a| a.title == "Insert missing `)`").unwrap();
  assert_eq!(applied(eof_src, &eof_uri, insert), "(+ 1 2)");

  // Extra closing parenthesis.
  let extra_src = "(+ 1 2))";
  let extra_uri = c.open("extra.repl", extra_src);
  let ds = c.diagnostics(&extra_uri);
  let extra = ds
    .iter()
    .find(|d| d.message.contains("Unexpected `)`"))
    .unwrap_or_else(|| panic!("expected unexpected `)`, got: {ds:#?}"));
  let fixes = quick_fixes(&mut c, &extra_uri, extra);
  let remove = fixes.iter().find(|a| a.title == "Remove extra `)`").unwrap();
  assert_eq!(applied(extra_src, &extra_uri, remove), "(+ 1 2)");

  // Friendly messages for module without definitions and invalid base type.
  let empty_mod = c.open("empty.pact", "(module m \"k\" (bless \"hash\"))");
  let ds = c.diagnostics(&empty_mod);
  assert!(
    ds.iter()
      .any(|d| d.message.contains("at least one definition") && !d.message.contains("IDENT")),
    "{ds:#?}"
  );

  let bad_type = c.open("bad_type.pact", "(module m g (defcap g () true) (defun f (x:bogus) x))");
  let ds = c.diagnostics(&bad_type);
  assert!(ds.iter().any(|d| d.message.contains("Unknown type `bogus`")), "{ds:#?}");
  c.shutdown();
}

#[test]
fn undefined_symbols_and_suggestions_in_repl_and_multi_error_modules() {
  let lib = "(module lib g (defcap g () true) (defun helper:integer () 1) (defun transfer:string (a:string) a))";
  let root = workspace("undef-suggestions", &[("lib.pact", lib)]);
  let mut c = Client::start(root);

  // REPL script: typo (`lenght`), unimported workspace symbol (`helper`), bad qualified member (`lib.transfere`),
  // and bad import list `(use lib [missing])`.
  let repl = "\
(lenght [1 2])
(helper)
(lib.transfere \"a\")
(use lib [missing])
(defun ok-helper (x) (+ x 1))
(ok-helper 5)
(defun bad-helper () (+ 1 nope))
";
  let uri = c.open("script.repl", repl);
  let ds = c.diagnostics(&uri);

  let typo = ds
    .iter()
    .find(|d| d.message.contains("`lenght`"))
    .unwrap_or_else(|| panic!("{ds:#?}"));
  assert_eq!(typo.severity, Some(DiagnosticSeverity::ERROR));
  assert_eq!(code_of(typo), "unbound-name");
  assert!(typo.message.contains("did you mean `length`"), "{}", typo.message);

  let unimported = ds
    .iter()
    .find(|d| d.message.contains("`helper`"))
    .unwrap_or_else(|| panic!("{ds:#?}"));
  assert_eq!(unimported.severity, Some(DiagnosticSeverity::ERROR));
  assert!(
    unimported.message.contains("defined in `lib`"),
    "{}",
    unimported.message
  );

  let member = ds
    .iter()
    .find(|d| d.message.contains("`transfere`"))
    .unwrap_or_else(|| panic!("{ds:#?}"));
  assert_eq!(member.severity, Some(DiagnosticSeverity::ERROR));
  assert_eq!(code_of(member), "no-such-member");
  assert!(member.message.contains("did you mean `transfer`"), "{}", member.message);

  let bad_import = ds
    .iter()
    .find(|d| d.message.contains("`missing`"))
    .unwrap_or_else(|| panic!("{ds:#?}"));
  assert_eq!(bad_import.severity, Some(DiagnosticSeverity::ERROR));
  assert_eq!(code_of(bad_import), "no-such-member");

  let bad_repl_def = ds
    .iter()
    .find(|d| d.message.contains("`nope`"))
    .unwrap_or_else(|| panic!("{ds:#?}"));
  assert_eq!(bad_repl_def.severity, Some(DiagnosticSeverity::ERROR));

  // `ok-helper` is defined at top level in the REPL script -> zero errors on it.
  assert!(!ds.iter().any(|d| d.message.contains("ok-helper")), "{ds:#?}");

  // Module with 3 undefined symbols: ALL 3 must be reported at once (not just the 1st).
  let multi = "\
(module m g
  (defcap g () true)
  (defun a () foo)
  (defun b () bar)
  (defun c () baz))
";
  let multi_uri = c.open("multi.pact", multi);
  let ds = c.diagnostics(&multi_uri);
  for name in ["`foo`", "`bar`", "`baz`"] {
    assert!(
      ds.iter()
        .any(|d| d.severity == Some(DiagnosticSeverity::ERROR) && d.message.contains(name)),
      "expected error for {name} in {ds:#?}"
    );
  }
  c.shutdown();
}

#[test]
fn valid_pact_and_repl_patterns_have_zero_false_positives() {
  let root = workspace("no-false-positives", &[("token.pact", FREE_TOKEN)]);
  let mut c = Client::start(root);

  // Module + top-level `(create-table ...)` + `@model` + Pact 5 special forms.
  let pact = "(module vault GOV
  (defcap GOV () true)
  (defschema row balance:decimal)
  (deftable rows:{row})
  (defun check-all:integer (x:integer)
    @model [(property (= result (+ x 1)))]
    (do
      (cond
        ((> x 0) (+ x 1))
        (try (+ x 1) (+ x 1)))))
  (defun guarded:guard ()
    (create-user-guard (GOV))))
(create-table rows)
";
  let pact_uri = c.open("vault.pact", pact);
  let errors: Vec<Diagnostic> = c
    .diagnostics(&pact_uri)
    .into_iter()
    .filter(|d| d.severity == Some(DiagnosticSeverity::ERROR))
    .collect();
  assert_eq!(errors, Vec::<Diagnostic>::new(), "{errors:#?}");

  // Script using `(load "token.pact")` and calling `transfer` bare + `(use free.token)` + `env-sigs`.
  let repl = r#"(begin-tx "load")
(load "token.pact")
(transfer "alice" "bob" 1.0)
(commit-tx)
(begin-tx "use")
(use free.token)
(env-sigs [{ "key": "k", "caps": [(TRANSFER "alice" "bob" 1.0)] }])
(commit-tx)
"#;
  let repl_uri = c.open("valid.repl", repl);
  let errors: Vec<Diagnostic> = c
    .diagnostics(&repl_uri)
    .into_iter()
    .filter(|d| d.severity == Some(DiagnosticSeverity::ERROR))
    .collect();
  assert_eq!(errors, Vec::<Diagnostic>::new(), "{errors:#?}");

  // Script with an unresolved external `(use external.unknown)` must NOT produce
  // a false-positive ERROR on bare symbols after it (only Warning `not-checked`).
  let ext_repl = "(use external.unknown)\n(some-external-fn 1)\n";
  let ext_uri = c.open("ext.repl", ext_repl);
  let ext_errors: Vec<Diagnostic> = c
    .diagnostics(&ext_uri)
    .into_iter()
    .filter(|d| d.severity == Some(DiagnosticSeverity::ERROR))
    .collect();
  assert_eq!(ext_errors, Vec::<Diagnostic>::new(), "{ext_errors:#?}");
  let _ = Range::default();
  c.shutdown();
}

#[test]
fn load_path_definition_returns_full_origin_selection_range() {
  use lsp_types::request::GotoDefinition;
  use lsp_types::{
    ClientCapabilities, GotoCapability, GotoDefinitionParams, GotoDefinitionResponse, Position,
    TextDocumentClientCapabilities, TextDocumentPositionParams,
  };

  let repl = "(load \"../src/token.pact\")\n";
  let root = workspace("load-link", &[("src/token.pact", FREE_TOKEN), ("tests/t.repl", repl)]);
  let caps = ClientCapabilities {
    text_document: Some(TextDocumentClientCapabilities {
      definition: Some(GotoCapability {
        link_support: Some(true),
        ..GotoCapability::default()
      }),
      ..TextDocumentClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let mut c = Client::start_with(root, caps, serde_json::Value::Null);
  let uri = c.open("tests/t.repl", repl);
  let token_uri = c.uri("src/token.pact");

  // Hovering/clicking on EITHER `token` (col 15) OR `pact` (col 21) highlights
  // the entire `../src/token.pact` path (cols 7..24), never splitting on `.` or `/`.
  for col in [8, 15, 21] {
    let resp = c
      .request::<GotoDefinition>(GotoDefinitionParams {
        text_document_position_params: TextDocumentPositionParams {
          text_document: document(&uri),
          position: Position::new(0, col),
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
      })
      .expect("definition response");
    let GotoDefinitionResponse::Link(links) = resp else {
      panic!("expected LocationLink, got {resp:?}");
    };
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target_uri, token_uri);
    assert_eq!(
      links[0].origin_selection_range,
      Some(Range::new(Position::new(0, 7), Position::new(0, 24))),
      "col {col} should highlight entire path"
    );
  }
  c.shutdown();
}
