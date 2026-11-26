//! Diagnostics, computed off the main loop: the check pipeline `pact check`
//! runs (every syntax error, shadowed native, lowering and type error),
//! debounced so a burst of edits is checked once, and published straight
//! to the client.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use kda_pact_repl::check::{Severity, check};
use lsp_server::{Message, Notification};
use lsp_types::notification::{Notification as _, PublishDiagnostics};
use lsp_types::{Diagnostic, DiagnosticSeverity, PublishDiagnosticsParams, Uri};

use crate::lines::Lines;

/// How long the documents must stay unchanged before they are checked.
const DEBOUNCE: Duration = Duration::from_millis(120);

pub(crate) enum Job {
  Check {
    uri: Uri,
    /// The path the pipeline resolves `load` from.
    name: String,
    version: Option<i32>,
    text: Arc<str>,
  },
  /// The document closed: clear its diagnostics and drop any pending check.
  Clear(Uri),
}

impl Job {
  fn uri(&self) -> &Uri {
    match self {
      Self::Check { uri, .. } | Self::Clear(uri) => uri,
    }
  }
}

pub(crate) struct Worker {
  pub(crate) jobs: Sender<Job>,
  pub(crate) thread: JoinHandle<()>,
}

pub(crate) fn spawn(client: Sender<Message>) -> std::io::Result<Worker> {
  let (jobs, rx) = crossbeam_channel::unbounded();
  let thread = std::thread::Builder::new()
    .name("pact-diagnostics".to_owned())
    .spawn(move || run(&rx, &client))?;
  Ok(Worker { jobs, thread })
}

fn run(rx: &Receiver<Job>, client: &Sender<Message>) {
  let mut pending: BTreeMap<String, Job> = BTreeMap::new();
  while let Ok(job) = rx.recv() {
    pending.insert(job.uri().as_str().to_owned(), job);
    loop {
      match rx.recv_timeout(DEBOUNCE) {
        Ok(job) => {
          pending.insert(job.uri().as_str().to_owned(), job);
        },
        Err(RecvTimeoutError::Timeout) => break,
        Err(RecvTimeoutError::Disconnected) => return,
      }
    }
    for (_, job) in std::mem::take(&mut pending) {
      let params = match job {
        Job::Check {
          uri,
          name,
          version,
          text,
        } => PublishDiagnosticsParams {
          diagnostics: diagnose(&name, &text),
          uri,
          version,
        },
        Job::Clear(uri) => PublishDiagnosticsParams {
          uri,
          diagnostics: Vec::new(),
          version: None,
        },
      };
      let note = Notification::new(PublishDiagnostics::METHOD.to_owned(), params);
      if client.send(note.into()).is_err() {
        return;
      }
    }
  }
}

pub(crate) fn diagnose(name: &str, text: &str) -> Vec<Diagnostic> {
  let lines = Lines::new(text);
  check(name, text)
    .into_iter()
    .map(|d| Diagnostic {
      range: lsp_types::Range {
        start: lines.line_col_position(text, d.span.start),
        end: lines.line_col_position(text, d.span.end),
      },
      severity: Some(match d.severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
      }),
      source: Some("pact".to_owned()),
      message: d.message,
      ..Diagnostic::default()
    })
    .collect()
}
