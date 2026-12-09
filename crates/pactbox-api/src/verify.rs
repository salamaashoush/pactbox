//! Checking a command before it runs: the payload decodes and its code
//! parses, the hash is the payload's, and each signer's signature holds.

use std::fmt;

use pactbox_crypto::{
  PactHash, WebAuthnSignature, decode_base16, decode_base64url, encode_base16, verify_chainweb_slh_dsa, verify_ed448,
  verify_ed25519, verify_webauthn,
};
use pactbox_syntax::{Entry, Parse, parse};

use crate::command::{Command, PactRpc, Payload, Scheme, SigSchemes, Signer, UserSig};
use crate::json::{self, DecodeError, ObjectWriter, string};
use pactbox_value::show;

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
  /// The reference's `verifyCommand`, with Pact 5.4.1's signature
  /// schemes.
  ///
  /// # Errors
  ///
  /// The first check that fails, in the reference's order: payload, code,
  /// hash, signature count, signatures.
  pub fn verify(&self) -> Result<VerifiedCommand, CommandError> {
    self.verify_with(SigSchemes::Pact5)
  }

  /// [`Self::verify`] with the signature schemes `schemes` admits.
  ///
  /// # Errors
  ///
  /// As [`Self::verify`].
  pub fn verify_with(&self, schemes: SigSchemes) -> Result<VerifiedCommand, CommandError> {
    let payload = Payload::from_json_with(&self.cmd, schemes).map_err(CommandError::Payload)?;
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
        verify_user_sig(&self.hash, sig, signer, schemes)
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
/// `hash`, with its error text otherwise. Under
/// [`SigSchemes::PostQuantum`] it is pact-5's post-quantum branch's, which
/// reads the signature by its form and decodes the signer's key as hex
/// before anything else.
///
/// # Errors
///
/// The reference's message for the first check that fails.
pub fn verify_user_sig(hash: &PactHash, sig: &UserSig, signer: &Signer, schemes: SigSchemes) -> Result<(), String> {
  let scheme = signer.scheme.unwrap_or(Scheme::Ed25519);
  let reread;
  let sig = match schemes {
    SigSchemes::Pact5 | SigSchemes::Pact4 => sig,
    SigSchemes::PostQuantum => {
      reread = sig
        .reread_post_quantum()
        .ok_or_else(|| "Invalid Signature".to_owned())?;
      let hex = match scheme {
        Scheme::WebAuthn => signer.pub_key.strip_prefix("WEBAUTHN-").unwrap_or(&signer.pub_key),
        _ => &signer.pub_key,
      };
      decode_base16(hex.as_bytes()).map_err(|e| e.to_string())?;
      &reread
    },
  };
  match (sig, scheme) {
    (UserSig::Ed25519(sig), Scheme::Ed25519) => {
      if signer.address.as_ref().is_some_and(|a| *a != signer.pub_key) {
        return Err("address does not match pubkey".to_owned());
      }
      let key = eddsa_part::<32>(&signer.pub_key, "ed25519", "ED25519", "pubkey", "Public Key")?;
      let sig = eddsa_part::<64>(sig, "ed25519", "ED25519", "signature", "Signature")?;
      if verify_ed25519(&key, hash.as_bytes(), &sig) {
        Ok(())
      } else {
        Err("invalid ed25519 signature".to_owned())
      }
    },
    (UserSig::Ed448(sig), Scheme::Ed448) => {
      let key = eddsa_part::<57>(&signer.pub_key, "ed448", "ED448", "pubkey", "Public Key")?;
      let sig = eddsa_part::<114>(sig, "ed448", "ED448", "signature", "Signature")?;
      if verify_ed448(&key, hash.as_bytes(), &sig) {
        Ok(())
      } else {
        Err("Invalid ED448 Signature".to_owned())
      }
    },
    (UserSig::SlhDsa(sig), Scheme::SlhDsa(params)) => {
      let key = decode_base16(signer.pub_key.as_bytes()).map_err(|e| e.to_string())?;
      let sig = decode_base64url(sig.as_bytes()).map_err(|e| e.to_string())?;
      verify_chainweb_slh_dsa(params, &key, hash.as_bytes(), &sig).map_err(|e| e.to_string())
    },
    (UserSig::WebAuthn(sig), Scheme::WebAuthn) => {
      let hex = signer.pub_key.strip_prefix("WEBAUTHN-").unwrap_or(&signer.pub_key);
      let bytes = decode_base16(hex.as_bytes()).map_err(|e| format!("failed to parse webauthn pubkey: {e}"))?;
      let key = pactbox_crypto::parse_webauthn_public_key(&bytes).ok_or_else(|| {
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
        .map_or_else(|| "Nothing".to_owned(), |s| format!("Just {}", s.haskell_name())),
      match sig {
        UserSig::Ed25519(_) => "ED25519",
        UserSig::Ed448(_) => "ED448",
        UserSig::SlhDsa(_) => "SLH-DSA",
        UserSig::WebAuthn(_) => "WebAuthn",
      }
    )),
  }
}

/// A hex key or signature of exactly `N` bytes for Ed25519 or Ed448.
fn eddsa_part<const N: usize>(hex: &str, lower: &str, upper: &str, what: &str, title: &str) -> Result<[u8; N], String> {
  let bytes = decode_base16(hex.as_bytes()).map_err(|e| format!("failed to parse {lower} {what}: {e}"))?;
  <[u8; N]>::try_from(bytes.as_slice()).map_err(|_| {
    format!(
      "failed to parse {lower} {what}: Invalid {upper} {title}: {}",
      show::string(&encode_base16(&bytes))
    )
  })
}

/// The `challenge` of WebAuthn client data, read as the reference's
/// `ClientDataJSON` decoder reads it.
fn challenge(client_data: &[u8]) -> Result<String, String> {
  json::decode(client_data, |at| {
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
