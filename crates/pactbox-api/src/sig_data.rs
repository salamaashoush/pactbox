//! Offline signing: the signature data `pact -u` prints, signed key by key
//! (`addSigsReq`), merged from several signers (`combineSigs`), and bare
//! hash signatures (`signCmd`), as the reference's request client does it.

use std::fmt;

use pactbox_crypto::{
  PactHash, SlhDsa, decode_base16, decode_base64url, ed25519_public_key, ed25519_sign, encode_base16,
};
use zeroize::Zeroize;

use crate::SigningKey;
use crate::command::{Command, Payload, Scheme, SigSchemes, Signer, UserSig};
use crate::http::SubmitBatch;
use crate::verify::verify_user_sig;
use crate::yaml::{Emitter, Scalar, parse_yaml};
use pactbox_value::json::Json;

/// A key file as `pact -g` writes it.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyFile {
  pub public: [u8; 32],
  pub secret: [u8; 32],
}

impl fmt::Debug for KeyFile {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("KeyFile")
      .field("public", &encode_base16(&self.public))
      .finish_non_exhaustive()
  }
}

impl Drop for KeyFile {
  fn drop(&mut self) {
    self.secret.zeroize();
  }
}

impl KeyFile {
  /// Reads a key file: `public` and `secret` in hex, the public key the
  /// secret's.
  ///
  /// # Errors
  ///
  /// Malformed YAML, a missing or malformed key, or a public key that is
  /// not the secret's.
  pub fn from_yaml(text: &str) -> Result<Self, String> {
    let json = parse_yaml(text).map_err(|e| e.to_string())?;
    let key = |name: &str| -> Result<Vec<u8>, String> {
      match &json {
        Json::Object(o) => match o.get(name) {
          Some(Json::String(s)) => decode_base16(s.as_bytes()).map_err(|e| e.to_string()),
          _ => Err(format!("Error parsing {name} key")),
        },
        _ => Err(format!("Error parsing {name} key")),
      }
    };
    let public = key("public")?;
    let mut secret_vec = key("secret")?;
    let secret: [u8; 32] = secret_vec
      .as_slice()
      .try_into()
      .map_err(|_| "Invalid ED25519 Private Key".to_owned())?;
    secret_vec.zeroize();
    let derived = ed25519_public_key(&secret);
    if public != derived {
      return Err("Expected PublicKey does not match the PublicKey derived from the PrivateKey".to_owned());
    }
    Ok(Self {
      public: derived,
      secret,
    })
  }

  #[must_use]
  pub fn public_hex(&self) -> String {
    encode_base16(&self.public)
  }

  /// The hex Ed25519 signature of a command hash.
  #[must_use]
  pub fn sign(&self, hash: &PactHash) -> String {
    encode_base16(&ed25519_sign(&self.secret, hash.as_bytes()))
  }
}

/// A command's hash, each signer's key with its signature if it has one,
/// in the order of the command's signers, and the payload text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigData {
  pub hash: PactHash,
  pub sigs: Vec<(String, Option<String>)>,
  pub cmd: Option<String>,
}

impl SigData {
  /// Reads signature data. Its `sigs` mapping is taken in key order.
  ///
  /// # Errors
  ///
  /// Malformed YAML, or a field of the wrong shape.
  pub fn from_yaml(text: &str) -> Result<Self, String> {
    let json = parse_yaml(text).map_err(|e| e.to_string())?;
    let Json::Object(o) = &json else {
      return Err("SigData: expected an object".to_owned());
    };
    let hash = match o.get("hash") {
      Some(Json::String(h)) => decode_base64url(h.as_bytes())
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .map(PactHash::from_bytes)
        .ok_or_else(|| format!("SigData: invalid hash {h}"))?,
      _ => return Err("SigData: key \"hash\" not found".to_owned()),
    };
    let sigs = match o.get("sigs") {
      Some(Json::Object(sigs)) => sigs
        .iter()
        .map(|(k, v)| match v {
          Json::Null => Ok((k.clone(), None)),
          Json::String(s) => Ok((k.clone(), Some(s.clone()))),
          _ => Err(format!("SigData: invalid signature for {k}")),
        })
        .collect::<Result<_, _>>()?,
      _ => return Err("SigData: expected an object of signatures".to_owned()),
    };
    let cmd = match o.get("cmd") {
      None | Some(Json::Null) => None,
      Some(Json::String(c)) => Some(c.clone()),
      Some(_) => return Err("SigData: invalid cmd".to_owned()),
    };
    Ok(Self { hash, sigs, cmd })
  }

  /// The YAML the reference writes, keys in order.
  #[must_use]
  pub fn to_yaml(&self) -> String {
    let hash = self.hash.to_text();
    let mut e = Emitter::new();
    if let Some(cmd) = &self.cmd {
      e.entry("cmd", Scalar::Text(cmd));
    }
    e.entry("hash", Scalar::Text(&hash));
    e.mapping_entry(
      "sigs",
      self
        .sigs
        .iter()
        .map(|(k, s)| (k.as_str(), s.as_deref().map_or(Scalar::Null, Scalar::Text))),
    );
    e.finish()
  }

  /// The signature data of the payload text `cmd`: its hash, and each
  /// signer's key with no signature yet.
  ///
  /// # Errors
  ///
  /// Text that is not a payload.
  pub fn unsigned(cmd: String) -> Result<Self, String> {
    let payload = Payload::from_client_json(&cmd).map_err(|e| e.to_string())?;
    Ok(Self {
      hash: PactHash::of(cmd.as_bytes()),
      sigs: payload.signers.into_iter().map(|s| (s.pub_key, None)).collect(),
      cmd: Some(cmd),
    })
  }

  /// Places `sig`, a signature in a command's `sig` text (hex for Ed25519,
  /// unpadded base64url for SLH-DSA, the assertion's JSON for WebAuthn),
  /// for every entry of `key`, once it verifies against the payload's
  /// signer for that key.
  ///
  /// # Errors
  ///
  /// No payload, no signer with that key, or a signature that does not
  /// verify, each naming the key.
  pub fn add_signature(&mut self, key: &str, sig: &str) -> Result<(), String> {
    let cmd = self.cmd.as_ref().ok_or("signature data without its payload")?;
    let payload = Payload::from_client_json(cmd).map_err(|e| e.to_string())?;
    let signer = payload
      .signers
      .iter()
      .find(|s| s.pub_key == key)
      .ok_or_else(|| format!("{key} is not a signer of this command"))?;
    verify_user_sig(&self.hash, &UserSig::parse(sig), signer, payload.client_schemes())
      .map_err(|e| format!("{key}: {e}"))?;
    for (k, s) in &mut self.sigs {
      if k == key {
        *s = Some(sig.to_owned());
      }
    }
    Ok(())
  }

  /// Every signer has signed.
  #[must_use]
  pub fn is_signed(&self) -> bool {
    !self.is_partial()
  }

  /// The signed command, signatures in the order of the payload's
  /// signers.
  ///
  /// # Errors
  ///
  /// No payload, or a signer without a signature.
  pub fn command(&self) -> Result<Command, String> {
    let cmd = self.cmd.as_ref().ok_or("signature data without its payload")?;
    let payload = Payload::from_client_json(cmd).map_err(|e| e.to_string())?;
    let sigs = payload
      .signers
      .iter()
      .map(|s| {
        self
          .lookup(&s.pub_key)
          .map(|sig| UserSig::parse(sig))
          .ok_or_else(|| format!("{} has not signed", s.pub_key))
      })
      .collect::<Result<_, _>>()?;
    Ok(Command {
      cmd: cmd.clone(),
      hash: self.hash,
      sigs,
    })
  }

  /// Signs with `key` for every entry of its public key.
  pub fn add_sig(&mut self, key: &SigningKey) {
    let public = key.public_hex();
    let sig = key.sign(&self.hash);
    for (k, s) in &mut self.sigs {
      if *k == public {
        *s = Some(sig.clone());
      }
    }
  }

  /// The command, signatures in the order of the payload's signers, or
  /// `None` without a payload.
  fn to_command(&self) -> Option<Result<Command, String>> {
    let cmd = self.cmd.as_ref()?;
    Some(
      Payload::from_client_json(cmd)
        .map_err(|e| e.to_string())
        .map(|payload| {
          let sigs = payload
            .signers
            .iter()
            .filter_map(|s| self.lookup(&s.pub_key).cloned())
            .map(UserSig::Ed25519)
            .collect();
          Command {
            cmd: cmd.clone(),
            hash: self.hash,
            sigs,
          }
        }),
    )
  }

  fn lookup(&self, key: &str) -> Option<&String> {
    self
      .sigs
      .iter()
      .find_map(|(k, s)| if k == key { s.as_ref() } else { None })
  }

  fn is_partial(&self) -> bool {
    self.sigs.iter().any(|(_, s)| s.is_none())
  }

  /// The signatures present hold for the hash, and, with a payload, every
  /// signer of it has an entry and the hash is the payload's.
  fn verify_partial(&self) -> Result<(), String> {
    let Some(cmd) = &self.cmd else {
      for (k, sig) in &self.sigs {
        if let Some(sig) = sig {
          // With no payload to name the scheme, Ed448 and SLH-DSA signatures
          // are known by their encoded form and length.
          let (scheme, schemes) = match UserSig::parse_post_quantum(sig) {
            Some(UserSig::Ed448(_)) => (Scheme::Ed448, SigSchemes::PostQuantum),
            Some(UserSig::SlhDsa(text)) => (
              SlhDsa::ALL
                .into_iter()
                .find(|p| p.signature_text_len() == text.len())
                .map_or(Scheme::Ed25519, Scheme::SlhDsa),
              SigSchemes::PostQuantum,
            ),
            _ => (Scheme::Ed25519, SigSchemes::Pact5),
          };
          let signer = Signer {
            scheme: Some(scheme),
            pub_key: k.clone(),
            address: None,
            clist: Vec::new(),
          };
          verify_user_sig(&self.hash, &UserSig::Ed25519(sig.clone()), &signer, schemes)?;
        }
      }
      return Ok(());
    };
    let payload = Payload::from_client_json(cmd).map_err(|e| e.to_string())?;
    let schemes = payload.client_schemes();
    if payload.signers.len() != self.sigs.len() {
      return Err("Number of signers in the payload does not match number of signers in the sigData".to_owned());
    }
    for signer in &payload.signers {
      let Some((_, sig)) = self.sigs.iter().find(|(k, _)| *k == signer.pub_key) else {
        return Err(format!(
          "Signer in payload does not show up in signatures{}",
          pactbox_value::show::string(&signer.pub_key)
        ));
      };
      if let Some(sig) = sig {
        verify_user_sig(&self.hash, &UserSig::Ed25519(sig.clone()), signer, schemes)?;
      }
    }
    let computed = PactHash::of(cmd.as_bytes());
    if computed != self.hash {
      return Err(format!("Hash mismatch: received {} but computed {computed}", self.hash));
    }
    Ok(())
  }
}

/// `signCmd`: each key's signature of a hash given in base64url, as a YAML
/// mapping from public key to signature.
///
/// # Errors
///
/// A hash that is not base64url.
pub fn sign_hash(hash: &str, keys: &[KeyFile]) -> Result<String, String> {
  let bytes = decode_base64url(hash.trim().as_bytes()).map_err(|e| format!("stdin was not valid base64url: {e}"))?;
  let mut sigs: Vec<(String, String)> = keys
    .iter()
    .map(|k| {
      let sig = encode_base16(&ed25519_sign(&k.secret, &bytes));
      (k.public_hex(), sig)
    })
    .collect();
  // A key signs a hash the same way each time, so which of two entries
  // for one key survives does not matter.
  sigs.sort_by(|a, b| a.0.cmp(&b.0));
  sigs.dedup_by(|a, b| a.0 == b.0);
  let mut e = Emitter::new();
  for (k, s) in &sigs {
    e.entry(k, Scalar::Text(s));
  }
  Ok(e.finish())
}

/// `addSigsReq`: signs with each key in turn, then writes the command
/// (bare with `local`, else as a `/send` body) once every signer has
/// signed, or the signature data while some have not.
///
/// # Errors
///
/// The reference's `Command verification failed!` report.
pub fn add_sigs(mut sig_data: SigData, keys: &[SigningKey], local: bool) -> Result<String, String> {
  for key in keys {
    sig_data.add_sig(key);
  }
  if sig_data.is_partial() {
    sig_data
      .verify_partial()
      .map_err(|e| format!("Command verification failed!\n{e}\n"))?;
    return Ok(sig_data.to_yaml());
  }
  command_if_done(&sig_data, local)
}

/// `combineSigs`: merges the signatures of several copies of one command's
/// signature data, signer by signer, then writes as [`add_sigs`] does.
///
/// # Errors
///
/// No data, copies whose signers differ, no hash or payload among them, or
/// a command that fails verification.
pub fn combine_sigs(datas: &[SigData], local: bool) -> Result<String, String> {
  let Some(first) = datas.first() else {
    return Err("Nothing to combine".to_owned());
  };
  let hash = datas
    .iter()
    .map(|d| d.hash)
    .min_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
  let cmd = datas.iter().filter_map(|d| d.cmd.clone()).min();
  let (Some(hash), Some(cmd)) = (hash, cmd) else {
    return Err("SigData files must contain exactly one unique hash and command.  Aborting...".to_owned());
  };
  let mut sigs = first.sigs.clone();
  for d in &datas[1..] {
    if d.sigs.len() != sigs.len() {
      return Err("Sig lists have different lengths".to_owned());
    }
    for ((k, s), (k2, s2)) in sigs.iter_mut().zip(&d.sigs) {
      if k != k2 {
        return Err(format!(
          "Sig mismatch:\n{}\n{}\nAll signatures must be in the same order\n",
          pactbox_value::show::string(k),
          pactbox_value::show::string(k2)
        ));
      }
      if s.is_none() {
        s.clone_from(s2);
      }
    }
  }
  command_if_done(
    &SigData {
      hash,
      sigs,
      cmd: Some(cmd),
    },
    local,
  )
}

/// `returnCommandIfDone`.
fn command_if_done(sig_data: &SigData, local: bool) -> Result<String, String> {
  match sig_data.to_command() {
    None | Some(Err(_)) => Ok(sig_data.to_yaml()),
    Some(Ok(cmd)) => {
      let schemes = Payload::from_client_json(&cmd.cmd).map_or(SigSchemes::Pact5, |p| p.client_schemes());
      cmd
        .verify_with(schemes)
        .map_err(|e| format!("Command verification failed!\n{e}\n"))?;
      Ok(if local {
        cmd.to_json()
      } else {
        SubmitBatch { cmds: vec![cmd] }.to_json()
      })
    },
  }
}
