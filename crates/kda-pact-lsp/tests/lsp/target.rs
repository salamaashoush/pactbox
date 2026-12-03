//! Multi-target & ZK LSP integration tests: virtual `zk` module injection,
//! target compatibility diagnostics, taint analysis & `(zk.disclose ...)`
//! quick-fix, target config invalidation, and target-only `@model` `CodeLens`
//! filtering.

use kda_pact_target::ZK_VIRTUAL_URI;
use lsp_types::notification::DidChangeConfiguration;
use lsp_types::request::{CodeActionRequest, CodeLensRequest, WorkspaceDiagnosticRequest};
use lsp_types::{
  CodeAction, CodeActionContext, CodeActionOrCommand, CodeActionParams, CodeLensParams, Diagnostic, DiagnosticSeverity,
  DidChangeConfigurationParams, NumberOrString, PartialResultParams, Uri, WorkDoneProgressParams,
  WorkspaceDiagnosticParams, WorkspaceDiagnosticReportResult, WorkspaceDocumentDiagnosticReport,
};
use serde_json::json;

use crate::support::{Client, apply, document, find, workspace};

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
fn virtual_zk_module_resolves_cleanly_for_midnight_and_zk_usage() {
  let src = "\
(module vault g
  @model [(target 'midnight)]
  (defcap g () true)
  (defun reveal:integer ()
    (let ((s:integer (zk.witness \"secret\")))
      (zk.disclose s))))
";
  let root = workspace("zk-virtual-module", &[]);
  let mut c = Client::start(root);
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": "midnight"}}),
  });
  let uri = c.open("vault.pact", src);
  let ds = c.diagnostics(&uri);
  assert!(
    ds.is_empty(),
    "expected zero diagnostics when zk.* resolves cleanly, got: {ds:#?}"
  );

  // Hover on `zk.disclose` shows virtual zk stdlib docs.
  let pos = find(src, "disclose", 0, 2);
  let hover = c.hover(&uri, pos).expect("hover on zk.disclose");
  assert!(hover.contains("declassify"), "unexpected hover: {hover}");

  // Go-to-definition on `zk.disclose` jumps to pact-std:///zk.pact.
  let def = c.definition(&uri, pos).expect("definition of zk.disclose");
  assert_eq!(def.uri.as_str(), ZK_VIRTUAL_URI);

  // Completion after `zk.` offers zk stdlib members.
  let comp_src = "(module m g (defcap g () true) (defun f () (zk.)))";
  let comp_uri = c.open("comp.pact", comp_src);
  let items = c.completion(&comp_uri, find(comp_src, "zk.", 0, 3));
  let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
  assert!(labels.contains(&"disclose"), "missing disclose in {labels:?}");
  assert!(labels.contains(&"witness"), "missing witness in {labels:?}");
  assert!(
    labels.contains(&"persistent-hash"),
    "missing persistent-hash in {labels:?}"
  );

  // Workspace pull diagnostics must NOT emit spurious diagnostics for the virtual zk file.
  let ws_report = c.request::<WorkspaceDiagnosticRequest>(WorkspaceDiagnosticParams {
    identifier: None,
    previous_result_ids: Vec::new(),
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  });
  let WorkspaceDiagnosticReportResult::Report(report) = ws_report else {
    panic!("expected full workspace diagnostic report");
  };
  assert!(
    !report.items.iter().any(|item| match item {
      WorkspaceDocumentDiagnosticReport::Full(f) => f.uri.as_str() == ZK_VIRTUAL_URI,
      WorkspaceDocumentDiagnosticReport::Unchanged(u) => u.uri.as_str() == ZK_VIRTUAL_URI,
    }),
    "virtual zk file must not emit workspace diagnostics"
  );

  // Opening a file that uses `zk.*` under default kadena mode also resolves zk.* without UnboundName.
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": null}}),
  });
  let kadena_zk_src = "\
(module shim g
  (defcap g () true)
  (defun reveal:integer ()
    (zk.disclose (zk.commit 1 2))))
";
  let shim_uri = c.open("shim.pact", kadena_zk_src);
  let shim_ds = c.diagnostics(&shim_uri);
  assert!(
    shim_ds.is_empty(),
    "expected zero diagnostics for zk.* under kadena mode, got: {shim_ds:#?}"
  );

  c.shutdown();
}

#[test]
fn taint_leak_emits_diagnostic_and_produces_zk_disclose_quick_fix() {
  let src = "\
(module secret_leak g
  (defcap g () true)
  (defun leak:integer (secret:integer)
    @model [(witness secret)]
    secret))
";
  let root = workspace("zk-taint-quickfix", &[]);
  let mut c = Client::start(root);
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": "midnight"}}),
  });
  let uri = c.open("leak.pact", src);
  let ds = c.diagnostics(&uri);

  let leak = ds
    .iter()
    .find(|d| code_of(d) == "zk-taint-leak")
    .unwrap_or_else(|| panic!("expected zk-taint-leak diagnostic, got: {ds:#?}"));
  assert_eq!(leak.severity, Some(DiagnosticSeverity::ERROR));
  assert!(
    leak.message.contains("zk.disclose"),
    "expected hint mentioning zk.disclose in message: {}",
    leak.message
  );

  let fixes = quick_fixes(&mut c, &uri, leak);
  let wrap = fixes
    .iter()
    .find(|a| a.title == "Wrap in (zk.disclose ...)")
    .unwrap_or_else(|| panic!("expected Wrap in (zk.disclose ...) quick fix, got: {fixes:#?}"));
  let updated = applied(src, &uri, wrap);
  assert!(
    updated.contains("(zk.disclose secret)"),
    "expected quick fix to wrap expression, got:\n{updated}"
  );

  // Applying the fix eliminates the taint leak diagnostic.
  c.replace(&uri, 2, &updated);
  let after = c.diagnostics(&uri);
  assert!(
    !after.iter().any(|d| code_of(d) == "zk-taint-leak"),
    "expected zk-taint-leak to be resolved after quick fix, got: {after:#?}"
  );

  c.shutdown();
}

#[test]
fn hash_poseidon_under_midnight_emits_target_incompatible_and_target_switch_updates_cache() {
  let src = "\
(module hasher g
  (defcap g () true)
  (defun h:integer (a:integer b:integer)
    (hash-poseidon a b)))
";
  let root = workspace("target-switch", &[]);
  let mut c = Client::start(root);

  // Default "kadena" target: zero diagnostics.
  let uri = c.open("hasher.pact", src);
  let ds_kadena = c.diagnostics(&uri);
  assert!(
    ds_kadena.is_empty(),
    "expected zero diagnostics in default kadena mode, got: {ds_kadena:#?}"
  );

  // Switching to "midnight" via workspace/didChangeConfiguration invalidates cache and emits target-incompatible.
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": "midnight"}}),
  });
  let ds_midnight = c.diagnostics(&uri);
  let incompat = ds_midnight
    .iter()
    .find(|d| code_of(d) == "target-incompatible")
    .unwrap_or_else(|| panic!("expected target-incompatible under midnight, got: {ds_midnight:#?}"));
  assert_eq!(incompat.severity, Some(DiagnosticSeverity::ERROR));
  assert!(
    incompat.message.contains("zk.persistent-hash"),
    "expected portable hash hint in diagnostic message: {}",
    incompat.message
  );

  // Switching back to "kadena" immediately clears target-incompatible.
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": "kadena"}}),
  });
  let ds_back = c.diagnostics(&uri);
  assert!(
    ds_back.is_empty(),
    "expected target-incompatible to clear on switch back to kadena, got: {ds_back:#?}"
  );

  c.shutdown();
}

#[test]
fn target_only_model_blocks_omit_verify_codelens_while_smt_models_keep_it() {
  let target_only = "\
(module target_only g
  @model [(target 'midnight), (private-table notes)]
  (defcap g () true)
  (defschema note val:integer)
  (deftable notes:{note})
  (defun read-note:integer (k:string secret:integer)
    @model [(witness secret)]
    (+ secret (at 'val (read notes k)))))
";
  let mixed = "\
(module mixed g
  @model [(target 'midnight) (property (>= result 0))]
  (defcap g () true)
  (defun id:integer (x:integer) x))
";
  let root = workspace(
    "target-codelens",
    &[("target_only.pact", target_only), ("mixed.pact", mixed)],
  );
  let mut c = Client::start(root);
  let u_target = c.open("target_only.pact", target_only);
  let u_mixed = c.open("mixed.pact", mixed);

  let lenses_target = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(&u_target),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap_or_default();
  assert!(
    !lenses_target
      .iter()
      .any(|l| l.command.as_ref().is_some_and(|cmd| cmd.title == "Verify")),
    "target-only @model block must not emit Verify CodeLens: {lenses_target:#?}"
  );

  let lenses_mixed = c
    .request::<CodeLensRequest>(CodeLensParams {
      text_document: document(&u_mixed),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
    .unwrap_or_default();
  assert!(
    lenses_mixed
      .iter()
      .any(|l| l.command.as_ref().is_some_and(|cmd| cmd.title == "Verify")),
    "mixed @model block with SMT property must emit Verify CodeLens: {lenses_mixed:#?}"
  );

  c.shutdown();
}

#[test]
fn multiline_defun_and_field_write_quick_fix_produce_valid_pact_and_skip_implicit_sinks() {
  let src = "\
(module multi_fix g
  (defcap g () true)
  (defschema row v:integer)
  (deftable pub:{row})

  (defun multi-return:integer (secret:integer)
    @model [(witness secret)]
    (let ((x:integer (+ secret 1)))
      x))

  (defun field-write:bool (secret:integer)
    @model [(witness secret)]
    (insert pub \"k\" {\"v\": secret})
    true)

  (defun implicit-sink:bool (secret:integer)
    @model [(witness secret)]
    (if (> secret 0)
      (insert pub \"k\" {\"v\": 1})
      \"ok\")
    true))
";
  let root = workspace("zk-multiline-quickfix", &[]);
  let mut c = Client::start(root);
  c.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
    settings: json!({"pact": {"target": "kadena-zk"}}),
  });
  let uri = c.open("multi_fix.pact", src);
  let ds = c.diagnostics(&uri);

  let ret_diag = ds
    .iter()
    .find(|d| code_of(d) == "zk-taint-leak" && d.message.contains("multi-return"))
    .unwrap_or_else(|| panic!("expected multi-return taint leak: {ds:#?}"));
  let ret_fixes = quick_fixes(&mut c, &uri, ret_diag);
  let ret_wrap = ret_fixes
    .iter()
    .find(|a| a.title == "Wrap in (zk.disclose ...)")
    .unwrap_or_else(|| panic!("expected quick-fix for tail return expr: {ret_fixes:#?}"));
  let after_ret = applied(src, &uri, ret_wrap);
  assert!(
    after_ret.contains("(zk.disclose x)"),
    "expected tail expr `x` wrapped, never `(defun ...)`: \n{after_ret}"
  );
  assert!(
    !after_ret.contains("(zk.disclose (defun"),
    "must NEVER wrap defun in zk.disclose: \n{after_ret}"
  );
  let parsed_ret = kda_pact_syntax::parse(&after_ret, kda_pact_syntax::Entry::Program);
  assert!(
    parsed_ret.errors.is_empty(),
    "quick-fix output must parse with zero syntax errors: {:?}",
    parsed_ret.errors
  );

  let field_diag = ds
    .iter()
    .find(|d| code_of(d) == "zk-taint-leak" && d.message.contains("public field `v`"))
    .unwrap_or_else(|| panic!("expected object field write taint leak: {ds:#?}"));
  let field_fixes = quick_fixes(&mut c, &uri, field_diag);
  let field_wrap = field_fixes
    .iter()
    .find(|a| a.title == "Wrap in (zk.disclose ...)")
    .unwrap_or_else(|| panic!("expected quick-fix for object field value: {field_fixes:#?}"));
  let after_field = applied(src, &uri, field_wrap);
  assert!(
    after_field.contains("{\"v\": (zk.disclose secret)}"),
    "expected only field value wrapped, never `(insert ...)`: \n{after_field}"
  );
  assert!(
    !after_field.contains("(zk.disclose (insert"),
    "must NEVER wrap insert statement in zk.disclose: \n{after_field}"
  );

  let implicit_diag = ds
    .iter()
    .find(|d| code_of(d) == "zk-taint-leak" && d.message.contains("implicit control-flow"))
    .unwrap_or_else(|| panic!("expected implicit-flow taint leak: {ds:#?}"));
  let implicit_fixes = quick_fixes(&mut c, &uri, implicit_diag);
  assert!(
    !implicit_fixes.iter().any(|a| a.title == "Wrap in (zk.disclose ...)"),
    "implicit control-flow leak must NOT offer Wrap in (zk.disclose ...): {implicit_fixes:#?}"
  );

  c.shutdown();
}
