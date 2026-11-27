//! A reference external signer: answers one sign request over the
//! external signer protocol with the key in the file
//! `PACT_SIGNER_KEY_FILE` names, a key file as `pact keygen` writes it.

use std::process::ExitCode;

use kda_pact_api::KeyFile;
use kda_pact_project::external::serve;

fn main() -> ExitCode {
  let key = std::env::var("PACT_SIGNER_KEY_FILE")
    .map_err(|_| "set PACT_SIGNER_KEY_FILE to a key file".to_owned())
    .and_then(|path| std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}")))
    .and_then(|text| KeyFile::from_yaml(&text));
  let key = match key {
    Ok(k) => k,
    Err(e) => {
      eprintln!("pact-keyfile-signer: {e}");
      return ExitCode::FAILURE;
    },
  };
  let served = serve(&mut std::io::stdin().lock(), &mut std::io::stdout().lock(), |request| {
    if request.public == key.public_hex() {
      Ok(key.sign(&request.hash))
    } else {
      Err(format!(
        "this signer holds {}, not {}",
        key.public_hex(),
        request.public
      ))
    }
  });
  match served {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact-keyfile-signer: {e}");
      ExitCode::FAILURE
    },
  }
}
