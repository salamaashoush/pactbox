//! `pact keygen`: a fresh keypair in lower-case hex, an ed25519 one as the
//! reference's `pact -g` prints it, or as JSON. Another scheme's key adds
//! its `scheme`, so the output is a key file `pact key import` and
//! `pact sign --key-file` read.

use std::process::ExitCode;

use clap::Args;
use kda_pact_api::{Scheme, SigningKey};
use serde_json::json;

#[derive(Args)]
pub(crate) struct KeygenArgs {
  /// Print `{"public": ..., "secret": ...}` instead of two lines.
  #[arg(long)]
  json: bool,

  /// The key's signature scheme: ED25519, or SLH-DSA-SHA2-128s, -192s or
  /// -256s for a post-quantum key.
  #[arg(long, default_value = "ED25519", value_parser = crate::key::scheme)]
  scheme: Scheme,
}

pub(crate) fn run(args: &KeygenArgs) -> ExitCode {
  let key = match SigningKey::generate(args.scheme) {
    Ok(k) => k,
    Err(e) => {
      eprintln!("pact: no randomness for a key: {e}");
      return ExitCode::FAILURE;
    },
  };
  if args.json {
    let mut out = json!({ "public": key.public_hex(), "secret": *key.secret_hex() });
    if args.scheme != Scheme::Ed25519 {
      out["scheme"] = json!(args.scheme.name());
    }
    crate::outln!("{out}");
  } else {
    crate::out!("{}", &*key.to_yaml());
  }
  ExitCode::SUCCESS
}
