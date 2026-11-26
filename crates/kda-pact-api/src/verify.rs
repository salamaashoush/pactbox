//! Checking a command before it runs: the payload decodes and its code
//! parses, the hash is the payload's, and each signer's signature holds.

use std::fmt;

use kda_pact_crypto::{PactHash, WebAuthnSignature, decode_base16, encode_base16, verify_ed25519, verify_webauthn};
use kda_pact_syntax::{Entry, Parse, parse};

use crate::command::{Command, PactRpc, Payload, Scheme, Signer, UserSig};
use crate::json::{self, DecodeError, ObjectWriter, string};
use kda_pact_value::show;

/// The decoded payload of a command whose code parsed and whose hash and
/// signatures hold.
#[derive(Clone, Debug)]
pub struct VerifiedCommand {
  pub payload: Payload,
  /// The parsed code of an `exec` payload.
  pub code: Option<Parse>,
}

/// Why a command was rejected. `Display` is the reference's text, which its
/// server reports as the transaction's error message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
  Payload(DecodeError),
  /// The code's first syntax error, as the reference renders it.
  Syntax(String),
  HashMismatch {
    received: PactHash,
    computed: PactHash,
  },
  SigCountMismatch,
  /// Each failing signer, shown as the reference shows it, with its error.
  InvalidSigs(Vec<(String, String)>),
}

impl fmt::Display for CommandError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("Invalid command: ")?;
    match self {
      Self::Payload(e) => write!(f, "{e}"),
      Self::Syntax(e) => f.write_str(e),
      Self::HashMismatch { received, computed } => {
        write!(
          f,
          "Hash Mismatch, received {received} but our hashing resulted in {computed}"
        )
      },
      Self::SigCountMismatch => f.write_str("Number of sig(s) does not match number of signer(s)"),
      Self::InvalidSigs(failed) => {
        let mut out = String::new();
        let mut o = ObjectWriter::new(&mut out);
        for (signer, err) in failed {
          string(o.key(signer), err);
        }
        o.finish();
        write!(f, "Invalid sig(s) found: {}", show::bytes(out.as_bytes()))
      },
    }
  }
}

impl std::error::Error for CommandError {}

impl Command {
  /// The reference's `verifyCommand`.
  ///
  /// # Errors
  ///
  /// The first check that fails, in the reference's order: payload, code,
  /// hash, signature count, signatures.
  pub fn verify(&self) -> Result<VerifiedCommand, CommandError> {
    let payload = Payload::from_json(&self.cmd).map_err(CommandError::Payload)?;
    let code = match &payload.rpc {
      PactRpc::Exec(e) => {
        let parsed = parse(&e.code, Entry::Program);
        if let Some(err) = parsed.consensus_error() {
          return Err(CommandError::Syntax(err.repl_message(&e.code, &parsed.tokens)));
        }
        Some(parsed)
      },
      PactRpc::Continuation(_) => None,
    };
    let computed = PactHash::of(self.cmd.as_bytes());
    if computed != self.hash {
      return Err(CommandError::HashMismatch {
        received: self.hash,
        computed,
      });
    }
    if self.sigs.len() != payload.signers.len() {
      return Err(CommandError::SigCountMismatch);
    }
    let failed: Vec<(String, String)> = self
      .sigs
      .iter()
      .zip(&payload.signers)
      .filter_map(|(sig, signer)| {
        verify_user_sig(&self.hash, sig, signer)
          .err()
          .map(|e| (signer.haskell_show(), e))
      })
      .collect();
    if !failed.is_empty() {
      return Err(CommandError::InvalidSigs(failed));
    }
    Ok(VerifiedCommand { payload, code })
  }
}

/// The reference's `verifyUserSig`: whether `sig` is `signer`'s signature of
/// `hash`, with its error text otherwise.
///
/// # Errors
///
/// The reference's message for the first check that fails.
pub fn verify_user_sig(hash: &PactHash, sig: &UserSig, signer: &Signer) -> Result<(), String> {
  match (sig, signer.scheme.unwrap_or(Scheme::Ed25519)) {
    (UserSig::Ed25519(sig), Scheme::Ed25519) => {
      if signer.address.as_ref().is_some_and(|a| *a != signer.pub_key) {
        return Err("address does not match pubkey".to_owned());
      }
      let key = ed25519_part::<32>(&signer.pub_key, "pubkey", "Public Key")?;
      let sig = ed25519_part::<64>(sig, "signature", "Signature")?;
      if verify_ed25519(&key, hash.as_bytes(), &sig) {
        Ok(())
      } else {
        Err("invalid ed25519 signature".to_owned())
      }
    },
    (UserSig::WebAuthn(sig), Scheme::WebAuthn) => {
      let hex = signer.pub_key.strip_prefix("WEBAUTHN-").unwrap_or(&signer.pub_key);
      let bytes = decode_base16(hex.as_bytes()).map_err(|e| format!("failed to parse webauthn pubkey: {e}"))?;
      let key = kda_pact_crypto::parse_webauthn_public_key(&bytes).ok_or_else(|| {
        "failed to parse webauthn pubkey: WebAuthn public key parsing: not a COSE EdDSA or ES256 key".to_owned()
      })?;
      let signature = WebAuthnSignature {
        client_data_json: &sig.client_data_json,
        authenticator_data: &sig.authenticator_data,
        signature: &sig.signature,
      };
      verify_webauthn(hash, &key, &signature, challenge).map_err(|e| e.to_string())
    },
    (sig, _) => Err(format!(
      "scheme of {} does not match signature type {}",
      signer
        .scheme
        .map_or_else(|| "Nothing".to_owned(), |s| format!("Just {}", s.name())),
      match sig {
        UserSig::Ed25519(_) => "ED25519",
        UserSig::WebAuthn(_) => "WebAuthn",
      }
    )),
  }
}

/// A hex key or signature of exactly `N` bytes.
fn ed25519_part<const N: usize>(hex: &str, what: &str, title: &str) -> Result<[u8; N], String> {
  let bytes = decode_base16(hex.as_bytes()).map_err(|e| format!("failed to parse ed25519 {what}: {e}"))?;
  <[u8; N]>::try_from(bytes.as_slice()).map_err(|_| {
    format!(
      "failed to parse ed25519 {what}: Invalid ED25519 {title}: {}",
      show::string(&encode_base16(&bytes))
    )
  })
}

/// The `challenge` of WebAuthn client data, read as the reference's
/// `ClientDataJSON` decoder reads it.
fn challenge(client_data: &[u8]) -> Result<String, String> {
  let text = std::str::from_utf8(client_data).map_err(|_| "Error in $: Failed reading: invalid UTF-8".to_owned())?;
  let doc = json::parse(text).map_err(|e| e.to_string())?;
  json::root(&doc, |at| {
    Ok(
      at.object("ClientDataJSON")?
        .required("challenge")?
        .at()
        .text()?
        .to_owned(),
    )
  })
  .map_err(|e| e.to_string())
}
