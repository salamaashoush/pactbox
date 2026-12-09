//! Commands and their payloads, in the reference's JSON: field names and
//! order, optional fields, number formats, and decoding that ignores
//! unknown fields and reports aeson's errors.

use pactbox_crypto::{
  PactHash, SlhDsa, decode_base16, decode_base64url, ed448_keyset_key_hex, is_ed448_public_key_format,
  is_slh_dsa_key_format,
};
use pactbox_num::{Decimal, Integer, NumLiteral, parse_num_literal};
use pactbox_value::json::{Json, decimal_from_number, integer_from_number};
use pactbox_value::names::{DefPactId, QualifiedName};
use pactbox_value::principal::Principal;
use pactbox_value::{PactValue, show};

use crate::json::{self, At, DecodeError, Decoded, ObjectWriter, array, fail, string};

/// A signed command: the payload's JSON text exactly as hashed and signed,
/// its hash, and one signature per signer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
  pub cmd: String,
  pub hash: PactHash,
  pub sigs: Vec<UserSig>,
}

/// A signature as it travels in a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserSig {
  /// Lower-case hex of the 64-byte signature. Pact 5.4.1's request API
  /// reads any `sig` text that is not a WebAuthn assertion as one.
  Ed25519(String),
  /// Lower-case hex of the 114-byte Ed448 signature (228 hex digits).
  Ed448(String),
  /// Unpadded base64url of an SLH-DSA signature.
  SlhDsa(String),
  WebAuthn(WebAuthnSig),
}

/// The request API a command's JSON is read with, which decides the
/// signature schemes it may use and how its signatures read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SigSchemes {
  /// Pact 5.4.1's: ED25519 and WebAuthn.
  #[default]
  Pact5,
  /// chainweb-node 3.2.1's, whose `/send` and `/local` read a payload with
  /// Pact 4's decoder: the same schemes, another scheme refused with Pact
  /// 4's text.
  Pact4,
  /// pact-5's post-quantum branch's: the SLH-DSA schemes too, and each
  /// signature read by its form.
  PostQuantum,
}

/// A WebAuthn assertion: `clientDataJSON` in base64url, the other two in
/// padded standard base64.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAuthnSig {
  pub client_data_json: String,
  pub authenticator_data: String,
  pub signature: String,
}

/// What a command asks for, with its signers, gas and chain metadata.
#[derive(Clone, Debug)]
pub struct Payload {
  pub rpc: PactRpc,
  pub nonce: String,
  pub meta: PublicMeta,
  pub signers: Vec<Signer>,
  /// `None` and an empty list differ on the wire: `None` omits the field.
  pub verifiers: Option<Vec<Verifier>>,
  pub network_id: Option<String>,
}

#[derive(Clone, Debug)]
pub enum PactRpc {
  Exec(ExecMsg),
  Continuation(ContMsg),
}

#[derive(Clone, Debug)]
pub struct ExecMsg {
  pub code: String,
  pub data: PactValue,
}

#[derive(Clone, Debug)]
pub struct ContMsg {
  pub pact_id: DefPactId,
  pub step: i64,
  pub rollback: bool,
  pub data: PactValue,
  /// The SPV proof text of a cross-chain continuation.
  pub proof: Option<String>,
}

/// Chainweb's public metadata. The gas limit saturates to 64 bits when
/// decoded; TTL and creation time keep any integer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicMeta {
  pub chain_id: String,
  pub sender: String,
  pub gas_limit: u64,
  pub gas_price: Decimal,
  pub ttl: Integer,
  pub creation_time: Integer,
}

impl Default for PublicMeta {
  fn default() -> Self {
    Self {
      chain_id: String::new(),
      sender: String::new(),
      gas_limit: 0,
      gas_price: Decimal::from_integer(Integer::ZERO),
      ttl: Integer::ZERO,
      creation_time: Integer::ZERO,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
  Ed25519,
  Ed448,
  WebAuthn,
  SlhDsa(SlhDsa),
}

impl Scheme {
  /// The name a command's JSON gives the scheme.
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Ed25519 => "ED25519",
      Self::Ed448 => "ED448",
      Self::WebAuthn => "WebAuthn",
      Self::SlhDsa(p) => p.name(),
    }
  }

  /// The reference's constructor name, which its error texts show.
  #[must_use]
  pub fn haskell_name(self) -> &'static str {
    match self {
      Self::Ed25519 => "ED25519",
      Self::Ed448 => "ED448",
      Self::WebAuthn => "WebAuthn",
      Self::SlhDsa(SlhDsa::Sha128s) => "SlhDsaSha128s",
      Self::SlhDsa(SlhDsa::Sha192s) => "SlhDsaSha192s",
      Self::SlhDsa(SlhDsa::Sha256s) => "SlhDsaSha256s",
    }
  }

  /// The scheme named `name`, among those `schemes` admits.
  #[must_use]
  pub fn from_name(name: &str, schemes: SigSchemes) -> Option<Self> {
    match name {
      "ED25519" => Some(Self::Ed25519),
      "WebAuthn" => Some(Self::WebAuthn),
      "ED448" if schemes == SigSchemes::PostQuantum => Some(Self::Ed448),
      _ if schemes == SigSchemes::PostQuantum => SlhDsa::from_name(name).map(Self::SlhDsa),
      _ => None,
    }
  }
}

/// A key that signs the command, optionally scoped to capabilities.
#[derive(Clone, Debug)]
pub struct Signer {
  /// Absent means ED25519.
  pub scheme: Option<Scheme>,
  pub pub_key: String,
  pub address: Option<String>,
  pub clist: Vec<SigCapability>,
}

impl Signer {
  /// The signer of `key`: an SLH-DSA key is `q` and hex
  /// (`is_slh_dsa_key_format`), an Ed448 key is 114 lowercase hex digits
  /// (`is_ed448_public_key_format`), and any other key is an Ed25519 one,
  /// naming no scheme as wallets write it.
  #[must_use]
  pub fn for_keyset_key(key: &str, clist: Vec<SigCapability>) -> Self {
    let slh_dsa = key
      .strip_prefix('q')
      .filter(|_| is_slh_dsa_key_format(key))
      .and_then(|hex| SlhDsa::for_public_key_len(hex.len() / 2).map(|p| (p, hex)));
    let (scheme, pub_key) = match slh_dsa {
      Some((params, hex)) => (Some(Scheme::SlhDsa(params)), hex),
      None if is_ed448_public_key_format(key) => (Some(Scheme::Ed448), key),
      None => (None, key),
    };
    Self {
      scheme,
      pub_key: pub_key.to_owned(),
      address: None,
      clist,
    }
  }

  /// `sig`, this signer's signature in a command's text, as the command
  /// carries it.
  #[must_use]
  pub fn user_sig(&self, sig: String) -> UserSig {
    match self.scheme {
      Some(Scheme::Ed448) => UserSig::Ed448(sig),
      Some(Scheme::SlhDsa(_)) => UserSig::SlhDsa(sig),
      _ => UserSig::parse(&sig),
    }
  }

  /// A stand-in for this signer's signature, of its scheme's size: what a
  /// preflight that checks no signatures carries, since a command's gas
  /// counts its signatures' bytes.
  #[must_use]
  pub fn placeholder_sig(&self) -> UserSig {
    match self.scheme {
      Some(Scheme::Ed448) => UserSig::Ed448("0".repeat(228)),
      Some(Scheme::SlhDsa(params)) => UserSig::SlhDsa("A".repeat(params.signature_text_len())),
      _ => UserSig::Ed25519("0".repeat(128)),
    }
  }

  /// This signer's key as a keyset holds it: `q` and hex for SLH-DSA, the
  /// Blake2b-256 digest of the 57-byte public key for Ed448, and the key
  /// itself otherwise.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    Self::keyset_key_of(self.scheme.unwrap_or(Scheme::Ed25519), &self.pub_key)
  }

  /// The principal account of the key `public`, in hex, of `scheme`
  /// alone under `keys-all`: `k:` for Ed25519 and Ed448 (using its 32-byte
  /// Blake2b-256 digest), `q:` for SLH-DSA.
  #[must_use]
  pub fn account_of(scheme: Scheme, public: &str) -> String {
    let ks_key = Self::keyset_key_of(scheme, public);
    match scheme {
      Scheme::SlhDsa(_) => Principal::SlhDsaKey(ks_key.into()),
      _ => Principal::Key(ks_key.into()),
    }
    .to_string()
  }

  /// The key `public`, in hex, of `scheme` as a keyset holds it.
  #[must_use]
  pub fn keyset_key_of(scheme: Scheme, public: &str) -> String {
    match scheme {
      Scheme::Ed448 => decode_base16(public.as_bytes())
        .ok()
        .and_then(|bytes| <[u8; 57]>::try_from(bytes.as_slice()).ok())
        .map_or_else(|| public.to_owned(), |raw| ed448_keyset_key_hex(&raw)),
      Scheme::SlhDsa(_) => format!("q{public}"),
      _ => public.to_owned(),
    }
  }

  /// The standalone self-describing signer key string that [`Self::for_keyset_key`]
  /// parses back losslessly: `q` and hex for SLH-DSA, 114-hex for Ed448,
  /// and 64-hex for Ed25519.
  #[must_use]
  pub fn signer_key_of(scheme: Scheme, public: &str) -> String {
    match scheme {
      Scheme::SlhDsa(_) => format!("q{public}"),
      _ => public.to_owned(),
    }
  }
}

#[derive(Clone, Debug)]
pub struct SigCapability {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
}

/// A verifier plugin invocation and the capabilities it grants.
#[derive(Clone, Debug)]
pub struct Verifier {
  pub name: String,
  pub proof: PactValue,
  pub clist: Vec<SigCapability>,
}

impl Command {
  /// Builds the command for a payload text, hashing it.
  #[must_use]
  pub fn new(cmd: String, sigs: Vec<UserSig>) -> Self {
    Self {
      hash: PactHash::of(cmd.as_bytes()),
      cmd,
      sigs,
    }
  }

  /// An unsigned command that only reads chain state through `/local`:
  /// `code` with `data` on `chain_id` of `network_id`, created at
  /// `creation_time` (POSIX seconds).
  #[must_use]
  pub fn local_read(network_id: &str, chain_id: &str, code: String, data: PactValue, creation_time: i64) -> Self {
    let payload = Payload {
      nonce: format!("read {creation_time}"),
      rpc: PactRpc::Exec(ExecMsg { code, data }),
      meta: PublicMeta {
        chain_id: chain_id.to_owned(),
        // Chainweb's per-transaction maximum; a `/local` without preflight
        // buys no gas, so this costs nothing.
        gas_limit: 150_000,
        creation_time: Integer::from(creation_time),
        ..PublicMeta::default()
      },
      signers: Vec::new(),
      verifiers: None,
      network_id: Some(network_id.to_owned()),
    };
    Self::new(payload.to_json(), Vec::new())
  }

  /// The request key, which is the command hash.
  #[must_use]
  pub fn request_key(&self) -> PactHash {
    self.hash
  }

  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
  }

  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    string(o.key("hash"), &self.hash.to_text());
    array(o.key("sigs"), &self.sigs, |out, s| s.write_json(out));
    string(o.key("cmd"), &self.cmd);
    o.finish();
  }

  /// Decodes a command, leaving its payload text unparsed.
  ///
  /// # Errors
  ///
  /// aeson's error for the first field that fails, in the reference's order.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), Self::decode)
  }

  pub(crate) fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("Command")?;
    let cmd = o.required("cmd")?.at().text()?.to_owned();
    let sigs = o.required("sigs")?.at().list(UserSig::decode)?;
    let hash = decode_hash(o.required("hash")?.at())?;
    Ok(Self { cmd, hash, sigs })
  }
}

pub(crate) fn decode_hash(at: At<'_>) -> Decoded<PactHash> {
  let text = at.text_named("Hash")?;
  match pactbox_crypto::decode_base64url(text.as_bytes()) {
    Err(e) => fail(at.path, e.to_string()),
    Ok(bytes) => match <[u8; 32]>::try_from(bytes) {
      Ok(b) => Ok(PactHash::from_bytes(b)),
      Err(_) => fail(at.path, format!("Invalid hash length {}", text.chars().count())),
    },
  }
}

impl UserSig {
  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    match self {
      Self::Ed25519(sig) | Self::Ed448(sig) | Self::SlhDsa(sig) => string(o.key("sig"), sig),
      Self::WebAuthn(sig) => string(o.key("sig"), &sig.to_json()),
    }
    o.finish();
  }

  pub(crate) fn decode(at: At<'_>) -> Decoded<Self> {
    let member = at.object("UserSig")?.required("sig")?;
    Ok(Self::parse(member.at().text()?))
  }

  /// A command's `sig` text: the JSON of a WebAuthn assertion is one;
  /// anything else is taken as an ed25519 signature.
  #[must_use]
  pub fn parse(sig: &str) -> Self {
    match Json::parse(sig).as_ref().and_then(WebAuthnSig::decode) {
      Some(w) => Self::WebAuthn(w),
      None => Self::Ed25519(sig.to_owned()),
    }
  }

  /// A `sig` text as pact-5's post-quantum request API reads it: 128 hex
  /// digits are an ed25519 signature, unpadded base64url of an SLH-DSA
  /// signature's length an SLH-DSA one, then a WebAuthn assertion's JSON.
  /// `None` is its `Invalid Signature`.
  #[must_use]
  pub fn parse_post_quantum(sig: &str) -> Option<Self> {
    if sig.chars().count() == 128 && decode_base16(sig.as_bytes()).is_ok() {
      return Some(Self::Ed25519(sig.to_owned()));
    }
    if sig.chars().count() == 228 && decode_base16(sig.as_bytes()).is_ok() {
      return Some(Self::Ed448(sig.to_owned()));
    }
    if SlhDsa::ALL.iter().any(|p| p.signature_text_len() == sig.len())
      && !sig.ends_with('=')
      && decode_base64url(sig.as_bytes()).is_ok()
    {
      return Some(Self::SlhDsa(sig.to_owned()));
    }
    Json::parse(sig)
      .as_ref()
      .and_then(WebAuthnSig::decode)
      .map(Self::WebAuthn)
  }

  /// This signature, read from Pact 5.4.1's request API, as the
  /// post-quantum one reads its text.
  ///
  /// Upstream reads a command's signatures this way as it decodes the
  /// command, and fails the whole request body with `Invalid Signature`;
  /// Chainweb takes no such command until its request parsing moves to
  /// Pact 5 (chainweb-node #45, a draft). Here commands decode with Pact
  /// 5.4.1's reading everywhere, and a node on `Chainweb33` rereads each
  /// signature when it checks it, refusing that one command.
  #[must_use]
  pub fn reread_post_quantum(&self) -> Option<Self> {
    match self {
      Self::Ed25519(text) | Self::Ed448(text) | Self::SlhDsa(text) => Self::parse_post_quantum(text),
      Self::WebAuthn(w) => Some(Self::WebAuthn(w.clone())),
    }
  }
}

impl WebAuthnSig {
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    string(o.key("authenticatorData"), &self.authenticator_data);
    string(o.key("clientDataJSON"), &self.client_data_json);
    string(o.key("signature"), &self.signature);
    o.finish();
    out
  }

  fn decode(json: &Json) -> Option<Self> {
    let Json::Object(o) = json else { return None };
    let field = |k: &str| match o.get(k)? {
      Json::String(s) => Some(s.clone()),
      _ => None,
    };
    Some(Self {
      client_data_json: field("clientDataJSON")?,
      authenticator_data: field("authenticatorData")?,
      signature: field("signature")?,
    })
  }
}

/// A nonce for a command created at `creation_time` (POSIX seconds): the
/// time and 72 random bits, so that two commands built in one instant
/// differ.
///
/// # Errors
///
/// No randomness from the host.
pub fn fresh_nonce(creation_time: u64) -> Result<String, String> {
  let bits: [u8; 9] = pactbox_crypto::random_bytes().map_err(|e| e.to_string())?;
  Ok(format!("{creation_time}:{}", pactbox_crypto::encode_base64url(&bits)))
}

impl Payload {
  /// The payload's JSON, the text a command hashes and signs.
  #[must_use]
  pub fn to_json(&self) -> String {
    self.json_with_data(None)
  }

  /// The payload's JSON in a form JavaScript parses and writes back
  /// unchanged, for commands built and signed in JavaScript hosts
  /// ([`crate::js`]); it means what [`Self::to_json`] means.
  ///
  /// # Errors
  ///
  /// An object key JavaScript would reorder, or a whole number outside
  /// message data that JavaScript cannot hold.
  pub fn to_client_json(&self) -> Result<String, crate::ClientEncodingError> {
    crate::js::client_payload(&self.to_json())
  }

  /// The payload's JSON with `data`, when given, as the message data's
  /// text.
  pub(crate) fn json_with_data(&self, data: Option<&str>) -> String {
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    json::optional_string(o.key("networkId"), self.network_id.as_deref());
    self.rpc.write_json(o.key("payload"), data);
    array(o.key("signers"), &self.signers, |out, s| s.write_json(out));
    if let Some(vs) = &self.verifiers {
      array(o.key("verifiers"), vs, |out, v| v.write_json(out));
    }
    self.meta.write_json(o.key("meta"));
    string(o.key("nonce"), &self.nonce);
    o.finish();
    out
  }

  /// Decodes a command's payload text, with Pact 5.4.1's signature
  /// schemes.
  ///
  /// # Errors
  ///
  /// aeson's error for the first field that fails, in the reference's order.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    Self::from_json_with(text, SigSchemes::Pact5)
  }

  /// Decodes a command's payload text as a client reads it, before any
  /// node does: every scheme a signer may name, SLH-DSA's included, so
  /// that a node, not the client, refuses a scheme its network does not
  /// allow. Otherwise as [`Self::from_json`].
  ///
  /// # Errors
  ///
  /// As [`Self::from_json`].
  pub fn from_client_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    Self::from_json_with(text, SigSchemes::PostQuantum)
  }

  /// The request API a client checks this payload's signatures with: the
  /// post-quantum branch's for a command with an SLH-DSA signer, which
  /// Pact 5.4.1's cannot read, and Pact 5.4.1's for every other, whose
  /// texts it keeps.
  #[must_use]
  pub fn client_schemes(&self) -> SigSchemes {
    if self
      .signers
      .iter()
      .any(|s| matches!(s.scheme, Some(Scheme::Ed448 | Scheme::SlhDsa(_))))
    {
      SigSchemes::PostQuantum
    } else {
      SigSchemes::Pact5
    }
  }

  /// Decodes a command's payload text, its signers' schemes among
  /// `schemes`.
  ///
  /// # Errors
  ///
  /// aeson's error for the first field that fails, in the reference's order.
  pub fn from_json_with(text: impl AsRef<[u8]>, schemes: SigSchemes) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| Self::decode(at, schemes))
  }

  fn decode(at: At<'_>, schemes: SigSchemes) -> Decoded<Self> {
    let o = at.object("Payload")?;
    let rpc = PactRpc::decode(o.required("payload")?.at())?;
    let nonce = o.required("nonce")?.at().text()?.to_owned();
    let meta = PublicMeta::decode(o.required("meta")?.at())?;
    let signers = o.required("signers")?.at().list(|a| Signer::decode(a, schemes))?;
    let verifiers = match o.optional("verifiers") {
      Some(m) => Some(m.at().list(Verifier::decode)?),
      None => None,
    };
    let network_id = match o.optional("networkId") {
      Some(m) => Some(m.at().text()?.to_owned()),
      None => None,
    };
    Ok(Self {
      rpc,
      nonce,
      meta,
      signers,
      verifiers,
      network_id,
    })
  }
}

impl PactRpc {
  fn write_json(&self, out: &mut String, data: Option<&str>) {
    let mut o = ObjectWriter::new(out);
    let write_data = |out: &mut String, value: &PactValue| match data {
      Some(text) => out.push_str(text),
      None => out.push_str(&value.to_stable_json()),
    };
    match self {
      Self::Exec(e) => {
        let mut m = ObjectWriter::new(o.key("exec"));
        write_data(m.key("data"), &e.data);
        string(m.key("code"), &e.code);
        m.finish();
      },
      Self::Continuation(c) => {
        let mut m = ObjectWriter::new(o.key("cont"));
        json::optional_string(m.key("proof"), c.proof.as_deref());
        write_data(m.key("data"), &c.data);
        string(m.key("pactId"), &c.pact_id.0);
        m.key("rollback").push_str(if c.rollback { "true" } else { "false" });
        m.key("step").push_str(&c.step.to_string());
        m.finish();
      },
    }
    o.finish();
  }

  /// `exec`, or else `cont`, whose failure is the one reported.
  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("RPC")?;
    let exec = o.required("exec").and_then(|m| {
      let e = m.at().object("PactMsg")?;
      let code = e.required("code")?.at().text()?.to_owned();
      let data = match e.optional("data") {
        Some(d) => json::pact_value(d.at())?,
        None => PactValue::Unit,
      };
      Ok(ExecMsg { code, data })
    });
    if let Ok(exec) = exec {
      return Ok(Self::Exec(exec));
    }
    let m = o.required("cont")?;
    let c = m.at().object("ContMsg")?;
    let pact_id = DefPactId(c.required("pactId")?.at().text_named("DefPactId")?.into());
    let step = json::int(c.required("step")?.at())?;
    let rollback = json::boolean(c.required("rollback")?.at())?;
    let data = json::pact_value(c.required("data")?.at())?;
    let proof = match c.optional("proof") {
      Some(p) => Some(p.at().text_named("ByteString")?.to_owned()),
      None => None,
    };
    Ok(Self::Continuation(ContMsg {
      pact_id,
      step,
      rollback,
      data,
      proof,
    }))
  }
}

impl PublicMeta {
  /// The metadata's JSON, as a command's payload and Pact's stable
  /// encoding of public data write it.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
  }

  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    o.key("creationTime").push_str(&self.creation_time.to_string());
    o.key("ttl").push_str(&self.ttl.to_string());
    o.key("gasLimit").push_str(&self.gas_limit.to_string());
    string(o.key("chainId"), &self.chain_id);
    pactbox_value::json::number(o.key("gasPrice"), &self.gas_price);
    string(o.key("sender"), &self.sender);
    o.finish();
  }

  fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("PublicMeta")?;
    let chain_id = o.required("chainId")?.at().text()?.to_owned();
    let sender = o.required("sender")?.at().text()?.to_owned();
    let gas_limit = saturate(&parsed_integer(o.required("gasLimit")?.at())?);
    let gas_price = gas_price(o.required("gasPrice")?.at())?;
    let ttl = parsed_integer(o.required("ttl")?.at())?;
    let creation_time = parsed_integer(o.required("creationTime")?.at())?;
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

/// `SatWord`'s `fromInteger`, which clamps.
pub(crate) fn saturate(i: &Integer) -> u64 {
  if i.signum() < 0 {
    0
  } else {
    u64::try_from(&i.to_big()).unwrap_or(u64::MAX)
  }
}

/// The reference's `ParsedInteger`: a number rounded half to even, a
/// string of digits, or a stable-encoded integer object.
pub(crate) fn parsed_integer(at: At<'_>) -> Decoded<Integer> {
  match at.json {
    Json::String(s) => match parse_num_literal(s) {
      Some(NumLiteral::Integer(i)) => Ok(i),
      _ => fail(at.path, format!("Failure parsing integer string: {}", show::string(s))),
    },
    Json::Number(n) => {
      integer_from_number(n).map_or_else(|| fail(at.path, "parsing Integer failed, number out of range"), Ok)
    },
    Json::Object(_) => match &json::pact_value(at)? {
      PactValue::Integer(i) => Ok(i.clone()),
      v => fail(
        at.path,
        format!("Failure parsing integer PactValue object: {}", show::pact_value(v)),
      ),
    },
    j => fail(at.path, format!("Failure parsing integer: {}", show::json(j))),
  }
}

pub(crate) fn gas_price(at: At<'_>) -> Decoded<Decimal> {
  match at.json {
    Json::String(s) => match parse_num_literal(s) {
      Some(NumLiteral::Decimal(d)) => Ok(d),
      Some(NumLiteral::Integer(i)) => Ok(Decimal::from_integer(i)),
      None => fail(at.path, format!("Failure parsing decimal string: {}", show::string(s))),
    },
    Json::Number(n) => {
      decimal_from_number(n).map_or_else(|| fail(at.path, "parsing Decimal failed, number out of range"), Ok)
    },
    j => fail(at.path, format!("Failure parsing decimal: {}", show::json(j))),
  }
}

impl Signer {
  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    if let Some(a) = &self.address {
      string(o.key("addr"), a);
    }
    if let Some(s) = self.scheme {
      string(o.key("scheme"), s.name());
    }
    string(o.key("pubKey"), &self.pub_key);
    if !self.clist.is_empty() {
      array(o.key("clist"), &self.clist, |out, c| c.write_json(out));
    }
    o.finish();
  }

  pub(crate) fn decode(at: At<'_>, schemes: SigSchemes) -> Decoded<Self> {
    let o = at.object("Signer")?;
    let scheme = match o.optional("scheme") {
      Some(m) => Some(decode_scheme(m.at(), schemes)?),
      None => None,
    };
    let pub_key = o.required("pubKey")?.at().text()?.to_owned();
    let address = match o.optional("addr") {
      Some(m) => Some(m.at().text()?.to_owned()),
      None => None,
    };
    let clist = match o.optional("clist") {
      Some(m) => m.at().list(SigCapability::decode)?,
      None => Vec::new(),
    };
    Ok(Self {
      scheme,
      pub_key,
      address,
      clist,
    })
  }

  /// The derived `show` the reference keys signature failures by.
  #[must_use]
  pub fn haskell_show(&self) -> String {
    let mut out = String::new();
    show::record(
      &mut out,
      0,
      "Signer",
      &[
        ("_siScheme", &|out| {
          show::maybe(out, 0, self.scheme, |out, s| out.push_str(s.haskell_name()));
        }),
        ("_siPubKey", &|out| show::text(out, &self.pub_key)),
        ("_siAddress", &|out| {
          show::maybe(out, 0, self.address.as_deref(), show::text);
        }),
        ("_siCapList", &|out| {
          show::list(out, &self.clist, |out, c| c.haskell_show(out));
        }),
      ],
    );
    out
  }
}

#[cfg(feature = "vm")]
impl Signer {
  /// The key this signer signs as in a transaction, and the capabilities
  /// it signed for (the reference's `mkMsgSigs`): its public key, or its
  /// address before the Pact 5.4 fixes (`DisablePact54Fix`); an SLH-DSA
  /// key behind a `q` unless `DisableSlhDsaSignatures`; an Ed448 key
  /// hashed with Blake2b-256 (57 raw bytes -> 64 lowercase hex digits)
  /// unless `DisableEd448Signatures`, returning `None` if an Ed448 key is
  /// not 57 bytes of hex. A capability signed twice counts once.
  #[must_use]
  pub fn msg_sig(&self, flags: pactbox_vm::Flags) -> Option<(pactbox_value::Text, Vec<pactbox_vm::state::QualCap>)> {
    use pactbox_vm::Flag;
    let mut caps: Vec<pactbox_vm::state::QualCap> = Vec::with_capacity(self.clist.len());
    for c in &self.clist {
      let cap = pactbox_vm::state::QualCap {
        name: c.name.clone(),
        args: c.args.clone(),
      };
      if !caps.contains(&cap) {
        caps.push(cap);
      }
    }
    let key = match &self.address {
      Some(address) if flags.has(Flag::DisablePact54Fix) => address.as_str(),
      _ => self.pub_key.as_str(),
    };
    let key: pactbox_value::Text = match self.scheme {
      Some(Scheme::SlhDsa(_)) if !flags.has(Flag::DisableSlhDsaSignatures) => format!("q{key}").into(),
      Some(Scheme::Ed448) if !flags.has(Flag::DisableEd448Signatures) => {
        let raw = decode_base16(key.as_bytes()).ok()?;
        let arr: [u8; 57] = raw.as_slice().try_into().ok()?;
        ed448_keyset_key_hex(&arr).into()
      },
      _ => key.into(),
    };
    Some((key, caps))
  }
}

pub(crate) fn decode_scheme(at: At<'_>, schemes: SigSchemes) -> Decoded<Scheme> {
  let name = at.text_named("PPKScheme")?;
  match Scheme::from_name(name, schemes) {
    Some(s) => Ok(s),
    None if schemes == SigSchemes::Pact4 => fail(at.path, format!("Unsupported PPKScheme: {}", show::string(name))),
    None => fail(at.path, "Invalid PPKScheme"),
  }
}

impl SigCapability {
  /// A capability written as Pact source, `(coin.TRANSFER "a" "b" 1.0)`:
  /// a qualified name applied to literal arguments (strings, numbers,
  /// booleans, lists and objects of them), as a manifest or a wallet
  /// writes a signer's capability list.
  ///
  /// # Errors
  ///
  /// Text that does not parse, is not an application of a qualified name,
  /// or has an argument that is not a literal.
  pub fn parse(text: &str) -> Result<Self, String> {
    use pactbox_syntax::ast::{Expr, Item, NameParts, SourceFile};
    let parsed = pactbox_syntax::parse(text, pactbox_syntax::Entry::Expr);
    if !parsed.errors.is_empty() {
      return Err(format!("{text}: not a Pact expression"));
    }
    let Some(Item::Expr(Expr::App(app))) = SourceFile::new(text, &parsed).items().next() else {
      return Err(format!("{text}: expected (module.CAPABILITY args...)"));
    };
    let name = match app.head() {
      Some(Expr::Var(v)) => match v.parts() {
        Some(NameParts::Qualified { .. }) => QualifiedName::parse(v.syntax().text()),
        _ => None,
      },
      _ => None,
    }
    .ok_or_else(|| format!("{text}: a capability is named module.CAPABILITY or ns.module.CAPABILITY"))?;
    let args = app
      .args()
      .map(|a| literal(a).ok_or_else(|| format!("{text}: `{}` is not a literal", a.syntax().text())))
      .collect::<Result<Vec<_>, _>>()?;
    Ok(Self { name, args })
  }

  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    string(o.key("name"), &self.name.to_string());
    array(o.key("args"), &self.args, |out, v| out.push_str(&v.to_stable_json()));
    o.finish();
  }

  pub(crate) fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("SigCapability")?;
    let name_at = o.required("name")?;
    let name = name_at.at().text_named("QualifiedName")?;
    let Some(name) = QualifiedName::parse(name) else {
      return fail(&name_at.path, "could not parse qualified name");
    };
    let args = o.required("args")?.at().list(json::pact_value)?;
    Ok(Self { name, args })
  }

  fn haskell_show(&self, out: &mut String) {
    show::record(
      out,
      0,
      "CapToken",
      &[
        ("_ctName", &|out| show::qualified_name(out, 0, &self.name)),
        ("_ctArgs", &|out| show::values(out, &self.args)),
      ],
    );
  }
}

impl Verifier {
  fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    string(o.key("name"), &self.name);
    o.key("proof").push_str(&self.proof.to_stable_json());
    array(o.key("clist"), &self.clist, |out, c| c.write_json(out));
    o.finish();
  }

  pub(crate) fn decode(at: At<'_>) -> Decoded<Self> {
    let o = at.object("Verifier")?;
    let name = o.required("name")?.at().text()?.to_owned();
    let proof = json::pact_value(o.required("proof")?.at())?;
    let clist = o.required("clist")?.at().list(SigCapability::decode)?;
    Ok(Self { name, proof, clist })
  }
}

/// A literal's value: what a capability's arguments may be.
fn literal(e: pactbox_syntax::ast::Expr<'_>) -> Option<PactValue> {
  use pactbox_syntax::ast::Expr;
  match e {
    Expr::String(s) => s.token()?.string_value().map(|v| PactValue::String(v.into())),
    Expr::Integer(_) | Expr::Decimal(_) => match parse_num_literal(e.syntax().text())? {
      NumLiteral::Integer(i) => Some(PactValue::Integer(i)),
      NumLiteral::Decimal(d) => Some(PactValue::Decimal(d)),
    },
    Expr::Bool(b) => Some(PactValue::Bool(b.value())),
    Expr::List(l) => l
      .items()
      .map(literal)
      .collect::<Option<Vec<_>>>()
      .map(|items| PactValue::List(items.into())),
    Expr::Object(o) => o
      .fields()
      .map(|f| {
        let key = f.key()?;
        let key = key.string_value().unwrap_or_else(|| key.text().to_owned());
        Some((pactbox_value::names::Field(key.into()), literal(f.value()?)?))
      })
      .collect::<Option<Vec<_>>>()
      .map(|fields| PactValue::Object(std::sync::Arc::new(pactbox_value::Object::from_fields(fields)))),
    _ => None,
  }
}
