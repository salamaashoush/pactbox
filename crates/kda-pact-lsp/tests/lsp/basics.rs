//! The features the server had first: diagnostics, hover, navigation,
//! rename, completion, signature help, symbols, formatting and tokens.

use lsp_types::notification::DidChangeTextDocument;
use lsp_types::request::{
  DocumentSymbolRequest, Formatting, References, Rename, ResolveCompletionItem, SemanticTokensFullRequest,
  SignatureHelpRequest, WorkspaceSymbolRequest,
};
use lsp_types::{
  DidChangeTextDocumentParams, DocumentChanges, DocumentFormattingParams, DocumentSymbolParams, DocumentSymbolResponse,
  FormattingOptions, OneOf, PartialResultParams, Range, ReferenceContext, ReferenceParams, RenameParams,
  SemanticTokensParams, SemanticTokensResult, SignatureHelpParams, TextDocumentContentChangeEvent,
  TextDocumentIdentifier, VersionedTextDocumentIdentifier, WorkDoneProgressParams, WorkspaceSymbolParams,
  WorkspaceSymbolResponse,
};

use crate::support::{Client, find, labels, position, workspace};

pub(crate) const COIN: &str = r#"(module coin GOV
  "A token."
  (defcap GOV () true)
  (defschema account
    @doc "An account."
    balance:decimal
    guard:guard)
  (deftable accounts:{account})
  (defun get-balance:decimal (id:string)
    @doc "The balance of `id`."
    (with-read accounts id { 'balance := b } b))
  (defun transfer:string (from:string to:string amount:decimal)
    (let ((total (+ amount 1.0)))
      (get-balance from)
      (format "{} {}" [total to]))))
"#;

#[test]
fn diagnostics_cover_syntax_shadowing_and_types() {
  let root = workspace("diagnostics", &[]);
  let mut c = Client::start(root);
  let broken = c.open("broken.pact", "(module m g\n  (defun f () (+ 1 ))\n  (defun g (x) [x)");
  let ds = c.diagnostics(&broken);
  assert_ne!(ds.len(), 0);
  assert!(ds.iter().all(|d| d.source.as_deref() == Some("pact")));
  assert!(ds.iter().any(|d| d.range.start.line == 2), "{ds:?}");

  let script = c.open("shadow.repl", "(defun f (length) length)\n");
  let ds = c.diagnostics(&script);
  assert!(ds.iter().any(|d| d.message.contains("shadows native")), "{ds:?}");

  let typed = c.open(
    "typed.pact",
    "(module m g (defcap g () true) (defun f:integer () (+ 1 \"a\")))",
  );
  let ds = c.diagnostics(&typed);
  assert_eq!(ds.len(), 1, "{ds:?}");
  assert_eq!(ds[0].range.start.line, 0);
  c.shutdown();
}

#[test]
fn type_errors_point_at_the_declarations_they_break() {
  let iface = "(interface i1\n  (defun f:integer (x:integer)))\n";
  let root = workspace("related", &[("i1.pact", iface)]);
  let mut c = Client::start(root);
  let i1 = c.open("i1.pact", iface);
  let user = c.open(
    "user.pact",
    "(module u g (defcap g () true)\n  (defun call (m:module{i1}) (m::f \"x\")))",
  );
  let ds = c.diagnostics(&user);
  assert_eq!(ds.len(), 1, "{ds:?}");
  assert_eq!(ds[0].message, "expected integer, found string");
  let related = ds[0].related_information.as_ref().expect("related");
  assert_eq!(related.len(), 1, "{related:?}");
  assert_eq!(related[0].location.uri, i1);
  assert_eq!(related[0].location.range.start.line, 1);
  assert_eq!(related[0].message, "`f` is declared here, in interface i1");
  c.shutdown();
}

#[test]
fn incremental_edits_update_the_model() {
  let root = workspace("incremental", &[]);
  let mut c = Client::start(root);
  let text = "(module m g (defcap g () true) (defun f (x) x))";
  let uri = c.open("m.pact", text);
  c.diagnostics(&uri);
  c.notify::<DidChangeTextDocument>(DidChangeTextDocumentParams {
    text_document: VersionedTextDocumentIdentifier {
      uri: uri.clone(),
      version: 2,
    },
    content_changes: vec![TextDocumentContentChangeEvent {
      range: Some(Range::new(find(text, "x) x", 0, 0), find(text, "x) x", 0, 1))),
      range_length: None,
      text: "amount:decimal".to_owned(),
    }],
  });
  let edited = "(module m g (defcap g () true) (defun f (amount:decimal) x))";
  let hover = c.hover(&uri, find(edited, "amount", 0, 1)).unwrap();
  assert!(hover.contains("amount:decimal"), "{hover}");
  assert!(hover.contains("parameter of `f`"), "{hover}");
  let ds = c.diagnostics(&uri);
  assert!(ds.iter().any(|d| d.message.contains('x')), "{ds:?}");
  c.shutdown();
}

#[test]
fn hover_shows_native_docs_definitions_and_locals() {
  let root = workspace("hover", &[]);
  let mut c = Client::start(root);
  let uri = c.open("coin.pact", COIN);
  let native = c.hover(&uri, find(COIN, "(+ amount", 0, 1)).unwrap();
  assert!(native.starts_with("## add"), "{native}");
  let def = c.hover(&uri, find(COIN, "(get-balance from", 0, 2)).unwrap();
  assert!(def.contains("(defun get-balance:decimal (id:string))"), "{def}");
  assert!(def.contains("The balance of `id`."), "{def}");
  assert!(def.contains("in `coin`"), "{def}");
  let schema = c.hover(&uri, find(COIN, "{account}", 0, 2)).unwrap();
  assert!(schema.contains("balance:decimal"), "{schema}");
  let local = c.hover(&uri, find(COIN, "total to", 0, 0)).unwrap();
  assert!(local.contains("let binding"), "{local}");
  let module = c.hover(&uri, find(COIN, "coin", 0, 0)).unwrap();
  assert!(
    module.contains("(module coin GOV)") && module.contains("A token."),
    "{module}"
  );
  c.shutdown();
}

#[test]
fn navigation_crosses_files_in_the_workspace() {
  let test = "(load \"coin.pact\")\n(coin.transfer \"a\" \"b\" 1.0)\n(use coin)\n(get-balance \"a\")\n";
  let root = workspace("navigation", &[("coin.pact", COIN), ("test.repl", test)]);
  let mut c = Client::start(root);
  let coin = c.uri("coin.pact");
  let uri = c.open("test.repl", test);

  let def = c.definition(&uri, find(test, "transfer", 0, 1)).unwrap();
  assert_eq!(def.uri, coin);
  assert_eq!(def.range.start, find(COIN, "transfer:string", 0, 0));
  let def = c.definition(&uri, find(test, "get-balance", 0, 0)).unwrap();
  assert_eq!(def.range.start, find(COIN, "get-balance:decimal", 0, 0));
  let module = c.definition(&uri, find(test, "coin.transfer", 0, 1)).unwrap();
  assert_eq!(module.range.start, find(COIN, "coin", 0, 0));
  let loaded = c.definition(&uri, find(test, "coin.pact", 0, 1)).unwrap();
  assert_eq!(loaded.uri, coin);

  let local = c.definition(&coin, find(COIN, "total to", 0, 0)).unwrap();
  assert_eq!(local.range.start, find(COIN, "total (", 0, 0));
  let table = c.definition(&coin, find(COIN, "accounts id", 0, 0)).unwrap();
  assert_eq!(table.range.start, find(COIN, "accounts:", 0, 0));

  let refs = c
    .request::<References>(ReferenceParams {
      text_document_position: position(&coin, find(COIN, "get-balance:", 0, 0)),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
      context: ReferenceContext {
        include_declaration: true,
      },
    })
    .unwrap();
  let mut found: Vec<(bool, u32)> = refs.iter().map(|l| (l.uri == coin, l.range.start.line)).collect();
  found.sort_unstable();
  assert_eq!(found, [(false, 3), (true, 8), (true, 13)]);
  c.shutdown();
}

#[test]
fn rename_edits_every_file() {
  let test = "(coin.transfer \"a\" \"b\" 1.0)\n";
  let root = workspace("rename", &[("coin.pact", COIN), ("test.repl", test)]);
  let mut c = Client::start(root);
  let coin = c.uri("coin.pact");
  let edit = c
    .request::<Rename>(RenameParams {
      text_document_position: position(&coin, find(COIN, "transfer:", 0, 0)),
      new_name: "send".to_owned(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let Some(DocumentChanges::Edits(docs)) = edit.document_changes else {
    panic!()
  };
  let mut files: Vec<(String, usize)> = docs
    .iter()
    .map(|d| {
      let name = d.text_document.uri.as_str().rsplit('/').next().unwrap().to_owned();
      (name, d.edits.len())
    })
    .collect();
  files.sort();
  assert_eq!(files, [("coin.pact".to_owned(), 1), ("test.repl".to_owned(), 1)]);
  for d in &docs {
    for e in &d.edits {
      let OneOf::Left(e) = e else { panic!() };
      assert_eq!(e.new_text, "send");
    }
  }

  let local = c
    .request::<Rename>(RenameParams {
      text_document_position: position(&coin, find(COIN, "amount 1.0", 0, 0)),
      new_name: "qty".to_owned(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  let Some(DocumentChanges::Edits(docs)) = local.document_changes else {
    panic!()
  };
  assert_eq!(docs.len(), 1);
  assert_eq!(docs[0].edits.len(), 2);
  c.shutdown();
}

#[test]
fn completion_knows_members_locals_fields_and_natives() {
  let root = workspace("completion", &[("coin.pact", COIN)]);
  let mut c = Client::start(root);
  let text = "(coin.)\n(let ((alpha 1)) (+ al))\n(with-read coin.accounts \"k\" { ' })\n";
  let uri = c.open("t.repl", text);

  let members = c.completion(&uri, find(text, "coin.)", 0, 5));
  let names = labels(&members);
  assert!(names.contains(&"transfer") && names.contains(&"accounts"), "{names:?}");
  assert!(!names.contains(&"map"), "{names:?}");

  let scope = c.completion(&uri, find(text, "al))", 0, 2));
  let names = labels(&scope);
  assert!(
    names.contains(&"alpha") && names.contains(&"map") && names.contains(&"expect"),
    "{names:?}"
  );
  let alpha = scope.iter().find(|i| i.label == "alpha").unwrap();
  let Some(lsp_types::CompletionTextEdit::Edit(edit)) = &alpha.text_edit else {
    panic!()
  };
  assert_eq!(edit.range.start, find(text, "al))", 0, 0));
  let map = scope.iter().find(|i| i.label == "map").unwrap().clone();
  let resolved = c.request::<ResolveCompletionItem>(map);
  assert!(resolved.documentation.is_some());

  let fields = c.completion(&uri, find(text, "' }", 0, 1));
  let names = labels(&fields);
  assert_eq!(names, ["'balance", "'guard"]);
  c.shutdown();
}

#[test]
fn signature_help_for_definitions_and_natives() {
  let text = "(module m g (defcap g () true)\n  (defun f (a:integer b:string) a)\n  (defun h () (f 1 ) (fold (+) 0 )))";
  let root = workspace("signature", &[]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);
  let help = c
    .request::<SignatureHelpRequest>(SignatureHelpParams {
      context: None,
      text_document_position_params: position(&uri, find(text, "1 )", 0, 2)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(help.signatures[0].label, "(f a:integer b:string)");
  assert_eq!(help.active_parameter, Some(1));
  let help = c
    .request::<SignatureHelpRequest>(SignatureHelpParams {
      context: None,
      text_document_position_params: position(&uri, find(text, "0 )", 0, 2)),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(help.signatures[0].label, "(fold app init [list])");
  assert_eq!(help.active_parameter, Some(2));
  c.shutdown();
}

#[test]
fn symbols_formatting_and_tokens() {
  let root = workspace("symbols", &[("coin.pact", COIN)]);
  let mut c = Client::start(root);
  let uri = c.open("coin.pact", COIN);
  let Some(DocumentSymbolResponse::Nested(symbols)) = c.request::<DocumentSymbolRequest>(DocumentSymbolParams {
    text_document: TextDocumentIdentifier { uri: uri.clone() },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!()
  };
  assert_eq!(symbols.len(), 1);
  let members: Vec<&str> = symbols[0].children.iter().flatten().map(|s| s.name.as_str()).collect();
  assert_eq!(members, ["GOV", "account", "accounts", "get-balance", "transfer"]);

  // The nested and flat forms serialize alike, so the client reads it flat.
  let found = match c.request::<WorkspaceSymbolRequest>(WorkspaceSymbolParams {
    query: "getbal".to_owned(),
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) {
    Some(WorkspaceSymbolResponse::Flat(found)) => found.into_iter().map(|s| s.name).collect::<Vec<_>>(),
    Some(WorkspaceSymbolResponse::Nested(found)) => found.into_iter().map(|s| s.name).collect(),
    None => panic!(),
  };
  assert_eq!(found, ["get-balance"]);

  let messy = "(module m g (defcap g () true)\n(defun f () 1))";
  let messy_uri = c.open("messy.pact", messy);
  let edits = c
    .request::<Formatting>(DocumentFormattingParams {
      text_document: TextDocumentIdentifier { uri: messy_uri },
      options: FormattingOptions::default(),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })
    .unwrap();
  assert_eq!(edits.len(), 1);
  let formatted = kda_pact_fmt::format(messy, &kda_pact_fmt::FormatOptions::default()).unwrap();
  assert!(formatted.contains(&edits[0].new_text));

  let Some(SemanticTokensResult::Tokens(tokens)) = c.request::<SemanticTokensFullRequest>(SemanticTokensParams {
    text_document: TextDocumentIdentifier { uri },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!()
  };
  // `module`, `coin`, then `GOV` as a reference to the capability.
  let first: Vec<(u32, u32, u32)> = tokens.data[..3]
    .iter()
    .map(|t| (t.delta_start, t.length, t.token_type))
    .collect();
  assert_eq!(first, [(1, 6, 8), (7, 4, 0), (5, 3, 4)]);
  let classified = decode(COIN, &tokens.data);
  let class = |text: &str| {
    classified
      .iter()
      .find(|(t, ..)| t == text)
      .map(|&(_, ty, mods)| (ty, mods))
  };
  // Capabilities are functions and tables variables, told apart by the
  // `capability` (1 << 4) and `table` (1 << 5) modifiers; `@doc` is a
  // decorator (13).
  assert_eq!(class("GOV"), Some((4, 1 << 4)));
  assert_eq!(class("accounts"), Some((6, (1 << 5) | 1)));
  assert_eq!(class("@doc"), Some((13, 0)));

  let events =
    "(module m g (defcap g () true)\n  (defcap PAID (a:string) @event true)\n  (defun f () (emit-event (PAID \"a\"))))";
  let events_uri = c.open("events.pact", events);
  let Some(SemanticTokensResult::Tokens(tokens)) = c.request::<SemanticTokensFullRequest>(SemanticTokensParams {
    text_document: TextDocumentIdentifier { uri: events_uri },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!()
  };
  let paid: Vec<(u32, u32)> = decode(events, &tokens.data)
    .into_iter()
    .filter(|(t, ..)| t == "PAID")
    .map(|(_, ty, mods)| (ty, mods))
    .collect();
  assert_eq!(paid, [(4, (1 << 4) | (1 << 7) | 1), (4, (1 << 4) | (1 << 7))]);
  c.shutdown();
}

/// The text, type and modifiers of each token, for single-line ASCII tokens.
fn decode(text: &str, data: &[lsp_types::SemanticToken]) -> Vec<(String, u32, u32)> {
  let lines: Vec<&str> = text.lines().collect();
  let (mut line, mut col) = (0, 0);
  data
    .iter()
    .map(|t| {
      if t.delta_line > 0 {
        line += t.delta_line as usize;
        col = 0;
      }
      col += t.delta_start as usize;
      let piece = lines[line][col..col + t.length as usize].to_owned();
      (piece, t.token_type, t.token_modifiers_bitset)
    })
    .collect()
}

#[test]
fn positions_count_utf16_units() {
  let text = "(module m g (defcap g () true)\n  (defun f () (let ((y \"\u{1F600}\")) (+ \"\u{1F600}\" yy))))";
  let root = workspace("utf16", &[]);
  let mut c = Client::start(root);
  let uri = c.open("m.pact", text);
  assert!(c.hover(&uri, find(text, "yy)", 0, 1)).is_none());
  let def = c.definition(&uri, find(text, "y \"", 0, 0)).unwrap();
  assert_eq!(
    def.range,
    Range::new(find(text, "y \"", 0, 0), find(text, "y \"", 0, 1))
  );
  // The unresolved `yy` after two astral characters, and the lint that
  // `y` is never used.
  let ds = c.diagnostics(&uri);
  assert_eq!(ds.len(), 2, "{ds:?}");
  let unresolved = ds.iter().find(|d| d.message.contains("yy")).unwrap();
  assert_eq!(
    unresolved.range,
    Range::new(find(text, "yy", 0, 0), find(text, "yy", 0, 2))
  );
  let unused = ds.iter().find(|d| d.message.contains("`y`")).unwrap();
  assert_eq!(
    unused.range,
    Range::new(find(text, "y \"", 0, 0), find(text, "y \"", 0, 1))
  );
  c.shutdown();
}

#[test]
fn outline_reads_a_module_as_written() {
  let text = r#"(module token GOV
  @doc "A token."
  (defcap GOV () true)
  (defcap TRANSFER:bool (sender:string amount:decimal)
    @managed amount TRANSFER-mgr
    true)
  (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal) managed)
  (defschema account balance:decimal)
  (deftable accounts:{account})
  (defun transfer:string (sender:string amount:decimal)
    @doc "Moves AMOUNT."
    (require-capability (TRANSFER sender amount))
    "done")
  (defun open:string (owner:string) (insert accounts owner { 'balance: 0.0 }))
  (defun send:string (sender:string amount:decimal)
    (with-capability (TRANSFER sender amount)
      (with-capability (GOV) (transfer sender amount))
      (with-capability (TRANSFER sender amount) "again")))
)"#;
  let modules = kda_pact_lsp::outline(text, Some("free"));
  assert_eq!(modules.len(), 1);
  let m = &modules[0];
  assert_eq!(m.name, "free.token");
  assert_eq!(m.governance.as_deref(), Some("GOV"));
  assert_eq!(m.docs.as_deref(), Some("A token."));
  let transfer = m.defs.iter().find(|d| d.name == "transfer").unwrap();
  assert_eq!(transfer.kind, "defun");
  assert_eq!(transfer.head, "(defun transfer:string (sender:string amount:decimal))");
  assert_eq!(transfer.docs.as_deref(), Some("Moves AMOUNT."));
  assert_eq!(transfer.requires, ["TRANSFER"]);
  assert_eq!(transfer.acquires, Vec::<String>::new());
  let send = m.defs.iter().find(|d| d.name == "send").unwrap();
  assert_eq!(send.acquires, ["TRANSFER", "GOV"]);
  assert_eq!(send.requires, Vec::<String>::new());
  assert!(
    !send.writes,
    "send writes nothing itself; transfer, which it calls, would"
  );
  let mgr = m.defs.iter().find(|d| d.name == "TRANSFER-mgr").unwrap();
  assert!(!mgr.writes);
  assert!(m.defs.iter().find(|d| d.name == "open").unwrap().writes);
  assert_eq!(transfer.line, 9);
  let cap = m.defs.iter().find(|d| d.name == "TRANSFER").unwrap();
  assert_eq!(cap.meta.as_deref(), Some("@managed amount TRANSFER-mgr"));
  let table = m.defs.iter().find(|d| d.name == "accounts").unwrap();
  assert_eq!(table.ty.as_deref(), Some("account"));
  let schema = m.defs.iter().find(|d| d.name == "account").unwrap();
  assert_eq!(schema.params, [("balance".to_owned(), Some("decimal".to_owned()))]);
}
