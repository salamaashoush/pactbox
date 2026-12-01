//! Integration tests for Track 1B Pact 5 semantics, refactoring, pull
//! workspace diagnostics, and custom LSP protocol extensions.

use kda_pact_lsp::{GAS_REPORT, RELOAD_WORKSPACE, RUNNABLES, SERVER_STATUS, SYNTAX_TREE};
use lsp_types::request::{
  CodeActionRequest, CodeLensRequest, CodeLensResolve, DocumentSymbolRequest, ExecuteCommand, GotoImplementation,
  InlayHintRequest, LinkedEditingRange, Rename, WillRenameFiles, WorkspaceDiagnosticRequest,
};
use lsp_types::{
  ClientCapabilities, CodeActionContext, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeLensParams,
  DiagnosticClientCapabilities, DocumentChanges, DocumentSymbolParams, DocumentSymbolResponse, ExecuteCommandParams,
  FileRename, GotoDefinitionParams, GotoDefinitionResponse, InlayHintLabel, InlayHintParams, LinkedEditingRangeParams,
  OneOf, PartialResultParams, Position, PreviousResultId, Range, RenameFilesParams, RenameParams,
  TextDocumentClientCapabilities, TextDocumentIdentifier, TextDocumentPositionParams, WorkDoneProgressParams,
  WorkspaceDiagnosticParams, WorkspaceDiagnosticReportResult, WorkspaceDocumentDiagnosticReport,
};
use serde_json::json;

use crate::support::{Client, workspace};

#[test]
fn inferred_let_local_types_in_hover_and_inlay_hints() {
  let src = "\
(module m G
  (defcap G () true)
  (defun calc:integer (a:integer)
    (let ((doubled (+ a a))
          (msg (format \"{}\" [doubled])))
      doubled)))
";
  let mut c = Client::start(workspace("let_inferred", &[("m.pact", src)]));
  let uri = c.open("m.pact", src);

  // Hover on `doubled` binding (line 3, col 11) and `msg` (line 4, col 11).
  let h_doubled = c.hover(&uri, Position::new(3, 11)).expect("hover on doubled");
  assert!(
    h_doubled.contains("integer"),
    "expected inferred integer type on `doubled`, got:\n{h_doubled}"
  );
  let h_msg = c.hover(&uri, Position::new(4, 11)).expect("hover on msg");
  assert!(
    h_msg.contains("string"),
    "expected inferred string type on `msg`, got:\n{h_msg}"
  );

  // Inlay hints should include `:integer` for `doubled` and `:string` for `msg` with insert TextEdits.
  let hints = c
    .request::<InlayHintRequest>(InlayHintParams {
      text_document: TextDocumentIdentifier { uri },
      range: Range::new(Position::new(0, 0), Position::new(6, 0)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .expect("inlay hints");
  let labels: Vec<(u32, String, bool)> = hints
    .into_iter()
    .map(|h| {
      let label = match h.label {
        InlayHintLabel::String(s) => s,
        InlayHintLabel::LabelParts(parts) => parts.into_iter().map(|p| p.value).collect(),
      };
      (h.position.line, label, h.text_edits.is_some())
    })
    .collect();
  assert!(
    labels
      .iter()
      .any(|(l, s, has_edit)| *l == 3 && s == ":integer" && *has_edit),
    "missing :integer inlay hint on line 3: {labels:?}"
  );
  assert!(
    labels
      .iter()
      .any(|(l, s, has_edit)| *l == 4 && s == ":string" && *has_edit),
    "missing :string inlay hint on line 4: {labels:?}"
  );
}

#[test]
fn model_annotations_participate_in_definition_and_rename() {
  let src = "\
(module m G
  (defcap G () true)
  (defun inc:integer (x:integer)
    @model [(property (= result (+ x 1)))]
    (+ x 1)))
";
  let mut c = Client::start(workspace("model_nav", &[("m.pact", src)]));
  let uri = c.open("m.pact", src);

  // Goto definition from `x` inside `@model` (line 3, col 35) jumps to param `x` (line 2, col 22).
  let def = c
    .definition(&uri, Position::new(3, 35))
    .expect("definition for x in @model");
  assert_eq!(def.range.start, Position::new(2, 22));

  // Rename parameter `x` -> `amount` should update declaration, `@model`, and body (3 edits).
  let edit = c
    .request::<Rename>(RenameParams {
      text_document_position: TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri },
        position: Position::new(2, 22),
      },
      new_name: "amount".to_owned(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .expect("rename edit");
  let Some(DocumentChanges::Edits(docs)) = edit.document_changes else {
    panic!("expected document_changes edits");
  };
  assert_eq!(docs.len(), 1);
  assert_eq!(
    docs[0].edits.len(),
    3,
    "expected param, @model, and body edits: {:?}",
    docs[0].edits
  );
}

#[test]
fn transitive_capability_hover_lists_composed_and_acquired() {
  let src = "\
(module caps G
  (defcap G () true)
  (defcap INNER () true)
  (defcap OUTER ()
    (compose-capability (INNER))
    true)
  (defun do-work:bool ()
    (with-capability (OUTER)
      true)))
";
  let mut c = Client::start(workspace("caps_hover", &[("caps.pact", src)]));
  let uri = c.open("caps.pact", src);

  let h_outer = c.hover(&uri, Position::new(3, 10)).expect("hover on OUTER");
  assert!(
    h_outer.contains("composes") && h_outer.contains("INNER"),
    "expected OUTER hover to list composed INNER, got:\n{h_outer}"
  );

  let h_fn = c.hover(&uri, Position::new(6, 10)).expect("hover on do-work");
  assert!(
    h_fn.contains("OUTER") && h_fn.contains("INNER"),
    "expected do-work hover to list direct OUTER and transitive INNER, got:\n{h_fn}"
  );
}

#[test]
fn document_symbols_include_defpact_steps_and_repl_units() {
  let pact_src = "\
(module p G
  (defcap G () true)
  (defpact escrow:string (buyer:string)
    (step-with-rollback
      buyer
      \"refund\")
    (step
      \"done\")))
";
  let repl_src = "\
(begin-tx \"setup\")
(expect \"math works\" 3 (+ 1 2))
(commit-tx)
";
  let mut c = Client::start(workspace(
    "symbols_steps_repl",
    &[("p.pact", pact_src), ("t.repl", repl_src)],
  ));
  let pact_uri = c.open("p.pact", pact_src);
  let repl_uri = c.open("t.repl", repl_src);

  let Some(DocumentSymbolResponse::Nested(pact_syms)) = c.request::<DocumentSymbolRequest>(DocumentSymbolParams {
    text_document: TextDocumentIdentifier { uri: pact_uri },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected nested document symbols");
  };
  let escrow = pact_syms[0]
    .children
    .as_ref()
    .expect("module children")
    .iter()
    .find(|s| s.name == "escrow")
    .expect("escrow symbol");
  let steps = escrow.children.as_ref().expect("escrow steps");
  assert_eq!(steps.len(), 2, "expected 2 steps under escrow: {steps:?}");
  assert!(steps[0].name.contains("step 0"));
  assert!(steps[0].detail.as_deref().unwrap_or_default().contains("rollback"));
  assert!(steps[1].name.contains("step 1"));

  let Some(DocumentSymbolResponse::Nested(repl_syms)) = c.request::<DocumentSymbolRequest>(DocumentSymbolParams {
    text_document: TextDocumentIdentifier { uri: repl_uri },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected nested repl symbols");
  };
  let names: Vec<&str> = repl_syms.iter().map(|s| s.name.as_str()).collect();
  assert!(
    names.iter().any(|n| n.contains("setup")) && names.iter().any(|n| n.contains("math works")),
    "expected begin-tx and expect in repl symbols, got: {names:?}"
  );
}

#[test]
fn linked_editing_ranges_for_locals() {
  let src = "\
(module m G
  (defcap G () true)
  (defun f:integer (val:integer)
    (+ val val)))
";
  let mut c = Client::start(workspace("linked_edit", &[("m.pact", src)]));
  let uri = c.open("m.pact", src);

  let ranges = c
    .request::<LinkedEditingRange>(LinkedEditingRangeParams {
      text_document_position_params: TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: uri.clone() },
        position: Position::new(2, 20),
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .expect("linked editing ranges for local val");
  assert_eq!(ranges.ranges.len(), 3);

  // Module-level function `f` is NOT a local -> None.
  let none = c.request::<LinkedEditingRange>(LinkedEditingRangeParams {
    text_document_position_params: TextDocumentPositionParams {
      text_document: TextDocumentIdentifier { uri },
      position: Position::new(2, 9),
    },
    work_done_progress_params: WorkDoneProgressParams::default(),
  });
  assert!(none.is_none());
}

#[test]
fn will_rename_files_updates_relative_loads() {
  let token = "(module token G (defcap G () true))\n";
  let test = "(load \"../src/token.pact\")\n";
  let mut c = Client::start(workspace(
    "will_rename",
    &[("src/token.pact", token), ("tests/token.repl", test)],
  ));
  let old_uri = c.uri("src/token.pact");
  let new_uri = c.uri("src/v2/token.pact");
  let test_uri = c.open("tests/token.repl", test);

  let edit = c
    .request::<WillRenameFiles>(RenameFilesParams {
      files: vec![FileRename {
        old_uri: old_uri.to_string(),
        new_uri: new_uri.to_string(),
      }],
    })
    .expect("workspace edit for renamed file");
  let Some(DocumentChanges::Edits(docs)) = edit.document_changes else {
    panic!("expected document_changes edits");
  };
  assert_eq!(docs.len(), 1);
  assert_eq!(docs[0].text_document.uri, test_uri);
  let OneOf::Left(te) = &docs[0].edits[0] else {
    panic!("expected TextEdit");
  };
  assert_eq!(te.new_text, "../src/v2/token.pact");
}

#[test]
fn workspace_pull_diagnostics_supports_unchanged_reports() {
  let src = "(module ok G (defcap G () true) (defun f:integer () 1))\n";
  let caps = ClientCapabilities {
    text_document: Some(TextDocumentClientCapabilities {
      diagnostic: Some(DiagnosticClientCapabilities::default()),
      ..TextDocumentClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let mut c = Client::start_with(workspace("ws_pull", &[("ok.pact", src)]), caps, serde_json::Value::Null);
  let uri = c.open("ok.pact", src);

  let WorkspaceDiagnosticReportResult::Report(first) =
    c.request::<WorkspaceDiagnosticRequest>(WorkspaceDiagnosticParams {
      identifier: None,
      previous_result_ids: Vec::new(),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
  else {
    panic!("expected report");
  };
  let full = first
    .items
    .iter()
    .find_map(|item| match item {
      WorkspaceDocumentDiagnosticReport::Full(f) if f.uri == uri => Some(f),
      _ => None,
    })
    .expect("full report for ok.pact");
  let rid = full
    .full_document_diagnostic_report
    .result_id
    .clone()
    .expect("result_id");

  let WorkspaceDiagnosticReportResult::Report(second) =
    c.request::<WorkspaceDiagnosticRequest>(WorkspaceDiagnosticParams {
      identifier: None,
      previous_result_ids: vec![PreviousResultId {
        uri: uri.clone(),
        value: rid,
      }],
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
  else {
    panic!("expected second report");
  };
  assert!(
    second
      .items
      .iter()
      .any(|item| matches!(item, WorkspaceDocumentDiagnosticReport::Unchanged(u) if u.uri == uri)),
    "expected Unchanged report for ok.pact: {:?}",
    second.items
  );
}

#[test]
fn organize_imports_and_fix_all_code_actions() {
  let a = "(module alpha G (defcap G () true) (defun fa:integer () 1))\n";
  let b = "(module beta G (defcap G () true) (defun fb:integer () 2))\n";
  let z = "(module zeta G (defcap G () true) (defun fz:integer () 3))\n";
  let main = "\
(module main G
  (defcap G () true)
  (use zeta)
  (use beta)
  (use alpha)
  (defun go:integer () (+ (fz) (fa))))
";
  let mut c = Client::start(workspace(
    "org_imports",
    &[("a.pact", a), ("b.pact", b), ("z.pact", z), ("main.pact", main)],
  ));
  let uri = c.open("main.pact", main);

  let org = c
    .request::<CodeActionRequest>(CodeActionParams {
      text_document: TextDocumentIdentifier { uri: uri.clone() },
      range: Range::new(Position::new(0, 0), Position::new(5, 0)),
      context: CodeActionContext {
        diagnostics: Vec::new(),
        only: Some(vec![CodeActionKind::SOURCE_ORGANIZE_IMPORTS]),
        trigger_kind: None,
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .expect("code actions");
  let org_action = org
    .iter()
    .find_map(|item| match item {
      CodeActionOrCommand::CodeAction(a) if a.kind == Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS) => Some(a),
      _ => None,
    })
    .expect("organize imports action");
  let edits = org_action
    .edit
    .as_ref()
    .and_then(|e| e.changes.as_ref())
    .and_then(|m| m.get(&uri))
    .expect("organize imports edits");
  assert_eq!(edits.len(), 1);
  assert_eq!(edits[0].new_text, "(use alpha)\n  (use zeta)");

  let fix = c
    .request::<CodeActionRequest>(CodeActionParams {
      text_document: TextDocumentIdentifier { uri: uri.clone() },
      range: Range::new(Position::new(0, 0), Position::new(5, 0)),
      context: CodeActionContext {
        diagnostics: Vec::new(),
        only: Some(vec![CodeActionKind::SOURCE_FIX_ALL]),
        trigger_kind: None,
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .expect("fix all actions");
  assert!(
    fix
      .iter()
      .any(|item| matches!(item, CodeActionOrCommand::CodeAction(a) if a.kind == Some(CodeActionKind::SOURCE_FIX_ALL))),
    "expected source.fixAll action for unused beta import: {fix:?}"
  );
}

#[test]
fn interface_implementations_codelens_and_reverse_navigation() {
  let iface = "\
(interface tok
  (defun supply:integer ()))
";
  let impl1 = "\
(module m1 G
  (defcap G () true)
  (implements tok)
  (defun supply:integer () 100))
";
  let mut c = Client::start(workspace("iface_lens", &[("tok.pact", iface), ("m1.pact", impl1)]));
  let iface_uri = c.open("tok.pact", iface);
  let impl_uri = c.open("m1.pact", impl1);

  let lenses = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: TextDocumentIdentifier { uri: iface_uri.clone() },
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .expect("interface lenses");
  let resolved_titles: Vec<String> = lenses
    .into_iter()
    .map(|l| c.request::<CodeLensResolve>(l))
    .filter_map(|l| l.command.map(|cmd| cmd.title))
    .collect();
  assert!(
    resolved_titles.iter().any(|t| t == "1 implementation"),
    "expected '1 implementation' CodeLens on interface/member, got: {resolved_titles:?}"
  );

  // Reverse navigation: GotoImplementation on `m1.supply` -> `tok.supply`.
  let rev = c
    .request::<GotoImplementation>(GotoDefinitionParams {
      text_document_position_params: TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: impl_uri },
        position: Position::new(3, 10),
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .expect("reverse implementation");
  let GotoDefinitionResponse::Array(locs) = rev else {
    panic!("expected array of locations");
  };
  assert_eq!(locs.len(), 1);
  assert_eq!(locs[0].uri, iface_uri);
  assert_eq!(locs[0].range.start.line, 1);
}

#[test]
fn custom_requests_runnables_gas_report_status_syntax_tree_reload_and_unsaved_run() {
  let mod_src = "\
(module verified G
  (defcap G () true)
  (defun add1:integer (x:integer)
    @model [(property (= result (+ x 1)))]
    (+ x 1)))
";
  let repl_disk = "\
(begin-tx \"basic\")
(expect \"passes\" 3 (+ 1 2))
(commit-tx)
";
  let mut c = Client::start(workspace(
    "custom_requests",
    &[("verified.pact", mod_src), ("t.repl", repl_disk)],
  ));
  let mod_uri = c.open("verified.pact", mod_src);
  let repl_uri = c.open("t.repl", repl_disk);

  // 1. pact/runnables across workspace
  let id = c.send_raw(RUNNABLES, json!({}));
  let runnables = c.wait(&id).response_result.expect("runnables ok");
  let files = runnables["files"].as_array().expect("files array");
  assert!(
    files
      .iter()
      .any(|f| f["uri"] == repl_uri.as_str() && !f["tests"].as_array().expect("tests").is_empty()),
    "expected repl tests in runnables: {runnables}"
  );
  assert!(
    files
      .iter()
      .any(|f| f["uri"] == mod_uri.as_str() && !f["verifiable"].as_array().expect("verifiable").is_empty()),
    "expected verifiable module in runnables: {runnables}"
  );

  // 2. Edit t.repl IN MEMORY (unsaved!) so it expects 4 = (+ 2 2), then run both `pact.run` and `pact/gasReport`!
  let repl_unsaved = "\
(begin-tx \"unsaved\")
(expect \"unsaved math\" 4 (+ 2 2))
(commit-tx)
";
  c.replace(&repl_uri, 2, repl_unsaved);

  let run_res = c
    .request::<ExecuteCommand>(ExecuteCommandParams {
      command: "pact.run".to_owned(),
      arguments: vec![json!(repl_uri.as_str()), json!(1)],
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .expect("pact.run result");
  assert_eq!(run_res["status"], "passed");
  assert!(
    run_res["unit"].as_str().unwrap_or_default().contains("unsaved math"),
    "expected unsaved editor buffer to run, got: {run_res}"
  );

  let id = c.send_raw(GAS_REPORT, json!({ "textDocument": { "uri": repl_uri.as_str() } }));
  let gas = c.wait(&id).response_result.expect("gas report ok");
  assert_eq!(gas["ok"], true);
  assert_eq!(gas["passed"], 1);
  assert!(
    gas["totalMilligas"].as_u64().unwrap_or(0) > 0,
    "expected positive milligas in gas report: {gas}"
  );
  assert!(
    !gas["forms"].as_array().expect("forms").is_empty(),
    "expected per-form gas entries: {gas}"
  );

  // 3. pact/serverStatus, pact/syntaxTree, pact/reloadWorkspace
  let id = c.send_raw(SERVER_STATUS, json!({}));
  let status = c.wait(&id).response_result.expect("status ok");
  assert!(status["files"].as_u64().unwrap_or(0) >= 2);
  assert!(status["openFiles"].as_u64().unwrap_or(0) >= 2);

  let id = c.send_raw(SYNTAX_TREE, json!({ "textDocument": { "uri": mod_uri.as_str() } }));
  let tree = c.wait(&id).response_result.expect("syntax tree ok");
  assert!(
    tree.as_str().unwrap_or_default().contains("Module"),
    "expected syntax tree dump, got: {tree}"
  );

  let id = c.send_raw(RELOAD_WORKSPACE, json!({}));
  let reload = c.wait(&id).response_result.expect("reload ok");
  assert_eq!(reload["ok"], true);
}
