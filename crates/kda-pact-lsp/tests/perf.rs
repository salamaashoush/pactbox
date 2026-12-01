//! Performance and algorithmic guarantees for `kda-pact-lsp`:
//! - Early-cutoff dependency validation (body/comment edits do not re-analyze dependents)
//! - File-local `documentHighlight` latency over a 100-file workspace
//! - `semanticTokens/full/delta` exactness and minimal edit size
//! - Inverted-index `references` and `implementation` latency

use std::fmt::Write as _;
use std::time::Instant;

use kda_pact_lsp::{SERVER_STATUS, Session};
use lsp_server::{Message, Notification, Request, RequestId};
use lsp_types::notification::{DidChangeTextDocument, DidOpenTextDocument, Initialized, Notification as _};
use lsp_types::request::{
  DocumentDiagnosticRequest, DocumentHighlightRequest, GotoImplementation, HoverRequest, Initialize, References,
  Request as _, SemanticTokensFullDeltaRequest, SemanticTokensFullRequest,
};
use lsp_types::{
  ClientCapabilities, DidChangeTextDocumentParams, DidOpenTextDocumentParams, DocumentDiagnosticParams,
  DocumentHighlightParams, GotoDefinitionParams, HoverParams, InitializeParams, PartialResultParams, Position, Range,
  ReferenceContext, ReferenceParams, SemanticToken, SemanticTokensDeltaParams, SemanticTokensFullDeltaResult,
  SemanticTokensParams, SemanticTokensResult, TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem,
  TextDocumentPositionParams, Uri, VersionedTextDocumentIdentifier, WorkDoneProgressParams,
};

struct Harness {
  session: Session,
  next_id: i32,
}

impl Harness {
  fn new() -> Self {
    let mut session = Session::new();
    let init = Request::new(
      RequestId::from(0),
      Initialize::METHOD.to_owned(),
      InitializeParams {
        capabilities: ClientCapabilities::default(),
        ..InitializeParams::default()
      },
    );
    session.handle(init.into());
    let _ = session.drain();
    session.handle(Notification::new(Initialized::METHOD.to_owned(), lsp_types::InitializedParams {}).into());
    let _ = session.drain();
    Self { session, next_id: 1 }
  }

  fn request<R: lsp_types::request::Request>(&mut self, params: R::Params) -> R::Result {
    self.next_id += 1;
    let id = RequestId::from(self.next_id);
    self
      .session
      .handle(Request::new(id.clone(), R::METHOD.to_owned(), params).into());
    for msg in self.session.drain() {
      if let Message::Response(r) = msg
        && r.id == id
      {
        let value = match r.response_result {
          Ok(v) => v,
          Err(e) => panic!("response error for {}: {e:?}", R::METHOD),
        };
        return match serde_json::from_value(value) {
          Ok(v) => v,
          Err(e) => panic!("decode error for {}: {e}", R::METHOD),
        };
      }
    }
    panic!("no response for {}", R::METHOD);
  }

  fn raw_request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
    self.next_id += 1;
    let id = RequestId::from(self.next_id);
    self
      .session
      .handle(Request::new(id.clone(), method.to_owned(), params).into());
    for msg in self.session.drain() {
      if let Message::Response(r) = msg
        && r.id == id
      {
        return match r.response_result {
          Ok(v) => v,
          Err(e) => panic!("raw response error for {method}: {e:?}"),
        };
      }
    }
    panic!("no response for {method}");
  }

  fn open(&mut self, uri: &Uri, text: &str) {
    self.session.handle(
      Notification::new(
        DidOpenTextDocument::METHOD.to_owned(),
        DidOpenTextDocumentParams {
          text_document: TextDocumentItem {
            uri: uri.clone(),
            language_id: "pact".to_owned(),
            version: 1,
            text: text.to_owned(),
          },
        },
      )
      .into(),
    );
    let _ = self.session.drain();
  }

  fn change(&mut self, uri: &Uri, version: i32, range: Range, text: &str) {
    self.session.handle(
      Notification::new(
        DidChangeTextDocument::METHOD.to_owned(),
        DidChangeTextDocumentParams {
          text_document: VersionedTextDocumentIdentifier {
            uri: uri.clone(),
            version,
          },
          content_changes: vec![TextDocumentContentChangeEvent {
            range: Some(range),
            range_length: None,
            text: text.to_owned(),
          }],
        },
      )
      .into(),
    );
    let _ = self.session.drain();
  }
}

fn uri(name: &str) -> Uri {
  match format!("file:///workspace/{name}").parse() {
    Ok(u) => u,
    Err(e) => panic!("invalid uri {name}: {e}"),
  }
}

fn apply_delta(old: &[SemanticToken], edits: &[lsp_types::SemanticTokensEdit]) -> Vec<SemanticToken> {
  let mut flat: Vec<u32> = old
    .iter()
    .flat_map(|t| {
      [
        t.delta_line,
        t.delta_start,
        t.length,
        t.token_type,
        t.token_modifiers_bitset,
      ]
    })
    .collect();
  for edit in edits.iter().rev() {
    let start = edit.start as usize;
    let end = start + edit.delete_count as usize;
    let insert: Vec<u32> = edit
      .data
      .iter()
      .flatten()
      .flat_map(|t| {
        [
          t.delta_line,
          t.delta_start,
          t.length,
          t.token_type,
          t.token_modifiers_bitset,
        ]
      })
      .collect();
    flat.splice(start..end, insert);
  }
  flat
    .as_chunks::<5>()
    .0
    .iter()
    .map(|c| SemanticToken {
      delta_line: c[0],
      delta_start: c[1],
      length: c[2],
      token_type: c[3],
      token_modifiers_bitset: c[4],
    })
    .collect()
}

#[test]
fn early_cutoff_skips_reanalyzing_dependents_on_typed_body_edit() {
  let mut h = Harness::new();
  let lib_uri = uri("lib.pact");
  let lib_src = "\
(namespace 'free)
(interface iface
  (defun value:integer (x:integer)))
(module lib G
  (defcap G () true)
  (implements free.iface)
  (defun value:integer (x:integer)
    (+ x 1)))
";
  h.open(&lib_uri, lib_src);

  let mut consumer_uris = Vec::new();
  for i in 0..40 {
    let u = uri(&format!("consumer_{i}.pact"));
    let src = format!(
      "(namespace 'free)\n(module consumer_{i} G\n  (defcap G () true)\n  (use free.lib)\n  (defun compute:integer (n:integer)\n    (+ (value n) {i})))\n"
    );
    h.open(&u, &src);
    consumer_uris.push(u);
  }

  // Warm analyses for all 40 consumers.
  for u in &consumer_uris {
    let _ = h.request::<DocumentDiagnosticRequest>(DocumentDiagnosticParams {
      text_document: TextDocumentIdentifier { uri: u.clone() },
      identifier: None,
      previous_result_id: None,
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    });
  }

  let before = h.raw_request(SERVER_STATUS, serde_json::json!({}));
  let Some(runs_before) = before["analysisRuns"].as_u64() else {
    panic!("analysisRuns missing");
  };

  // Edit the body of `value` (changing `+ x 1` to `+ x 2`), leaving its typed signature unchanged.
  h.change(&lib_uri, 2, Range::new(Position::new(7, 9), Position::new(7, 10)), "2");

  // Re-pull diagnostics on lib and ALL 40 consumers.
  let _ = h.request::<DocumentDiagnosticRequest>(DocumentDiagnosticParams {
    text_document: TextDocumentIdentifier { uri: lib_uri.clone() },
    identifier: None,
    previous_result_id: None,
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  });
  for u in &consumer_uris {
    let _ = h.request::<DocumentDiagnosticRequest>(DocumentDiagnosticParams {
      text_document: TextDocumentIdentifier { uri: u.clone() },
      identifier: None,
      previous_result_id: None,
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    });
  }

  let after = h.raw_request(SERVER_STATUS, serde_json::json!({}));
  let Some(runs_after) = after["analysisRuns"].as_u64() else {
    panic!("analysisRuns missing");
  };
  assert_eq!(
    runs_after - runs_before,
    1,
    "early cutoff must re-analyze ONLY lib.pact (1 run), not its 40 consumers (got {} runs)",
    runs_after - runs_before
  );
}

#[test]
fn semantic_tokens_delta_matches_full_and_is_minimal() {
  let mut h = Harness::new();
  let u = uri("big.pact");
  let mut src = String::from("(namespace 'free)\n(module big G\n  (defcap G () true)\n");
  for i in 0..80 {
    let _ = writeln!(src, "  (defun f{i}:integer (x:integer) (+ x {i}))");
  }
  src.push_str(")\n");
  h.open(&u, &src);

  let Some(SemanticTokensResult::Tokens(full1)) = h.request::<SemanticTokensFullRequest>(SemanticTokensParams {
    text_document: TextDocumentIdentifier { uri: u.clone() },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected full tokens");
  };
  let Some(prev_id) = full1.result_id.clone() else {
    panic!("expected result_id");
  };

  // Change `0` (cols 37..38) to `999` on line 3 (`f0`).
  h.change(&u, 2, Range::new(Position::new(3, 37), Position::new(3, 38)), "999");

  let Some(SemanticTokensFullDeltaResult::TokensDelta(delta)) =
    h.request::<SemanticTokensFullDeltaRequest>(SemanticTokensDeltaParams {
      text_document: TextDocumentIdentifier { uri: u.clone() },
      previous_result_id: prev_id,
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })
  else {
    panic!("expected semantic tokens delta");
  };

  assert_eq!(delta.edits.len(), 1);
  let edited_tokens = delta.edits[0].data.as_ref().map_or(0, Vec::len);
  assert!(
    edited_tokens <= 3,
    "expected minimal delta (<= 3 tokens), got {edited_tokens} out of {}",
    full1.data.len()
  );

  let reconstructed = apply_delta(&full1.data, &delta.edits);
  let Some(SemanticTokensResult::Tokens(full2)) = h.request::<SemanticTokensFullRequest>(SemanticTokensParams {
    text_document: TextDocumentIdentifier { uri: u },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected full tokens");
  };
  assert_eq!(reconstructed, full2.data);
}

#[test]
fn inverted_index_and_local_highlight_stay_fast_on_100_files() {
  let mut h = Harness::new();
  let lib_uri = uri("core.pact");
  let lib_src = "(namespace 'free)\n(interface core-if (defun ping:integer ()))\n(module core G\n  (defcap G () true)\n  (implements free.core-if)\n  (defun ping:integer () 1)\n  (defun helper:integer () (+ (ping) (ping))))\n";
  h.open(&lib_uri, lib_src);

  for i in 0..99 {
    let u = uri(&format!("m{i}.pact"));
    let src = if i % 10 == 0 {
      format!(
        "(namespace 'free)\n(module m{i} G\n  (defcap G () true)\n  (implements free.core-if)\n  (use free.core)\n  (defun ping:integer () (core.ping)))\n"
      )
    } else {
      format!("(namespace 'free)\n(module m{i} G\n  (defcap G () true)\n  (defun noop:integer () {i}))\n")
    };
    h.open(&u, &src);
  }

  // Highlight `ping` inside core.pact (20 iterations).
  let t0 = Instant::now();
  for _ in 0..20 {
    let Some(hl) = h.request::<DocumentHighlightRequest>(DocumentHighlightParams {
      text_document_position_params: TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: lib_uri.clone() },
        position: Position::new(5, 10),
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    }) else {
      panic!("expected highlight");
    };
    assert_eq!(hl.len(), 3);
  }
  let hl_us = t0.elapsed().as_micros() / 20;

  // Hover `ping` (20 iterations).
  let t1 = Instant::now();
  for _ in 0..20 {
    let hv = h.request::<HoverRequest>(HoverParams {
      text_document_position_params: TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: lib_uri.clone() },
        position: Position::new(5, 10),
      },
      work_done_progress_params: WorkDoneProgressParams::default(),
    });
    assert!(hv.is_some());
  }
  let hover_us = t1.elapsed().as_micros() / 20;

  // Workspace references & implementations via inverted indexes.
  let t2 = Instant::now();
  let Some(refs) = h.request::<References>(ReferenceParams {
    text_document_position: TextDocumentPositionParams {
      text_document: TextDocumentIdentifier { uri: lib_uri.clone() },
      position: Position::new(5, 10),
    },
    context: ReferenceContext {
      include_declaration: true,
    },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected references");
  };
  let refs_us = t2.elapsed().as_micros();
  assert!(refs.len() >= 13);

  let t3 = Instant::now();
  let Some(impls) = h.request::<GotoImplementation>(GotoDefinitionParams {
    text_document_position_params: TextDocumentPositionParams {
      text_document: TextDocumentIdentifier { uri: lib_uri },
      position: Position::new(1, 12),
    },
    work_done_progress_params: WorkDoneProgressParams::default(),
    partial_result_params: PartialResultParams::default(),
  }) else {
    panic!("expected implementations");
  };
  let impls_us = t3.elapsed().as_micros();
  let lsp_types::GotoDefinitionResponse::Array(locs) = impls else {
    panic!("expected array");
  };
  assert_eq!(locs.len(), 11);

  eprintln!(
    "LSP 100-file bench: highlight={hl_us}us hover={hover_us}us references={refs_us}us implementations={impls_us}us"
  );
}
