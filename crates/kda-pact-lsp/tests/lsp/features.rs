//! One scripted exchange per feature beyond the basics.

use lsp_types::notification::{
  Cancel, DidChangeConfiguration, DidChangeWatchedFiles, DidChangeWorkspaceFolders, DidOpenTextDocument,
  Notification as _, Progress, ShowMessage,
};
use lsp_types::request::{
  CallHierarchyIncomingCalls, CallHierarchyOutgoingCalls, CallHierarchyPrepare, CodeActionRequest, CodeLensRequest,
  CodeLensResolve, DocumentDiagnosticRequest, DocumentLinkRequest, ExecuteCommand, FoldingRangeRequest,
  GotoImplementation, GotoTypeDefinition, HoverRequest, InlayHintRequest, OnTypeFormatting, PrepareRenameRequest,
  RangeFormatting, References, Rename, Request as _, ResolveCompletionItem, SelectionRangeRequest,
  TypeHierarchyPrepare, TypeHierarchySubtypes, TypeHierarchySupertypes, WorkDoneProgressCreate, WorkspaceConfiguration,
};
use lsp_types::{
  CallHierarchyIncomingCallsParams, CallHierarchyOutgoingCallsParams, CallHierarchyPrepareParams, ClientCapabilities,
  CodeActionContext, CodeActionOrCommand, CodeActionParams, CodeLensParams, Diagnostic, DiagnosticClientCapabilities,
  DiagnosticTag, DidChangeConfigurationParams, DidChangeWatchedFilesParams, DidChangeWorkspaceFoldersParams,
  DidOpenTextDocumentParams, DocumentChanges, DocumentDiagnosticParams, DocumentDiagnosticReport,
  DocumentDiagnosticReportResult, DocumentLinkParams, DocumentOnTypeFormattingParams, DocumentRangeFormattingParams,
  ExecuteCommandParams, FileChangeType, FileEvent, FoldingRangeKind, FoldingRangeParams, FormattingOptions,
  GotoDefinitionParams, GotoDefinitionResponse, HoverParams, InlayHintLabel, InlayHintParams, NumberOrString, OneOf,
  PartialResultParams, Position, Range, ReferenceContext, ReferenceParams, RenameParams, SelectionRangeParams,
  TextDocumentClientCapabilities, TextDocumentItem, TextEdit, TypeHierarchyPrepareParams, TypeHierarchySubtypesParams,
  TypeHierarchySupertypesParams, Uri, WindowClientCapabilities, WorkDoneProgressParams, WorkspaceClientCapabilities,
  WorkspaceEdit, WorkspaceFolder, WorkspaceFoldersChangeEvent,
};
use serde_json::json;

use crate::support::{Client, apply, document, find, labels, position, span_of, workspace};

const FUNGIBLE: &str = r#"(interface fungible
  @doc "Tokens."
  (defun transfer:string (sender:string receiver:string amount:decimal)
    @doc "Moves `amount`.")
  (defun get-balance:decimal (account:string)))
"#;

const TOKEN: &str = r#"(module token GOV
  @doc "A token."
  (implements fungible)
  (defcap GOV () (enforce-keyset "token-admin"))
  (defcap DEBIT (sender:string) @event true)
  (defschema account
    @doc "An account."
    balance:decimal)
  (deftable accounts:{account})
  (defconst MINIMUM 0.1)
  (defun debit (sender:string amount:decimal)
    (require-capability (DEBIT sender))
    (update accounts sender { 'balance: amount }))
  (defun get-balance:decimal (account:string)
    (with-read accounts account { 'balance := b } b))
  (defun transfer:string (sender:string receiver:string amount:decimal)
    (with-capability (DEBIT sender)
      (debit sender amount))
    receiver)
  (defun greet (name)
    (+ "hello " name)))
"#;

fn code_of(d: &Diagnostic) -> &str {
  match &d.code {
    Some(NumberOrString::String(c)) => c,
    _ => "",
  }
}

fn actions(c: &mut Client, uri: &Uri, range: Range, diagnostics: Vec<Diagnostic>) -> Vec<lsp_types::CodeAction> {
  c.request::<CodeActionRequest>(CodeActionParams {
    text_document: document(uri),
    range,
    context: CodeActionContext {
      diagnostics,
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

/// The text `action` leaves in the document `uri`, which holds `text`.
fn applied(text: &str, uri: &Uri, action: &lsp_types::CodeAction) -> String {
  let edits = action
    .edit
    .as_ref()
    .and_then(|e| e.changes.as_ref())
    .and_then(|c| c.get(uri))
    .unwrap();
  apply(text, edits)
}

fn find_action<'a>(actions: &'a [lsp_types::CodeAction], title: &str) -> &'a lsp_types::CodeAction {
  actions.iter().find(|a| a.title == title).unwrap_or_else(|| {
    panic!(
      "no `{title}` in {:?}",
      actions.iter().map(|a| &a.title).collect::<Vec<_>>()
    )
  })
}

fn renamed(edit: &WorkspaceEdit) -> Vec<(String, Vec<TextEdit>)> {
  let Some(DocumentChanges::Edits(docs)) = &edit.document_changes else {
    panic!("{edit:?}")
  };
  let mut out: Vec<(String, Vec<TextEdit>)> = docs
    .iter()
    .map(|d| {
      let name = d.text_document.uri.as_str().rsplit('/').next().unwrap().to_owned();
      let edits = d
        .edits
        .iter()
        .map(|e| match e {
          OneOf::Left(e) => e.clone(),
          OneOf::Right(e) => e.text_edit.clone(),
        })
        .collect();
      (name, edits)
    })
    .collect();
  out.sort_by(|a, b| a.0.cmp(&b.0));
  out
}

#[test]
fn lints_report_unused_shadowed_and_unreachable_code() {
  let text = r#"(module m GOV
  (defcap GOV () true)
  (use token [debit get-balance])
  (defconst UNUSED 1)
  (defun f:integer (x:integer)
    (let ((y 1) (z x))
      (let ((x 3))
        (enforce false "no")
        (+ x z))))
  (defun g () (get-balance "a")))
"#;
  let root = workspace("lints", &[("fungible.pact", FUNGIBLE), ("token.pact", TOKEN)]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);
  let ds = c.diagnostics(&uri);
  let lint = |code: &str| ds.iter().filter(|d| code_of(d) == code).collect::<Vec<_>>();

  let unused = lint("unused-local");
  assert_eq!(unused.len(), 1, "{ds:#?}");
  assert_eq!(unused[0].range, span_of(text, "y", 0));
  assert_eq!(unused[0].tags, Some(vec![DiagnosticTag::UNNECESSARY]));

  let imports = lint("unused-import");
  assert_eq!(imports.len(), 1, "{ds:#?}");
  assert_eq!(imports[0].range, span_of(text, "debit", 0));

  let defs = lint("unused-definition");
  assert_eq!(defs.len(), 1, "{ds:#?}");
  assert_eq!(defs[0].range, span_of(text, "UNUSED", 0));

  let shadows = lint("shadowing");
  assert_eq!(shadows.len(), 1, "{ds:#?}");
  assert_eq!(shadows[0].range, span_of(text, "x 3", 0).start.pipe_range(1));
  let related = shadows[0].related_information.as_ref().unwrap();
  assert_eq!(related[0].location.range.start, find(text, "x:integer", 0, 0));

  let unreachable = lint("unreachable");
  assert_eq!(unreachable.len(), 1, "{ds:#?}");
  assert_eq!(unreachable[0].range, span_of(text, "(+ x z)", 0));
  assert_eq!(lint("missing-docs"), Vec::<&Diagnostic>::new());

  // Settings switch lints on and off.
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"lints": {"missingDocs": true, "unusedLocals": false}}}),
  });
  let ds = c.diagnostics(&uri);
  assert!(ds.iter().any(|d| code_of(d) == "missing-docs"), "{ds:#?}");
  assert!(!ds.iter().any(|d| code_of(d) == "unused-local"), "{ds:#?}");
  c.shutdown();
}

trait PipeRange {
  fn pipe_range(self, len: u32) -> Range;
}

impl PipeRange for Position {
  fn pipe_range(self, len: u32) -> Range {
    Range::new(self, Position::new(self.line, self.character + len))
  }
}

#[test]
fn diagnostics_are_pulled_when_the_client_asks_for_them() {
  let root = workspace("pull", &[]);
  let caps = ClientCapabilities {
    text_document: Some(TextDocumentClientCapabilities {
      diagnostic: Some(DiagnosticClientCapabilities::default()),
      ..TextDocumentClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let mut c = Client::start_with(root, caps, serde_json::Value::Null);
  let uri = c.open(
    "m.pact",
    "(module m g (defcap g () true) (defun f:integer () (+ 1 \"a\")))",
  );
  let pull = |c: &mut Client, previous: Option<String>| {
    c.request::<DocumentDiagnosticRequest>(DocumentDiagnosticParams {
      text_document: document(&uri),
      identifier: None,
      previous_result_id: previous,
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
  };
  let DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Full(full)) = pull(&mut c, None) else {
    panic!()
  };
  let report = full.full_document_diagnostic_report;
  assert_eq!(report.items.len(), 1, "{:?}", report.items);
  assert_eq!(code_of(&report.items[0]), "type");
  let again = pull(&mut c, report.result_id);
  assert!(
    matches!(
      again,
      DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Unchanged(_))
    ),
    "{again:?}"
  );
  // Nothing is pushed to a client that pulls.
  c.request::<HoverRequest>(HoverParams {
    text_document_position_params: position(&uri, Position::new(0, 1)),
    work_done_progress_params: WorkDoneProgressParams::default(),
  });
  assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
  c.shutdown();
}

#[test]
fn modules_of_other_workspace_files_are_checked_against() {
  let user = "(module user g (defcap g () true) (defun f:string () (token.greet 1)))";
  let root = workspace("cross", &[("fungible.pact", FUNGIBLE), ("token.pact", TOKEN)]);
  let mut c = Client::start(root);
  let uri = c.open("user.pact", user);
  let ds = c.diagnostics(&uri);
  // `token` lowers from its own file, so the call is type checked rather
  // than reported as not checked.
  assert!(ds.iter().any(|d| code_of(d) == "type"), "{ds:#?}");
  assert!(!ds.iter().any(|d| code_of(d) == "not-checked"), "{ds:#?}");
  c.shutdown();
}

#[test]
fn hover_shows_inferred_types_values_schemas_and_metadata() {
  let root = workspace("hover-types", &[("fungible.pact", FUNGIBLE)]);
  let mut c = Client::start(root);
  let uri = c.open("token.pact", TOKEN);
  let greet = c.hover(&uri, find(TOKEN, "greet", 0, 1)).unwrap();
  assert!(greet.contains("`string -> string`"), "{greet}");
  let table = c.hover(&uri, find(TOKEN, "accounts:", 0, 1)).unwrap();
  assert!(table.contains("balance:decimal"), "{table}");
  let constant = c.hover(&uri, find(TOKEN, "MINIMUM", 0, 1)).unwrap();
  assert!(constant.contains("value: `0.1`"), "{constant}");
  let event = c.hover(&uri, find(TOKEN, "DEBIT (", 0, 1)).unwrap();
  assert!(event.contains("an event"), "{event}");
  // What acquiring a capability gives is a capability, as the checker words it.
  assert!(event.contains("-> capability`"), "{event}");
  let debit = c.hover(&uri, find(TOKEN, "debit", 0, 1)).unwrap();
  assert!(debit.contains("requires `DEBIT`"), "{debit}");
  let module = c.hover(&uri, find(TOKEN, "token", 0, 1)).unwrap();
  assert!(module.contains("implements `fungible`"), "{module}");
  assert!(module.contains("governed by the capability `GOV`"), "{module}");
  assert!(module.contains("token.pact:1]("), "{module}");
  let keyset = c.hover(&uri, find(TOKEN, "token-admin", 0, 1)).unwrap();
  assert!(keyset.contains("keyset \"token-admin\""), "{keyset}");
  c.shutdown();
}

#[test]
fn inlay_hints_name_parameters_and_inferred_types() {
  let root = workspace("inlay", &[("fungible.pact", FUNGIBLE)]);
  let mut c = Client::start(root);
  let uri = c.open("token.pact", TOKEN);
  let hints = c
    .request::<InlayHintRequest>(InlayHintParams {
      text_document: document(&uri),
      range: Range::new(Position::new(0, 0), Position::new(100, 0)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let labels: Vec<(Position, String)> = hints
    .iter()
    .map(|h| {
      let InlayHintLabel::String(l) = &h.label else { panic!() };
      (h.position, l.clone())
    })
    .collect();
  assert!(
    labels.contains(&(find(TOKEN, "greet", 0, 5), ":string".to_owned())),
    "{labels:?}"
  );
  assert!(
    labels.contains(&(find(TOKEN, "name)", 0, 4), ":string".to_owned())),
    "{labels:?}"
  );
  // `update`'s documented parameters, except where the argument says it.
  assert!(
    labels.contains(&(find(TOKEN, "accounts sender", 0, 0), "table:".to_owned())),
    "{labels:?}"
  );
  // A hint carries the edit that writes the annotation.
  let typed = hints.iter().find(|h| h.position == find(TOKEN, "greet", 0, 5)).unwrap();
  assert_eq!(typed.text_edits.as_ref().unwrap()[0].new_text, ":string");

  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"inlayHints": {"parameterNames": false}}}),
  });
  let hints = c
    .request::<InlayHintRequest>(InlayHintParams {
      text_document: document(&uri),
      range: Range::new(Position::new(0, 0), Position::new(100, 0)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert!(
    hints.iter().all(|h| h.kind == Some(lsp_types::InlayHintKind::TYPE)),
    "{hints:?}"
  );
  c.shutdown();
}

#[test]
fn quick_fixes_import_correct_and_remove() {
  let lib = "(module lib g (defcap g () true) (defun helper:integer () 1))";
  let text = "(module m g\n  (defcap g () true)\n  (defun f () (helper))\n  (defun h () (lenght [1]))\n  (defun k () (let ((a 1) (b 2)) b)))";
  let root = workspace("fixes", &[("lib.pact", lib)]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);
  let ds = c.diagnostics(&uri);

  let unbound = actions(&mut c, &uri, span_of(text, "helper", 0), Vec::new());
  let import = find_action(&unbound, "Import `helper` from `lib`");
  assert!(applied(text, &uri, import).contains("(use lib [helper])\n  (defcap g"));
  let qualify = find_action(&unbound, "Qualify as `lib.helper`");
  assert!(applied(text, &uri, qualify).contains("(lib.helper)"));

  let typo = actions(&mut c, &uri, span_of(text, "lenght", 0), Vec::new());
  let fix = find_action(&typo, "Change to `length`");
  assert!(applied(text, &uri, fix).contains("(length [1])"));

  let unused: Vec<Diagnostic> = ds.iter().filter(|d| code_of(d) == "unused-local").cloned().collect();
  assert_eq!(unused.len(), 1, "{ds:#?}");
  let remove = actions(&mut c, &uri, unused[0].range, unused.clone());
  let fix = find_action(&remove, "Remove `a`");
  assert_eq!(fix.is_preferred, Some(true));
  let out = applied(text, &uri, fix);
  assert!(out.contains("(let ((b 2)) b)"), "{out}");
  c.shutdown();
}

#[test]
fn refactorings_rewrite_lets_and_extract_expressions() {
  let text = "(module m g\n  (defcap g () true)\n  (defun f (x:integer)\n    (let ((y (+ x 1)))\n      (* y 2))))";
  let root = workspace("refactor", &[]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);

  let at_let = actions(&mut c, &uri, span_of(text, "let", 0), Vec::new());
  let star = find_action(&at_let, "Convert to `let*`");
  assert!(applied(text, &uri, star).contains("(let* ((y"));

  let at_y = actions(&mut c, &uri, span_of(text, "y 2", 0).start.pipe_range(1), Vec::new());
  let inline = find_action(&at_y, "Inline `y`");
  assert!(
    applied(text, &uri, inline).contains("(defun f (x:integer)\n    (* (+ x 1) 2))"),
    "{}",
    applied(text, &uri, inline)
  );

  let extract = actions(&mut c, &uri, span_of(text, "(+ x 1)", 0), Vec::new());
  let into_let = find_action(&extract, "Extract into `let` as `value`");
  let out = applied(text, &uri, into_let);
  assert!(
    out.contains("(let ((value (+ x 1)))\n    (let ((y value)))") || out.contains("(let ((value (+ x 1)))"),
    "{out}"
  );
  let into_fn = find_action(&extract, "Extract into function `extracted`");
  let out = applied(text, &uri, into_fn);
  assert!(out.contains("(defun extracted (x:integer)\n    (+ x 1))"), "{out}");
  assert!(out.contains("(let ((y (extracted x)))"), "{out}");

  let at_f = actions(&mut c, &uri, span_of(text, "f (", 0).start.pipe_range(1), Vec::new());
  let doc = find_action(&at_f, "Add `@doc` to `f`");
  assert!(applied(text, &uri, doc).contains("(defun f (x:integer)\n    @doc \"\""));
  c.shutdown();
}

#[test]
fn interface_stubs_capabilities_and_annotations() {
  let text = "(module t g\n  (defcap g () true)\n  (implements fungible)\n  (defun get-balance:decimal (account:string) 1.0))\n(module u g\n  (defcap g () true)\n  (defcap DEBIT (s:string) true)\n  (defun debit (s:string)\n    (require-capability (DEBIT s))\n    s)\n  (defun pay () (debit \"a\"))\n  (defun greet (name) (+ \"hi \" name)))";
  let root = workspace("stubs", &[("fungible.pact", FUNGIBLE)]);
  let mut c = Client::start(root);
  let uri = c.open("t.pact", text);
  c.diagnostics(&uri);

  let at_impl = actions(&mut c, &uri, span_of(text, "fungible", 0), Vec::new());
  let stub = find_action(&at_impl, "Implement `transfer`");
  let out = applied(text, &uri, stub);
  assert!(
    out.contains("(defun transfer:string (sender:string receiver:string amount:decimal)\n    @doc \"Moves `amount`.\"\n    (enforce false \"not implemented\"))"),
    "{out}"
  );

  let at_call = actions(
    &mut c,
    &uri,
    span_of(text, "debit \"a\"", 0).start.pipe_range(1),
    Vec::new(),
  );
  let wrap = find_action(&at_call, "Wrap in `(with-capability (DEBIT s) ...)`");
  assert!(applied(text, &uri, wrap).contains("(defun pay () (with-capability (DEBIT s)\n    (debit \"a\")))"));

  let at_greet = actions(&mut c, &uri, span_of(text, "greet", 0), Vec::new());
  let annotate = find_action(&at_greet, "Annotate with `string`");
  assert!(applied(text, &uri, annotate).contains("(defun greet:string (name)"));
  c.shutdown();
}

#[test]
fn navigation_finds_types_implementations_links_and_hierarchies() {
  let test = "(load \"token.pact\")\n(token.debit \"a\" 1.0)\n";
  let root = workspace(
    "navigation-more",
    &[("fungible.pact", FUNGIBLE), ("token.pact", TOKEN), ("test.repl", test)],
  );
  let mut c = Client::start(root);
  let token = c.uri("token.pact");
  let fungible = c.uri("fungible.pact");
  let tests = c.open("test.repl", test);

  let at = |uri: &Uri, p: Position| GotoDefinitionParams {
    text_document_position_params: position(uri, p),
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  };
  let Some(GotoDefinitionResponse::Scalar(schema)) =
    c.request::<GotoTypeDefinition>(at(&token, find(TOKEN, "accounts sender", 0, 1)))
  else {
    panic!()
  };
  assert_eq!(schema.range.start, find(TOKEN, "account\n", 0, 0));

  let Some(GotoDefinitionResponse::Array(impls)) =
    c.request::<GotoImplementation>(at(&fungible, find(FUNGIBLE, "get-balance", 0, 1)))
  else {
    panic!()
  };
  assert_eq!(impls.len(), 1, "{impls:?}");
  assert_eq!(
    (impls[0].uri.clone(), impls[0].range.start),
    (token.clone(), find(TOKEN, "get-balance", 0, 0))
  );

  let links = c
    .request::<DocumentLinkRequest>(DocumentLinkParams {
      text_document: document(&tests),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  assert_eq!(links.len(), 1);
  assert_eq!(links[0].target.as_ref(), Some(&token));
  assert_eq!(links[0].range, span_of(test, "token.pact", 0));

  let items = c
    .request::<CallHierarchyPrepare>(CallHierarchyPrepareParams {
      text_document_position_params: position(&token, find(TOKEN, "debit (", 0, 1)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let incoming = c
    .request::<CallHierarchyIncomingCalls>(CallHierarchyIncomingCallsParams {
      item: items[0].clone(),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let mut callers: Vec<&str> = incoming.iter().map(|i| i.from.name.as_str()).collect();
  callers.sort_unstable();
  assert_eq!(callers, ["test.repl", "transfer"]);
  let outgoing = c
    .request::<CallHierarchyOutgoingCalls>(CallHierarchyOutgoingCallsParams {
      item: items[0].clone(),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  assert_eq!(
    outgoing.iter().map(|o| o.to.name.as_str()).collect::<Vec<_>>(),
    ["DEBIT"]
  );

  let iface = c
    .request::<TypeHierarchyPrepare>(TypeHierarchyPrepareParams {
      text_document_position_params: position(&fungible, find(FUNGIBLE, "fungible", 0, 1)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let subtypes = c
    .request::<TypeHierarchySubtypes>(TypeHierarchySubtypesParams {
      item: iface[0].clone(),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  assert_eq!(subtypes.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["token"]);
  let supertypes = c
    .request::<TypeHierarchySupertypes>(TypeHierarchySupertypesParams {
      item: subtypes[0].clone(),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  assert_eq!(
    supertypes.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
    ["fungible"]
  );
  c.shutdown();
}

#[test]
fn keysets_and_modules_are_found_and_renamed_everywhere() {
  let setup = "(define-keyset \"token-admin\" (read-keyset \"ks\"))\n(load \"token.pact\")\n(token.greet \"x\")\n";
  let root = workspace(
    "rename-more",
    &[
      ("fungible.pact", FUNGIBLE),
      ("token.pact", TOKEN),
      ("setup.repl", setup),
    ],
  );
  let mut c = Client::start(root);
  let token = c.uri("token.pact");
  let refs = c
    .request::<References>(ReferenceParams {
      text_document_position: position(&token, find(TOKEN, "token-admin", 0, 2)),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
      context: ReferenceContext {
        include_declaration: true,
      },
    })
    .unwrap();
  assert_eq!(refs.len(), 2);

  let prepared = c.request::<PrepareRenameRequest>(position(&token, find(TOKEN, "token-admin", 0, 2)));
  assert!(prepared.is_some());
  let edit = c
    .request::<Rename>(RenameParams {
      text_document_position: position(&token, find(TOKEN, "token-admin", 0, 2)),
      new_name: "ns.admin".to_owned(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let files = renamed(&edit);
  assert_eq!(files.len(), 2);
  assert!(files.iter().all(|(_, e)| e[0].new_text == "ns.admin"));
  assert_eq!(files[1].1[0].range, span_of(TOKEN, "token-admin", 0));

  let edit = c
    .request::<Rename>(RenameParams {
      text_document_position: position(&token, find(TOKEN, "token", 0, 1)),
      new_name: "coin".to_owned(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let files = renamed(&edit);
  assert_eq!(
    files.iter().map(|(f, e)| (f.as_str(), e.len())).collect::<Vec<_>>(),
    [("setup.repl", 1), ("token.pact", 1)]
  );

  let natives = c.request_error::<PrepareRenameRequest>(position(&token, find(TOKEN, "update", 0, 1)));
  assert!(natives.contains("native"), "{natives}");
  let clash = c.request_error::<Rename>(RenameParams {
    text_document_position: position(&token, find(TOKEN, "greet", 0, 1)),
    new_name: "debit".to_owned(),
    work_done_progress_params: WorkDoneProgressParams::default(),
  });
  assert!(clash.contains("already defined"), "{clash}");
  c.shutdown();
}

#[test]
fn completion_offers_snippets_context_and_imports() {
  let caps = ClientCapabilities {
    text_document: Some(TextDocumentClientCapabilities {
      completion: Some(lsp_types::CompletionClientCapabilities {
        completion_item: Some(lsp_types::CompletionItemCapability {
          snippet_support: Some(true),
          ..lsp_types::CompletionItemCapability::default()
        }),
        ..lsp_types::CompletionClientCapabilities::default()
      }),
      ..TextDocumentClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let text = "(module m g\n  (defcap g () true)\n  (defcap CAP () true)\n  (deftable t:{s})\n  (defschema s a:integer)\n  ()\n  (defun f ()\n    (with-capability ())\n    (insert )\n    (keyset-ref-guard \"\")\n    (gre)))";
  let root = workspace("completion-more", &[("fungible.pact", FUNGIBLE), ("token.pact", TOKEN)]);
  let mut c = Client::start_with(root, caps, serde_json::Value::Null);
  let uri = c.open("m.pact", text);

  let body = c.completion(&uri, find(text, "()\n  (defun", 0, 1));
  let names = labels(&body);
  assert!(
    names.contains(&"defun") && names.contains(&"defcap @managed"),
    "{names:?}"
  );
  let defun = body.iter().find(|i| i.label == "defun").unwrap();
  assert_eq!(defun.insert_text_format, Some(lsp_types::InsertTextFormat::SNIPPET));
  let expression = labels(&c.completion(&uri, find(text, "(gre", 0, 1))).contains(&"let");
  assert!(expression);

  let caps_only = c.completion(&uri, find(text, "())", 0, 1));
  assert_eq!(labels(&caps_only), ["g", "CAP"]);
  let tables = c.completion(&uri, find(text, "insert ", 0, 7));
  assert_eq!(labels(&tables), ["t"]);
  let keysets = c.completion(&uri, find(text, "\"\")", 0, 1));
  assert_eq!(labels(&keysets), ["token-admin"]);

  let imports = c.completion(&uri, find(text, "(gre", 0, 4));
  let greet = imports.iter().find(|i| i.label == "greet").unwrap();
  let edit = &greet.additional_text_edits.as_ref().unwrap()[0];
  assert_eq!(edit.new_text, "(use token)\n  ");
  assert_eq!(edit.range.start, find(text, "(defcap g", 0, 0));
  let resolved = c.request::<ResolveCompletionItem>(greet.clone());
  let Some(lsp_types::Documentation::MarkupContent(doc)) = resolved.documentation else {
    panic!()
  };
  assert!(doc.value.contains("(defun greet (name))"), "{}", doc.value);
  c.shutdown();
}

#[test]
fn folding_selection_and_partial_formatting() {
  let text = "; one\n; two\n(module m g\n  (defcap g () true)\n  (defun f ()\n    (+ 1\n       2)))\n(module   n g (defcap g () true))\n";
  let root = workspace("ranges", &[]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);
  let folds = c
    .request::<FoldingRangeRequest>(FoldingRangeParams {
      text_document: document(&uri),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let spans: Vec<(u32, u32, bool)> = folds
    .iter()
    .map(|f| (f.start_line, f.end_line, f.kind == Some(FoldingRangeKind::Comment)))
    .collect();
  assert_eq!(spans, [(0, 1, true), (2, 6, false), (4, 6, false), (5, 6, false)]);

  let selection = c
    .request::<SelectionRangeRequest>(SelectionRangeParams {
      text_document: document(&uri),
      positions: vec![find(text, "2)", 0, 0)],
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let mut chain = Vec::new();
  let mut at = Some(&selection[0]);
  while let Some(r) = at {
    chain.push(r.range);
    at = r.parent.as_deref();
  }
  assert_eq!(chain[0], span_of(text, "2", 0));
  assert_eq!(chain[1].start, find(text, "(+ 1", 0, 0));
  assert_eq!(chain[2].start, find(text, "(defun", 0, 0));

  let options = FormattingOptions::default();
  let edits = c
    .request::<RangeFormatting>(DocumentRangeFormattingParams {
      text_document: document(&uri),
      range: span_of(text, "module   n", 0),
      options: options.clone(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let out = apply(text, &edits);
  assert!(out.contains("(module n g"), "{out}");
  assert!(
    out.contains("(+ 1\n       2)"),
    "only the module in range changes: {out}"
  );

  let typed = c
    .request::<OnTypeFormatting>(DocumentOnTypeFormattingParams {
      text_document_position: position(&uri, find(text, "))\n", 1, 2)),
      ch: ")".to_owned(),
      options,
    })
    .unwrap();
  assert!(apply(text, &typed).contains("(module n g"));
  c.shutdown();
}

#[test]
fn code_lenses_count_references_and_run_scripts() {
  let script = "(begin-tx)\n(load \"fungible.pact\")\n(load \"token.pact\")\n(commit-tx)\n(expect \"one\" 1 1)\n(expect \"two\" 2 3)\n";
  let root = workspace(
    "lens",
    &[("fungible.pact", FUNGIBLE), ("token.pact", TOKEN), ("t.repl", script)],
  );
  let mut c = Client::start(root);
  let token = c.uri("token.pact");
  let lenses = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(&token),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let accounts = lenses
    .iter()
    .find(|l| l.range == span_of(TOKEN, "accounts", 0))
    .unwrap();
  let resolved = c.request::<CodeLensResolve>(accounts.clone());
  assert_eq!(resolved.command.unwrap().title, "2 references");

  let uri = c.open("t.repl", script);
  let lenses = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(&uri),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let runs: Vec<&lsp_types::Command> = lenses.iter().filter_map(|l| l.command.as_ref()).collect();
  assert_eq!(
    runs.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
    ["Run file", "Run transaction", "Run test", "Run test"]
  );
  let result = c
    .request::<ExecuteCommand>(ExecuteCommandParams {
      command: runs[0].command.clone(),
      arguments: runs[0].arguments.clone().unwrap(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(
    (result["passed"].as_u64(), result["failed"].as_u64()),
    (Some(1), Some(1)),
    "{result}"
  );
  let message = c.notification(ShowMessage::METHOD);
  assert!(
    message.params["message"]
      .as_str()
      .unwrap()
      .contains("1 passed, 1 failed")
  );
  let ds = loop {
    let ds = c.diagnostics(&uri);
    if ds.iter().any(|d| code_of(d) == "test-failed") {
      break ds;
    }
  };
  let failed = ds.iter().find(|d| code_of(d) == "test-failed").unwrap();
  assert_eq!(failed.range.start.line, 5);

  // One test alone, with the transaction before it as setup.
  let one = c
    .request::<ExecuteCommand>(ExecuteCommandParams {
      command: runs[2].command.clone(),
      arguments: runs[2].arguments.clone().unwrap(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(one, json!({"unit": "one", "status": "passed"}));
  let message = c.notification(ShowMessage::METHOD);
  assert_eq!(message.params["message"], "one: passed");
  c.shutdown();
}

#[test]
fn progress_configuration_folders_and_watched_files() {
  let caps = ClientCapabilities {
    window: Some(WindowClientCapabilities {
      work_done_progress: Some(true),
      ..WindowClientCapabilities::default()
    }),
    workspace: Some(WorkspaceClientCapabilities {
      configuration: Some(true),
      ..WorkspaceClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let root = workspace("lifecycle", &[("a/fungible.pact", FUNGIBLE)]);
  let other = workspace("lifecycle-other", &[("token.pact", TOKEN)]);
  let settings = json!({"lints": {"missingDocs": true}});
  let mut c = Client::start_with(root.join("a"), caps, settings);
  let uri = c.open("../a/x.pact", "(module x g (defcap g () true))");
  // The settings the server asked for switch the missing-docs lint on.
  while !c.diagnostics(&uri).iter().any(|d| code_of(d) == "missing-docs") {}

  // A folder added later is indexed.
  c.notify::<DidChangeWorkspaceFolders>(DidChangeWorkspaceFoldersParams {
    event: WorkspaceFoldersChangeEvent {
      added: vec![WorkspaceFolder {
        uri: crate::support::uri(&other),
        name: "other".to_owned(),
      }],
      removed: Vec::new(),
    },
  });
  let user = c.open("../a/user.repl", "(token.greet \"a\")\n");
  let def = c.definition(&user, Position::new(0, 8)).unwrap();
  assert_eq!(def.uri, crate::support::uri(&other.join("token.pact")));

  // A file created on disk is picked up when the client reports it.
  let created = root.join("a/created.pact");
  std::fs::write(&created, "(module created g (defcap g () true) (defun hello () 1))").unwrap();
  c.notify::<DidChangeWatchedFiles>(DidChangeWatchedFilesParams {
    changes: vec![FileEvent {
      uri: crate::support::uri(&created),
      typ: FileChangeType::CREATED,
    }],
  });
  c.replace(&user, 2, "(created.hello)\n");
  let def = c.definition(&user, Position::new(0, 10)).unwrap();
  assert_eq!(def.uri, crate::support::uri(&created));

  // Each index run asked for a progress token. Indexing never waits for
  // the answer, so a run that ends first shows nothing; any that showed
  // progress also ended it.
  let tokens = c
    .server_requests
    .iter()
    .filter(|m| *m == WorkDoneProgressCreate::METHOD)
    .count();
  assert_eq!(tokens, 2);
  assert!(c.server_requests.iter().any(|m| m == WorkspaceConfiguration::METHOD));
  let kinds = |kind: &str| {
    c.notifications
      .iter()
      .filter(|n| n.method == Progress::METHOD && n.params["value"]["kind"] == kind)
      .count()
  };
  assert_eq!(kinds("begin"), kinds("end"));
  c.shutdown();
}

#[test]
fn bad_requests_fail_alone_and_cancelled_ones_are_answered_once() {
  let root = workspace("robust", &[]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", "(module m g (defcap g () true))");

  let bad = c.send_raw(HoverRequest::METHOD, json!({"textDocument": 3}));
  let error = c.wait(&bad).response_result.unwrap_err();
  assert_eq!(error.code, lsp_server::ErrorCode::InvalidParams as i32);

  let unknown = c.send_raw("pact/noSuchRequest", json!({}));
  let error = c.wait(&unknown).response_result.unwrap_err();
  assert_eq!(error.code, lsp_server::ErrorCode::MethodNotFound as i32);

  // Cancelled at once, a request is answered exactly once: with its
  // result if it finished first, or as cancelled.
  let params = serde_json::to_value(HoverParams {
    text_document_position_params: position(&uri, Position::new(0, 9)),
    work_done_progress_params: WorkDoneProgressParams::default(),
  })
  .unwrap();
  let id = c.send_raw(HoverRequest::METHOD, params);
  let NumberOrString::Number(n) = (match serde_json::to_value(&id).unwrap() {
    serde_json::Value::Number(n) => NumberOrString::Number(i32::try_from(n.as_i64().unwrap()).unwrap()),
    other => panic!("{other}"),
  }) else {
    panic!()
  };
  c.notify::<Cancel>(lsp_types::CancelParams {
    id: NumberOrString::Number(n),
  });
  match c.wait(&id).response_result {
    Ok(_) => {},
    Err(e) => assert_eq!(e.code, lsp_server::ErrorCode::RequestCanceled as i32),
  }
  let after = c.send_raw("pact/noSuchRequest", json!({}));
  let next = c.wait(&after);
  assert_eq!(next.id, after, "no second answer to the cancelled request came first");

  assert!(c.hover(&uri, Position::new(0, 9)).is_some());
  c.shutdown();
}

#[test]
fn verify_lens_is_left_out_where_no_solver_runs() {
  let module = "(module m g\n  (defcap g () true)\n  (defun pos:integer (x:integer)\n    @model [(property (> result 0))]\n    x))\n";
  let titles = |c: &mut Client, uri: &Uri| -> Vec<String> {
    c.request::<CodeLensRequest>(CodeLensParams {
      text_document: document(uri),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap()
    .iter()
    .filter_map(|l| l.command.as_ref().map(|c| c.title.clone()))
    .collect()
  };
  let mut c = Client::start(workspace("verify-on", &[("m.pact", module)]));
  let uri = c.open("m.pact", module);
  assert_eq!(titles(&mut c, &uri), ["Verify"]);
  c.shutdown();

  let caps = ClientCapabilities {
    workspace: Some(WorkspaceClientCapabilities {
      configuration: Some(true),
      ..WorkspaceClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let settings = json!({"codeLens": {"verify": false}, "lints": {"missingDocs": true}});
  let mut c = Client::start_with(workspace("verify-off", &[("m.pact", module)]), caps, settings);
  let uri = c.open("m.pact", module);
  // The lint shows once the server has the settings it asked for.
  while !c.diagnostics(&uri).iter().any(|d| code_of(d) == "missing-docs") {}
  assert_eq!(titles(&mut c, &uri), Vec::<String>::new());
  c.shutdown();
}

#[test]
fn verify_lens_reports_counterexamples_as_diagnostics() {
  let module = "(module m g\n  (defcap g () true)\n  (defun pos:integer (x:integer)\n    @model [(property (> result 0))]\n    (enforce (> x 0) \"positive\")\n    x)\n  (defun bad:integer (x:integer)\n    @model [(property (> result 0))]\n    x))\n";
  let root = workspace("verify", &[("m.pact", module)]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", module);
  let lenses = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(&uri),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap();
  let verify = lenses
    .iter()
    .filter_map(|l| l.command.as_ref())
    .find(|c| c.title == "Verify")
    .unwrap()
    .clone();
  let result = c
    .request::<ExecuteCommand>(ExecuteCommandParams {
      command: verify.command,
      arguments: verify.arguments.unwrap(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(result["failed"], true, "{result}");
  let checks: Vec<(&str, &str, &str)> = result["checks"]
    .as_array()
    .unwrap()
    .iter()
    .map(|c| {
      (
        c["function"].as_str().unwrap(),
        c["kind"].as_str().unwrap(),
        c["verdict"].as_str().unwrap(),
      )
    })
    .collect();
  assert_eq!(
    checks,
    [("pos", "property", "verified"), ("bad", "property", "falsified")],
    "{result}"
  );
  let bad = &result["checks"][1];
  assert_eq!(bad["range"]["start"]["line"], 7);
  assert!(bad["message"].as_str().unwrap().contains("x = 0"), "{bad}");
  let message = c.notification(ShowMessage::METHOD);
  assert_eq!(message.params["message"], "Verification of m failed");
  let ds = loop {
    let ds = c.diagnostics(&uri);
    if ds.iter().any(|d| code_of(d) == "verification") {
      break ds;
    }
  };
  let failure = ds.iter().find(|d| code_of(d) == "verification").unwrap();
  assert_eq!(failure.message, "Invalidating model found in m.bad");
  assert_eq!(failure.range.start.line, 7);
  let related = failure.related_information.as_ref().unwrap();
  assert!(related[0].message.contains("x = 0"), "{}", related[0].message);
  c.shutdown();
}

#[test]
fn a_load_goes_to_an_open_document_with_nothing_on_disk() {
  let root = crate::support::workspace("load-open", &[]);
  let mut c = Client::start(root.clone());
  c.open("token.pact", "(module token g (defcap g () true))\n");
  let script = c.open("token.repl", "(load \"token.pact\")\n");
  let def = c.definition(&script, Position::new(0, 8)).unwrap();
  assert_eq!(def.uri, c.uri("token.pact"));
  c.shutdown();
}

#[test]
fn a_document_without_a_path_is_named_by_its_uri() {
  let root = workspace("hover-chain", &[]);
  let mut c = Client::start(root);
  let text = "(module chained GOV\n  (defcap GOV () true)\n  (defun greet:string () \"hi\")\n)\n";
  let uri: Uri = "pact-chain:///0/chained.pact".parse().unwrap();
  c.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
    text_document: TextDocumentItem {
      uri: uri.clone(),
      language_id: "pact".to_owned(),
      version: 1,
      text: text.to_owned(),
    },
  });
  let greet = c.hover(&uri, find(text, "greet", 0, 1)).unwrap();
  assert!(
    greet.contains("[chained.pact:3](pact-chain:///0/chained.pact#L3)"),
    "{greet}"
  );
  c.shutdown();
}

#[test]
fn a_deployed_module_is_read_in_its_namespace_and_never_edited() {
  let root = workspace("open-module", &[]);
  let mut c = Client::start(root);
  let guards = "(module guards GOV\n  (defcap GOV () true)\n  (defun always:bool () true)\n)\n";
  let module: Uri = "pact-chain:///0/util.guards.pact".parse().unwrap();
  c.notify_raw(
    kda_pact_lsp::OPEN_MODULE,
    json!({
      "textDocument": { "uri": module.as_str(), "languageId": "pact", "version": 1, "text": guards },
      "namespace": "util",
    }),
  );
  let user = "(module app GOV\n  (defcap GOV () true)\n  (defun check:bool () (util.guards.always))\n)\n";
  let uri = c.open("app.pact", user);
  let ds = c.diagnostics(&uri);
  assert!(!ds.iter().any(|d| code_of(d) == "not-checked"), "{ds:#?}");
  let at = find(user, "always", 0, 1);
  assert_eq!(c.definition(&uri, at).map(|l| l.uri), Some(module.clone()));
  let hover = c.hover(&uri, at).unwrap();
  assert!(hover.contains("in `util.guards`"), "{hover}");

  // An editor opening it keeps it the module it was registered as, and an
  // edit to it is not taken: the chain's code stands.
  c.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
    text_document: TextDocumentItem {
      uri: module.clone(),
      language_id: "pact".to_owned(),
      version: 2,
      text: guards.to_owned(),
    },
  });
  c.replace(&module, 3, "(module guards GOV)");
  assert_eq!(c.definition(&uri, at).map(|l| l.uri), Some(module));
  c.shutdown();
}
