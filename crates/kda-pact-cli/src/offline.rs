//! Offline signing (`docs/plans/project-and-deploy.md` section 4.6): `pact
//! sign` adds signatures to signature data, as `pact request --unsigned`
//! and `pact deploy --offline-sign` write it, and `pact combine-sigs` merges
//! copies signed by different people. Both print the signature data while
//! a signature is missing, and the command once every signer has signed.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use kda_pact_api::{KeyFile, SigData, add_sigs, combine_sigs};

#[derive(Args)]
pub(crate) struct SignArgs {
  /// The signature data.
  file: PathBuf,

  /// A key file to sign with, as `pact keygen` writes it (repeatable).
  #[arg(long = "key-file", value_name = "FILE")]
  key_files: Vec<PathBuf>,

  /// A keystore key to sign with (repeatable).
  #[arg(long, value_name = "NAME")]
  keystore: Vec<String>,
}

#[derive(Args)]
pub(crate) struct CombineArgs {
  /// Copies of one command's signature data.
  #[arg(required = true)]
  files: Vec<PathBuf>,
}

fn read(path: &PathBuf) -> Result<SigData, String> {
  let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  SigData::from_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn finish(result: Result<String, String>) -> ExitCode {
  match result {
    Ok(out) => {
      crate::out!("{out}");
      if !out.ends_with('\n') {
        crate::outln!();
      }
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

pub(crate) fn sign(args: &SignArgs) -> ExitCode {
  finish((|| {
    let data = read(&args.file)?;
    let mut keys = Vec::new();
    for path in &args.key_files {
      let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
      keys.push(KeyFile::from_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    for name in &args.keystore {
      keys.push(crate::key::unlock(name)?);
    }
    if keys.is_empty() {
      return Err("give --key-file or --keystore".to_owned());
    }
    add_sigs(data, &keys, true)
  })())
}

pub(crate) fn combine(args: &CombineArgs) -> ExitCode {
  finish((|| {
    let datas = args.files.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    combine_sigs(&datas, true)
  })())
}
