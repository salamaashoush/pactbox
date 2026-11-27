//! `pact request`: a command built from a request YAML file, as the
//! reference's `pact -a` and `pact -u` print it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use kda_pact_api::{ApiRequest, SubmitBatch};
use kda_pact_value::Time;

#[derive(Args)]
pub(crate) struct RequestArgs {
  /// The request YAML: code or codeFile, data or dataFile, keyPairs or
  /// signers, nonce, publicMeta, networkId, and for a continuation
  /// pactTxHash, step, rollback and proof. Files are read relative to it.
  request: PathBuf,

  /// Print the bare command, the `/local` body, rather than a `/send`
  /// batch.
  #[arg(short, long, conflicts_with = "unsigned")]
  local: bool,

  /// Print the YAML for offline signing: the payload, its hash, and each
  /// of the request's `signers` without a signature.
  #[arg(short, long)]
  unsigned: bool,
}

pub(crate) fn run(args: &RequestArgs) -> ExitCode {
  let text = match std::fs::read_to_string(&args.request) {
    Ok(t) => t,
    Err(e) => {
      eprintln!("pact: {}: {e}", args.request.display());
      return ExitCode::FAILURE;
    },
  };
  let dir = args.request.parent().unwrap_or(Path::new(""));
  let now = now();
  let request = ApiRequest::from_yaml(&text);
  let output = if args.unsigned {
    request.and_then(|r| r.unsigned_sig_data(dir, now))
  } else {
    request.and_then(|r| r.signed_command(dir, now)).map(|cmd| {
      if args.local {
        cmd.to_json()
      } else {
        SubmitBatch { cmds: vec![cmd] }.to_json()
      }
    })
  };
  match output {
    Ok(out) => {
      crate::outln!("{out}");
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

/// The wall clock, for a request's default nonce and creation time.
pub(crate) fn now() -> Time {
  Time::from_posix_micros(
    SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX)),
  )
}
