//! The server driven over an in-memory connection, request by request.

#[cfg(test)]
mod server {
  use std::path::{Path, PathBuf};
  use std::thread::JoinHandle;
  use std::time::Duration;

  use kda_pact_lsp::{LspError, run};
  use lsp_server::{Connection, Message, Notification, Request, RequestId};
  use lsp_types::notification::{
    DidChangeTextDocument, DidOpenTextDocument, Exit, Initialized, Notification as _, PublishDiagnostics,
  };
  use lsp_types::request::{
    Completion, DocumentSymbolRequest, Formatting, GotoDefinition, HoverRequest, Initialize, References, Rename,
    ResolveCompletionItem, SemanticTokensFullRequest, Shutdown, SignatureHelpRequest, WorkspaceSymbolRequest,
  };
  use lsp_types::{
    ClientCapabilities, CompletionItem, CompletionParams, CompletionResponse, Diagnostic, DidChangeTextDocumentParams,
    DidOpenTextDocumentParams, DocumentChanges, DocumentFormattingParams, DocumentSymbolParams, DocumentSymbolResponse,
    FormattingOptions, GotoDefinitionParams, GotoDefinitionResponse, HoverContents, HoverParams, InitializeParams,
    InitializeResult, Location, OneOf, PartialResultParams, Position, PublishDiagnosticsParams, Range,
    ReferenceContext, ReferenceParams, RenameParams, SemanticTokensParams, SemanticTokensResult, SignatureHelpParams,
    TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams, Uri,
    VersionedTextDocumentIdentifier, WorkDoneProgressParams, WorkspaceFolder, WorkspaceSymbolParams,
    WorkspaceSymbolResponse,
  };

  struct Client {
    conn: Connection,
    server: Option<JoinHandle<Result<(), LspError>>>,
    next: i32,
    diagnostics: Vec<PublishDiagnosticsParams>,
    root: PathBuf,
  }

  /// A workspace folder with `files` on disk.
  fn workspace(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp").join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
      std::fs::write(root.join(path), text).unwrap();
    }
    root
  }

  fn uri(path: &Path) -> Uri {
    format!("file://{}", path.display()).parse().unwrap()
  }

  impl Client {
    fn start(root: PathBuf) -> Self {
      let (server, conn) = Connection::memory();
      let handle = std::thread::spawn(move || run(&server));
      let mut client = Self {
        conn,
        server: Some(handle),
        next: 0,
        diagnostics: Vec::new(),
        root,
      };
      let params = InitializeParams {
        capabilities: ClientCapabilities::default(),
        workspace_folders: Some(vec![WorkspaceFolder {
          uri: uri(&client.root),
          name: "test".to_owned(),
        }]),
        ..InitializeParams::default()
      };
      let result: InitializeResult = client.request::<Initialize>(params);
      assert!(result.capabilities.hover_provider.is_some());
      client.notify::<Initialized>(lsp_types::InitializedParams {});
      client
    }

    fn uri(&self, name: &str) -> Uri {
      uri(&self.root.join(name))
    }

    fn notify<N: lsp_types::notification::Notification>(&self, params: N::Params) {
      self
        .conn
        .sender
        .send(Notification::new(N::METHOD.to_owned(), params).into())
        .unwrap();
    }

    fn recv(&mut self) -> Message {
      self.conn.receiver.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn request<R: lsp_types::request::Request>(&mut self, params: R::Params) -> R::Result {
      self.next += 1;
      let id = RequestId::from(self.next);
      self
        .conn
        .sender
        .send(Request::new(id.clone(), R::METHOD.to_owned(), params).into())
        .unwrap();
      loop {
        match self.recv() {
          Message::Response(r) if r.id == id => {
            return serde_json::from_value(r.response_result.unwrap()).unwrap();
          },
          Message::Notification(n) if n.method == PublishDiagnostics::METHOD => {
            self.diagnostics.push(serde_json::from_value(n.params).unwrap());
          },
          _ => {},
        }
      }
    }

    fn open(&mut self, name: &str, text: &str) -> Uri {
      let uri = self.uri(name);
      self.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
        text_document: TextDocumentItem {
          uri: uri.clone(),
          language_id: "pact".to_owned(),
          version: 1,
          text: text.to_owned(),
        },
      });
      uri
    }

    /// The next diagnostics published for `uri`.
    fn diagnostics(&mut self, uri: &Uri) -> Vec<Diagnostic> {
      loop {
        if let Some(i) = self.diagnostics.iter().position(|d| &d.uri == uri) {
          return self.diagnostics.remove(i).diagnostics;
        }
        if let Message::Notification(n) = self.recv()
          && n.method == PublishDiagnostics::METHOD
        {
          self.diagnostics.push(serde_json::from_value(n.params).unwrap());
        }
      }
    }

    fn hover(&mut self, uri: &Uri, at: Position) -> Option<String> {
      let hover = self.request::<HoverRequest>(HoverParams {
        text_document_position_params: position(uri, at),
        work_done_progress_params: WorkDoneProgressParams::default(),
      })?;
      match hover.contents {
        HoverContents::Markup(m) => Some(m.value),
        other => panic!("{other:?}"),
      }
    }

    fn definition(&mut self, uri: &Uri, at: Position) -> Option<Location> {
      match self.request::<GotoDefinition>(GotoDefinitionParams {
        text_document_position_params: position(uri, at),
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
      })? {
        GotoDefinitionResponse::Scalar(l) => Some(l),
        other => panic!("{other:?}"),
      }
    }

    fn completion(&mut self, uri: &Uri, at: Position) -> Vec<CompletionItem> {
      match self.request::<Completion>(CompletionParams {
        text_document_position: position(uri, at),
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
        context: None,
      }) {
        Some(CompletionResponse::Array(items)) => items,
        other => panic!("{other:?}"),
      }
    }

    fn shutdown(mut self) {
      self.request::<Shutdown>(());
      self.notify::<Exit>(());
      self.server.take().unwrap().join().unwrap().unwrap();
    }
  }

  fn position(uri: &Uri, at: Position) -> TextDocumentPositionParams {
    TextDocumentPositionParams {
      text_document: TextDocumentIdentifier { uri: uri.clone() },
      position: at,
    }
  }

  /// The position of the `n`th (from 0) occurrence of `needle` in `text`,
  /// plus `delta` columns, in UTF-16.
  fn find(text: &str, needle: &str, n: usize, delta: u32) -> Position {
    let offset = text.match_indices(needle).nth(n).unwrap().0;
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let col = before.rsplit('\n').next().unwrap().encode_utf16().count();
    Position::new(u32::try_from(line).unwrap(), u32::try_from(col).unwrap() + delta)
  }

  fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|i| i.label.as_str()).collect()
  }

  const COIN: &str = r#"(module coin GOV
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
    let text =
      "(module m g (defcap g () true)\n  (defun f (a:integer b:string) a)\n  (defun h () (f 1 ) (fold (+) 0 )))";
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
    c.shutdown();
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
    let ds = c.diagnostics(&uri);
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].range.start, find(text, "yy", 0, 0));
    assert_eq!(ds[0].range.end, find(text, "yy", 0, 2));
    c.shutdown();
  }
}
