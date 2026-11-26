//! `pact keygen`: a fresh ed25519 keypair in lower-case hex, as the
//! reference's `pact -g` prints it, or as JSON.

use std::process::ExitCode;

use clap::Args;
use kda_pact_crypto::{encode_base16, generate_ed25519_keypair};
use serde_json::json;

#[derive(Args)]
pub(crate) struct KeygenArgs {
  /// Print `{"public": ..., "secret": ...}` instead of two lines.
  #[arg(long)]
  json: bool,
}

pub(crate) fn run(args: &KeygenArgs) -> ExitCode {
  let keypair = match generate_ed25519_keypair() {
    Ok(k) => k,
    Err(e) => {
      eprintln!("pact: no randomness for a key: {e}");
      return ExitCode::FAILURE;
    },
  };
  let public = encode_base16(&keypair.public);
  let secret = encode_base16(&keypair.secret);
  if args.json {
    crate::outln!("{}", json!({ "public": public, "secret": secret }));
  } else {
    crate::outln!("public: {public}");
    crate::outln!("secret: {secret}");
  }
  ExitCode::SUCCESS
}
