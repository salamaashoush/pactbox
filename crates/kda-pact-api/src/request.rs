//! Building commands from the reference's request YAML (`pact -a` and
//! `pact -u`).

use std::fmt;
use std::path::{Path, PathBuf};

use kda_pact_crypto::{
  PactHash, WebAuthnPublicKey, decode_base16, ed25519_public_key, ed25519_sign, encode_base16,
  encode_webauthn_ed25519_key, parse_webauthn_public_key, sign_webauthn_ed25519,
};
use kda_pact_num::{Decimal, Integer};
use kda_pact_syntax::{Entry, parse};
use kda_pact_value::json::Json;
use kda_pact_value::names::DefPactId;
use kda_pact_value::{PactValue, Time};

use crate::command::{
  Command, ContMsg, ExecMsg, PactRpc, Payload, PublicMeta, Scheme, SigCapability, SigSchemes, Signer, UserSig,
  Verifier, WebAuthnSig, decode_hash, decode_scheme, parsed_integer,
};
use crate::json::{self, At, DecodeError, Decoded, fail};
use crate::yaml::{Emitter, Scalar, YamlError, parse_yaml};
use kda_pact_value::show;

/// A request YAML file's fields.
#[derive(Clone, Debug, Default)]
pub struct ApiRequest {
  pub kind: Option<String>,
  pub pact_tx_hash: Option<PactHash>,
  pub step: Option<i64>,
  pub rollback: Option<bool>,
  /// Message data as written; it reads as a Pact value.
  pub data: Option<Json>,
  pub proof: Option<String>,
  pub data_file: Option<String>,
  pub code: Option<String>,
  pub code_file: Option<String>,
  pub key_pairs: Option<Vec<ApiKeyPair>>,
  pub signers: Option<Vec<ApiSigner>>,
  pub verifiers: Option<Vec<Verifier>>,
  pub nonce: Option<String>,
  pub public_meta: Option<ApiPublicMeta>,
  pub network_id: Option<String>,
}

/// A key pair to sign with, keys as raw bytes.
#[derive(Clone, Debug)]
pub struct ApiKeyPair {
  pub secret: Vec<u8>,
  pub public: Option<Vec<u8>>,
  pub address: Option<String>,
  pub scheme: Option<Scheme>,
  pub caps: Option<Vec<SigCapability>>,
}

/// A signer of an unsigned command.
#[derive(Clone, Debug)]
pub struct ApiSigner {
  pub public: String,
  pub address: Option<String>,
  pub scheme: Option<Scheme>,
  pub caps: Option<Vec<SigCapability>>,
}

#[derive(Clone, Debug, Default)]
pub struct ApiPublicMeta {
  pub chain_id: Option<String>,
  pub sender: Option<String>,
  pub gas_limit: Option<u64>,
  pub gas_price: Option<Decimal>,
  pub ttl: Option<Integer>,
  pub creation_time: Option<Integer>,
}

/// Why a request could not be turned into a command.
#[derive(Debug)]
pub enum RequestError {
  /// A failure the reference reports through its request-format help text;
  /// this is the text after `Error message: `.
  Request(String),
  /// A code or data file could not be read.
  Io { path: PathBuf, error: std::io::Error },
  /// A WebAuthn key pair whose public key is an ECDSA key: the reference
  /// reads every 32-byte secret as an Ed25519 key, so its mock
  /// authenticator cannot sign with one. Reported after every key pair has
  /// been read.
  WebAuthnSigning,
}

/// The help text the reference prints around a request failure.
const HELP: &str = concat!(
  "Failure reading request yaml. Valid fields are: \n",
  "Common fields:\n",
  "  type: 'exec' or 'cont', indicating Exec or Cont message type\n",
  "  data|dataFile: (optional) JSON transaction data, as yaml (data) or a yaml file (dataFile)\n",
  "  keyPairs: list of key pairs for signing (use pact -g to generate): [\n",
  "    public: base 16 public key\n",
  "    secret: base 16 secret key\n",
  "    address: (required for ETH) base 16 address\n",
  "    scheme: optional, 'ETH' or 'ED25519', default ED25519\n",
  "    caps: capability list as strings, in form \"[(module.CAP param1 param2)]\"\n",
  "    ] \n",
  "  nonce: (optional) request nonce, defaults to current time\n",
  "  publicMeta: (optional) data for public-chain execution: [\n",
  "    chainId: chain or shard identifier\n",
  "    sender: gas-paying sender account\n",
  "    gasLimit: integer gas max limit\n",
  "    gasPrice: decimal gas unit price\n",
  "    ttl: TTL value in seconds\n",
  "    creationTime: epoch time integer value in seconds\n",
  "Exec-only fields:\n",
  "  code|codeFile: [exec only] Pact code, as a string (code) or file path (codeFile)\n",
  "Cont-only fields:\n",
  "  pactTxHash: pact ID to continue\n",
  "  step: step index to continue\n",
  "  rollback: rollback/cancel flag\n",
  "  proof: platform-specific continuation proof data\n",
  "Error message: ",
);

/// The reference's `userError` text: the help, then the message.
impl fmt::Display for RequestError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Request(m) => write!(f, "{HELP}{m}"),
      Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
      Self::WebAuthnSigning => {
        f.write_str("Failed to sign with mock WebAuthn keypair: invalid pubkey/privkey pair or invalid key type")
      },
    }
  }
}

impl std::error::Error for RequestError {}

/// Where a request's `codeFile` and `dataFile` are read from: a directory,
/// or files held in memory.
pub trait RequestFiles {
  /// The bytes of the file `name`, a path relative to the request.
  ///
  /// # Errors
  ///
  /// A file that cannot be read.
  fn read(&self, name: &str) -> Result<Vec<u8>, RequestError>;
}

impl RequestFiles for Path {
  fn read(&self, name: &str) -> Result<Vec<u8>, RequestError> {
    let path = self.join(name);
    std::fs::read(&path).map_err(|error| RequestError::Io { path, error })
  }
}

impl RequestFiles for PathBuf {
  fn read(&self, name: &str) -> Result<Vec<u8>, RequestError> {
    self.as_path().read(name)
  }
}

fn die<T>(message: impl Into<String>) -> Result<T, RequestError> {
  Err(RequestError::Request(message.into()))
}

impl From<YamlError> for RequestError {
  fn from(e: YamlError) -> Self {
    Self::Request(e.to_string())
  }
}

impl From<DecodeError> for RequestError {
  fn from(e: DecodeError) -> Self {
    Self::Request(format!("AesonException {}", show::string(&e.to_string())))
  }
}

fn opt<T>(o: &json::Obj<'_>, key: &str, decode: impl FnOnce(At<'_>) -> Decoded<T>) -> Decoded<Option<T>> {
  o.optional(key).map(|m| decode(m.at())).transpose()
}

fn owned(at: At<'_>) -> Decoded<String> {
  at.text().map(str::to_owned)
}

/// `parseB16Text`.
fn base16(at: At<'_>, name: &str) -> Decoded<Vec<u8>> {
  let text = at.text_named(name)?;
  decode_base16(text.as_bytes()).or_else(|_| fail(at.path, format!("Base16 decode failed: {}", show::string(text))))
}

impl ApiRequest {
  /// Reads a request YAML file's text.
  ///
  /// # Errors
  ///
  /// Malformed YAML, or the first field that fails to decode.
  pub fn from_yaml(text: &str) -> Result<Self, RequestError> {
    Ok(json::root(&parse_yaml(text)?, Self::decode)?)
  }

  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("ApiReq")?;
    let public_meta = opt(&o, "publicMeta", ApiPublicMeta::decode)?;
    let proof = opt(&o, "proof", |a| a.text_named("ByteString").map(str::to_owned))?;
    let data = opt(&o, "data", |a| json::pact_value(a).map(|_| a.json.clone()))?;
    let network_id = opt(&o, "networkId", owned)?;
    let rollback = opt(&o, "rollback", json::boolean)?;
    let signers = opt(&o, "signers", |a| a.list(ApiSigner::decode))?;
    let verifiers = opt(&o, "verifiers", |a| a.list(Verifier::decode))?;
    let step = opt(&o, "step", json::int)?;
    let code = opt(&o, "code", owned)?;
    let pact_tx_hash = opt(&o, "pactTxHash", decode_hash)?;
    let kind = opt(&o, "type", owned)?;
    let code_file = opt(&o, "codeFile", |a| a.text_named("String").map(str::to_owned))?;
    let key_pairs = opt(&o, "keyPairs", |a| a.list(ApiKeyPair::decode))?;
    let data_file = opt(&o, "dataFile", |a| a.text_named("String").map(str::to_owned))?;
    let nonce = opt(&o, "nonce", owned)?;
    Ok(Self {
      kind,
      pact_tx_hash,
      step,
      rollback,
      data,
      proof,
      data_file,
      code,
      code_file,
      key_pairs,
      signers,
      verifiers,
      nonce,
      public_meta,
      network_id,
    })
  }

  /// The signed command `pact -a` prints: as a `/send` body
  /// (`{"cmds":[...]}`, see [`crate::SubmitBatch`]) or, with `-l`, bare.
  /// Files are read from `files`, usually the request file's directory;
  /// `now` supplies the default nonce and creation time.
  ///
  /// # Errors
  ///
  /// The reference's request failure, or an unreadable file.
  pub fn signed_command<F: RequestFiles + ?Sized>(&self, files: &F, now: Time) -> Result<Command, RequestError> {
    let (payload, keys) = self.payload(files, now, false)?;
    Ok(sign(payload.to_json(), &keys))
  }

  /// The signed command Pact 4's `pact -a` built, with which Chainweb's
  /// `ea` tool builds genesis transactions: as
  /// [`ApiRequest::signed_command`], but the message data is the request's
  /// JSON with every object's keys in the legacy hash-map order, where
  /// Pact 5 reads it as a Pact value (whose keysets sort their keys).
  ///
  /// # Errors
  ///
  /// As [`ApiRequest::signed_command`].
  pub fn legacy_signed_command<F: RequestFiles + ?Sized>(&self, files: &F, now: Time) -> Result<Command, RequestError> {
    let (payload, keys) = self.payload(files, now, false)?;
    let mut data = String::new();
    match self.data_json(files)? {
      Some(json) => json::write_legacy_json(&mut data, &json),
      None => data.push_str("null"),
    }
    Ok(sign(payload.json_with_data(Some(&data)), &keys))
  }

  /// The YAML `pact -u` prints for offline signing: the payload, its hash,
  /// and each signer's key mapped to `null`.
  ///
  /// # Errors
  ///
  /// The reference's request failure, a payload whose code does not parse,
  /// or an unreadable file.
  pub fn unsigned_sig_data<F: RequestFiles + ?Sized>(&self, files: &F, now: Time) -> Result<String, RequestError> {
    let (payload, _) = self.payload(files, now, true)?;
    if let PactRpc::Exec(e) = &payload.rpc {
      let parsed = parse(&e.code, Entry::Program);
      if let Some(err) = parsed.consensus_error() {
        return die(format!(
          "Error decoding command: Error decoding payload: {}",
          err.repl_message(&e.code, &parsed.tokens)
        ));
      }
    }
    let cmd = payload.to_json();
    let hash = PactHash::of(cmd.as_bytes()).to_text();
    let mut keys: Vec<&str> = payload.signers.iter().map(|s| s.pub_key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut e = Emitter::new();
    e.entry("cmd", Scalar::Text(&cmd));
    e.entry("hash", Scalar::Text(&hash));
    e.mapping_entry("sigs", keys.into_iter().map(|k| (k, Scalar::Null)));
    Ok(e.finish())
  }

  /// The payload, and the secret keys that sign it in signer order.
  fn payload<F: RequestFiles + ?Sized>(
    &self,
    files: &F,
    now: Time,
    unsigned: bool,
  ) -> Result<(Payload, Vec<RequestKey>), RequestError> {
    match self.kind.as_deref() {
      None | Some("exec") => self.exec(files, now, unsigned),
      Some("cont") => self.cont(files, now, unsigned),
      Some(_) => die("Expected a valid message type: either 'exec' or 'cont'"),
    }
  }

  fn exec<F: RequestFiles + ?Sized>(
    &self,
    files: &F,
    now: Time,
    unsigned: bool,
  ) -> Result<(Payload, Vec<RequestKey>), RequestError> {
    let code = match (&self.code_file, &self.code) {
      (None, Some(c)) => c.clone(),
      (Some(f), None) => String::from_utf8_lossy(&files.read(f)?).into_owned(),
      _ => return die("Expected either a 'code' or 'codeFile' entry"),
    };
    let data = self.data(files)?;
    let meta = self.public_meta(now);
    let (signers, keys) = self.signers(unsigned)?;
    let nonce = self.nonce.clone().unwrap_or_else(|| show::time(now));
    Ok((
      self.assemble(PactRpc::Exec(ExecMsg { code, data }), nonce, meta, signers),
      keys,
    ))
  }

  fn cont<F: RequestFiles + ?Sized>(
    &self,
    files: &F,
    now: Time,
    unsigned: bool,
  ) -> Result<(Payload, Vec<RequestKey>), RequestError> {
    let Some(pact_id) = self.pact_tx_hash else {
      return die("Expected a 'pactTxHash' entry");
    };
    let Some(step) = self.step else {
      return die("Expected a 'step' entry");
    };
    let Some(rollback) = self.rollback else {
      return die("Expected a 'rollback' entry");
    };
    let data = self.data(files)?;
    let meta = self.public_meta(now);
    let (signers, keys) = self.signers(unsigned)?;
    let nonce = self.nonce.clone().unwrap_or_else(|| show::time(now));
    // The reference's unsigned continuation shows the nonce, quoting it.
    let nonce = if unsigned { show::string(&nonce) } else { nonce };
    let msg = ContMsg {
      pact_id: DefPactId(pact_id.to_text().into()),
      step,
      rollback,
      data,
      proof: self.proof.clone(),
    };
    Ok((self.assemble(PactRpc::Continuation(msg), nonce, meta, signers), keys))
  }

  fn assemble(&self, rpc: PactRpc, nonce: String, meta: PublicMeta, signers: Vec<Signer>) -> Payload {
    Payload {
      rpc,
      nonce,
      meta,
      signers,
      verifiers: self.verifiers.clone().filter(|v| !v.is_empty()),
      network_id: self.network_id.clone(),
    }
  }

  /// `data`, or `dataFile` read as JSON, as a Pact value; unit without
  /// either.
  fn data<F: RequestFiles + ?Sized>(&self, files: &F) -> Result<PactValue, RequestError> {
    match self.data_json(files)? {
      Some(j) => Ok(json::root(&j, json::pact_value)?),
      None => Ok(PactValue::Unit),
    }
  }

  /// `data`, or `dataFile` read as JSON, either checked to read as a Pact
  /// value.
  fn data_json<F: RequestFiles + ?Sized>(&self, files: &F) -> Result<Option<Json>, RequestError> {
    match (&self.data_file, &self.data) {
      (None, Some(j)) => Ok(Some(j.clone())),
      (Some(f), None) => {
        let bytes = files.read(f)?;
        json::decode(&bytes, |at| json::pact_value(at).map(|_| at.json.clone()))
          .map(Some)
          .or_else(|e| die(format!("Data file load failed: {}", show::string(&e.to_string()))))
      },
      (None, None) => Ok(None),
      (Some(_), Some(_)) => die("Expected either a 'data' or 'dataFile' entry, or neither"),
    }
  }

  /// No `publicMeta` gives all-zero metadata; a `publicMeta` block fills
  /// what it leaves out with a TTL of 1800 and the current time.
  fn public_meta(&self, now: Time) -> PublicMeta {
    let Some(m) = &self.public_meta else {
      return PublicMeta::default();
    };
    PublicMeta {
      chain_id: m.chain_id.clone().unwrap_or_default(),
      sender: m.sender.clone().unwrap_or_default(),
      gas_limit: m.gas_limit.unwrap_or(0),
      gas_price: m
        .gas_price
        .clone()
        .unwrap_or_else(|| Decimal::from_integer(Integer::ZERO)),
      ttl: m.ttl.clone().unwrap_or_else(|| Integer::from(1800)),
      creation_time: m
        .creation_time
        .clone()
        .unwrap_or_else(|| Integer::from(now.posix_micros().div_euclid(1_000_000))),
    }
  }

  fn signers(&self, unsigned: bool) -> Result<(Vec<Signer>, Vec<RequestKey>), RequestError> {
    match (&self.signers, &self.key_pairs, unsigned) {
      (None, Some(kps), false) => {
        let mut signers = Vec::new();
        let mut keys = Vec::new();
        let mut unsignable = false;
        for kp in kps {
          match kp.import() {
            Ok((signer, key)) => {
              signers.push(signer);
              keys.push(key);
            },
            // The reference reads every key pair before it signs with any,
            // and nothing between the two can fail.
            Err(RequestError::WebAuthnSigning) => unsignable = true,
            Err(e) => return Err(e),
          }
        }
        if unsignable {
          return Err(RequestError::WebAuthnSigning);
        }
        Ok((signers, keys))
      },
      (None, None, false) => Ok((Vec::new(), Vec::new())),
      (Some(_), _, false) => die("'signers' invalid in command request"),
      (Some(ss), None, true) => Ok((
        ss.iter()
          .map(|s| Signer {
            scheme: s.scheme,
            pub_key: s.public.clone(),
            address: s.address.clone(),
            clist: s.caps.clone().unwrap_or_default(),
          })
          .collect(),
        Vec::new(),
      )),
      (None, None, true) => die("'signers' required for unsigned request"),
      (_, Some(_), true) => die("'keyPairs' invalid in unsigned request"),
    }
  }
}

/// A key a request's `keyPairs` sign with.
enum RequestKey {
  Ed25519([u8; 32]),
  /// A WebAuthn Ed25519 key, signed with as the reference's mock
  /// authenticator signs, with no authenticator data.
  WebAuthn([u8; 32]),
}

/// A command for the payload text `cmd`, signed by each key in turn.
fn sign(cmd: String, keys: &[RequestKey]) -> Command {
  let hash = PactHash::of(cmd.as_bytes());
  let sigs = keys
    .iter()
    .map(|key| match key {
      RequestKey::Ed25519(secret) => UserSig::Ed25519(encode_base16(&ed25519_sign(secret, hash.as_bytes()))),
      RequestKey::WebAuthn(secret) => {
        let a = sign_webauthn_ed25519(secret, &[], &hash);
        UserSig::WebAuthn(WebAuthnSig {
          client_data_json: a.client_data_json,
          authenticator_data: a.authenticator_data,
          signature: a.signature,
        })
      },
    })
    .collect();
  Command { cmd, hash, sigs }
}

impl ApiKeyPair {
  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("ApiKeyPair")?;
    let secret = base16(o.required("secret")?.at(), "PrivateKeyBS")?;
    let public = opt(&o, "public", |a| base16(a, "PublicKeyBS"))?;
    let address = opt(&o, "address", owned)?;
    let scheme = opt(&o, "scheme", |a| decode_scheme(a, SigSchemes::Pact5))?;
    let caps = opt(&o, "caps", |a| a.list(SigCapability::decode))?;
    Ok(Self {
      secret,
      public,
      address,
      scheme,
      caps,
    })
  }

  /// The signer this key pair produces and the key it signs with, with
  /// the reference's checks of the supplied public key and address.
  fn import(&self) -> Result<(Signer, RequestKey), RequestError> {
    if self.scheme == Some(Scheme::WebAuthn) {
      return self.import_webauthn();
    }
    let address = match &self.address {
      Some(a) => {
        Some(decode_base16(a.as_bytes()).or_else(|_| die(format!("Base16 decode failed: {}", show::string(a))))?)
      },
      None => None,
    };
    let Ok(secret) = <[u8; 32]>::try_from(self.secret.as_slice()) else {
      return die(format!(
        "Invalid ED25519 Private Key: {}",
        show::string(&encode_base16(&self.secret))
      ));
    };
    let derived = ed25519_public_key(&secret);
    if let Some(public) = &self.public {
      let Ok(public) = <[u8; 32]>::try_from(public.as_slice()) else {
        return die(format!(
          "Invalid ED25519 Public Key: {}",
          show::string(&encode_base16(public))
        ));
      };
      if public != derived {
        return die(format!(
          "Expected PublicKey {} but received {}",
          show::string(&encode_base16(&public)),
          show::string(&encode_base16(&derived))
        ));
      }
    }
    if let Some(address) = address
      && address != derived
    {
      return die(format!(
        "Address provided {} does not match actual Address {}",
        show::string(&encode_base16(&address)),
        show::string(&encode_base16(&derived))
      ));
    }
    let signer = Signer {
      scheme: None,
      pub_key: encode_base16(&derived),
      address: None,
      clist: self.caps.clone().unwrap_or_default(),
    };
    Ok((signer, RequestKey::Ed25519(secret)))
  }

  /// A WebAuthn key pair: a COSE public key, required and unchecked
  /// against the secret, and no address. The signer carries the key
  /// re-encoded, without the `WEBAUTHN-` prefix; the signature is the
  /// secret's own, so a public key that is not the secret's yields a
  /// command that does not verify.
  fn import_webauthn(&self) -> Result<(Signer, RequestKey), RequestError> {
    let (Some(public), None) = (&self.public, &self.address) else {
      return die("Attempted to mix Ed25519 and WebAuthn keys.");
    };
    let Some(public) = parse_webauthn_public_key(public) else {
      return die("WebAuthn public key parsing: not a COSE EdDSA or ES256 key");
    };
    let Ok(secret) = <[u8; 32]>::try_from(self.secret.as_slice()) else {
      return die("Could not parse WebAuthn private key");
    };
    let WebAuthnPublicKey::Ed25519(public) = public else {
      return Err(RequestError::WebAuthnSigning);
    };
    let signer = Signer {
      scheme: Some(Scheme::WebAuthn),
      pub_key: encode_base16(&encode_webauthn_ed25519_key(&public)),
      address: None,
      clist: self.caps.clone().unwrap_or_default(),
    };
    Ok((signer, RequestKey::WebAuthn(secret)))
  }
}

impl ApiSigner {
  /// A signer with no key to sign with names any scheme a command may, an
  /// SLH-DSA one included: a node, not the request, refuses a scheme its
  /// network does not allow.
  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("ApiSigner")?;
    let public = o.required("public")?.at().text()?.to_owned();
    let address = opt(&o, "address", owned)?;
    let scheme = opt(&o, "scheme", |a| decode_scheme(a, SigSchemes::PostQuantum))?;
    let caps = opt(&o, "caps", |a| a.list(SigCapability::decode))?;
    Ok(Self {
      public,
      address,
      scheme,
      caps,
    })
  }
}

impl ApiPublicMeta {
  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("ApiPublicMeta")?;
    let chain_id = opt(&o, "chainId", |a| a.text_named("ChainId").map(str::to_owned))?;
    let sender = opt(&o, "sender", owned)?;
    let gas_limit = opt(&o, "gasLimit", |a| {
      parsed_integer(a).map(|i| crate::command::saturate(&i))
    })?;
    let gas_price = opt(&o, "gasPrice", crate::command::gas_price)?;
    let ttl = opt(&o, "ttl", parsed_integer)?;
    let creation_time = opt(&o, "creationTime", parsed_integer)?;
    Ok(Self {
      chain_id,
      sender,
      gas_limit,
      gas_price,
      ttl,
      creation_time,
    })
  }
}
