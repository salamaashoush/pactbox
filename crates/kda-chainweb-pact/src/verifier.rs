//! Chainweb's verifier plugins, which check a command's verifier proofs
//! before its payload runs and so grant the capabilities those verifiers
//! list: the ones the development network enables, `allow`,
//! `signed_list` and `hyperlane_v3_message` (Chainweb 2.25's), and
//! `zk_groth16_bn254_v1`, which only `development-zk` enables and Chainweb
//! does not have.
//!
//! Plugins see proofs and capability arguments as Pact 4 values, which
//! Chainweb converts Pact 5's to through their JSON: an integer stays one,
//! a decimal loses its trailing zeros. Their failures are their own texts;
//! an input their decoders throw on fails as `Uncaught exception in
//! verifier`.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use kda_pact_api::Verifier;
use kda_pact_crypto::zk_verify::{GROTH16_PROOF_SIZE, verify_groth16_bn254, vk_hash};
use kda_pact_crypto::{
  decode_base16, decode_base64url, encode_base16, encode_base64url, keccak256, secp256k1_recover, secp256k1_verify,
  sha3_256,
};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::json::Json;
use kda_pact_value::{PactValue, QualifiedName, show};
use kda_pact_vm::state::QualCap;

use crate::apply::qual_cap;

const UNCAUGHT: &str = "Uncaught exception in verifier";

/// Whole gas a plugin may still charge, Pact 4's unit.
struct Meter {
  remaining: u64,
}

impl Meter {
  fn charge(&mut self, gas: u64) -> Result<(), String> {
    if gas > self.remaining {
      return Err(format!(
        "gas exhausted in verifier. attempted to charge {gas} with only {} remaining.",
        self.remaining
      ));
    }
    self.remaining -= gas;
    Ok(())
  }
}

/// `runVerifierPlugins` and the charge Chainweb makes for it: each
/// verifier name in ascending order, its invocations last first, on the
/// gas left, rounded up to whole gas. The milligas to charge, or the
/// first plugin's error. A plugin the block does not allow (`plugins`)
/// does not exist for it.
pub(crate) fn run(verifiers: &[Verifier], plugins: &[&str], remaining_milli: u64) -> Result<u64, String> {
  if verifiers.is_empty() {
    return Ok(0);
  }
  let mut by_name: BTreeMap<&str, Vec<&Verifier>> = BTreeMap::new();
  for v in verifiers {
    by_name.entry(v.name.as_str()).or_default().insert(0, v);
  }
  let start = remaining_milli.div_ceil(1000);
  let mut meter = Meter { remaining: start };
  for (name, invocations) in by_name {
    for v in invocations {
      if !plugins.contains(&name) {
        return Err(format!("verifier does not exist: {name}"));
      }
      match name {
        "allow" => allow(&mut meter, v)?,
        "hyperlane_v3_message" => hyperlane_message(&mut meter, v)?,
        "signed_list" => signed_list(&mut meter, v)?,
        "zk_groth16_bn254_v1" => zk_groth16_bn254(&mut meter, v)?,
        _ => return Err(format!("verifier does not exist: {name}")),
      }
    }
  }
  Ok(remaining_milli.saturating_sub(meter.remaining.saturating_mul(1000)))
}

/// `allow`: the proof is the JSON of the one capability the verifier
/// grants.
fn allow(meter: &mut Meter, v: &Verifier) -> Result<(), String> {
  meter.charge(100)?;
  let PactValue::String(arg) = &v.proof else {
    return Err("expected string literal in verifier arguments".to_owned());
  };
  let cap = capability(arg).ok_or_else(|| format!("argument was not a JSON-encoded capability: {arg}"))?;
  let mut granted: Vec<QualCap> = Vec::new();
  for c in &v.clist {
    let c = qual_cap(c);
    if !granted.contains(&c) {
      granted.push(c);
    }
  }
  if granted != [cap] {
    return Err("granted capability is not the one in the proof".to_owned());
  }
  Ok(())
}

/// A signature capability's JSON, `{"name": "mod.CAP", "args": [...]}`.
fn capability(text: &str) -> Option<QualCap> {
  let j = Json::parse(text)?;
  let name = QualifiedName::parse(j.get("name")?.as_str()?)?;
  let args = j
    .get("args")?
    .as_array()?
    .iter()
    .map(PactValue::from_json)
    .collect::<Option<Vec<_>>>()?;
  Some(QualCap { name, args })
}

/// A Pact 4 value, as plugins see one.
#[derive(Clone, Debug)]
enum P4 {
  Str(String),
  Int(Integer),
  Dec(Decimal),
  Bool(bool),
  List(Vec<P4>),
  Obj(Vec<(String, P4)>),
  /// A guard, time, module reference or capability, compared by its JSON.
  Other(String),
}

impl PartialEq for P4 {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Str(a), Self::Str(b)) | (Self::Other(a), Self::Other(b)) => a == b,
      (Self::Int(a), Self::Int(b)) => a == b,
      (Self::Dec(a), Self::Dec(b)) => a.cmp(b) == Ordering::Equal,
      (Self::Bool(a), Self::Bool(b)) => a == b,
      (Self::List(a), Self::List(b)) => a == b,
      (Self::Obj(a), Self::Obj(b)) => a == b,
      _ => false,
    }
  }
}

/// Mantissas past this are written as `{"decimal": ...}`, which keeps
/// their scale; smaller ones go through a JSON number, which does not.
const MAX_SAFE: i64 = (1 << 53) - 1;

impl P4 {
  fn of(v: &PactValue) -> Self {
    match v {
      PactValue::String(s) => Self::Str(s.to_string()),
      PactValue::Integer(i) => Self::Int(i.clone()),
      PactValue::Decimal(d) => {
        if d.mantissa().abs() > Integer::from(MAX_SAFE) {
          Self::Dec(d.clone())
        } else {
          Self::Dec(d.normalize())
        }
      },
      PactValue::Bool(b) => Self::Bool(*b),
      PactValue::List(l) => Self::List(l.iter().map(Self::of).collect()),
      PactValue::Object(o) => Self::Obj(o.iter().map(|(k, v)| (k.0.to_string(), Self::of(v))).collect()),
      other => Self::Other(other.to_stable_json()),
    }
  }

  /// Haskell's derived `show`, which plugin errors quote.
  fn show(&self) -> String {
    match self {
      Self::Str(s) => format!("PLiteral (LString {{_lString = {}}})", show::string(s)),
      Self::Int(i) => format!("PLiteral (LInteger {{_lInteger = {i}}})"),
      Self::Dec(d) => format!("PLiteral (LDecimal {{_lDecimal = {d}}})"),
      Self::Bool(b) => format!("PLiteral (LBool {{_lBool = {}}})", if *b { "True" } else { "False" }),
      Self::List(l) => format!("PList [{}]", l.iter().map(Self::show).collect::<Vec<_>>().join(",")),
      Self::Obj(o) => format!(
        "PObject (ObjectMap {{_objectMap = fromList [{}]}})",
        o.iter()
          .map(|(k, v)| format!("(FieldKey {},{})", show::string(k), v.show()))
          .collect::<Vec<_>>()
          .join(",")
      ),
      Self::Other(j) => j.clone(),
    }
  }
}

/// The verifier's capabilities as a set, in Pact 4's terms.
fn caps(v: &Verifier) -> Vec<(QualifiedName, Vec<P4>)> {
  let mut out: Vec<(QualifiedName, Vec<P4>)> = Vec::new();
  for c in &v.clist {
    let cap = (c.name.clone(), c.args.iter().map(P4::of).collect());
    if !out.contains(&cap) {
      out.push(cap);
    }
  }
  out
}

fn hex(text: &str) -> Option<Vec<u8>> {
  decode_base16(text.as_bytes()).ok()
}

/// `signed_list`: a SHA3-256 hash over a list of message parts, signed
/// with secp256k1 by the key the capability names, whose other argument
/// is the parts with their hex chunks left out.
fn signed_list(meter: &mut Meter, v: &Verifier) -> Result<(), String> {
  let caps = caps(v);
  let [(_, args)] = caps.as_slice() else {
    return Err("Expected exactly one capability".to_owned());
  };
  let (cap_parts, cap_key) = match args.as_slice() {
    [l @ P4::List(_), P4::Str(k)] => (l.clone(), k.clone()),
    _ => return Err("Capability args must be: (list, pubKey)".to_owned()),
  };
  let (parts, key, sig) = match P4::of(&v.proof) {
    P4::List(items) => match items.as_slice() {
      [P4::List(parts), P4::Str(k), P4::Str(s)] => (parts.clone(), k.clone(), s.clone()),
      _ => return Err("Proof must be: [message parts, pubKey, sig]".to_owned()),
    },
    _ => return Err("Proof must be: [message parts, pubKey, sig]".to_owned()),
  };
  let parsed = parse_hash_list(&parts).ok_or_else(|| "Parsing hash list failed".to_owned())?;
  let (digest, stripped) = fold_hash_list(&parsed)?;
  if stripped != cap_parts || key != cap_key {
    return Err("Capability arguments do not match proof data".to_owned());
  }
  meter.charge(650)?;
  let malformed = || "Malformed signature verification inputs".to_owned();
  let sig: [u8; 64] = hex(&sig).and_then(|b| b.try_into().ok()).ok_or_else(malformed)?;
  let key: [u8; 33] = hex(&key).and_then(|b| b.try_into().ok()).ok_or_else(malformed)?;
  match secp256k1_verify(&key, &digest, &sig) {
    Ok(true) => Ok(()),
    Ok(false) => Err("Signature verification failed".to_owned()),
    Err(_) => Err(malformed()),
  }
}

enum HashNode {
  Str(String),
  Dec(Decimal),
  Hex(String),
  List(Vec<HashNode>),
}

fn parse_hash_list(parts: &[P4]) -> Option<Vec<HashNode>> {
  parts
    .iter()
    .map(|p| match p {
      P4::Str(s) => Some(HashNode::Str(s.clone())),
      P4::Dec(d) => Some(HashNode::Dec(d.clone())),
      P4::Obj(o) => match o.as_slice() {
        [(k, P4::Str(h))] if k == "0x" => Some(HashNode::Hex(h.clone())),
        _ => None,
      },
      P4::List(l) => parse_hash_list(l).map(HashNode::List),
      _ => None,
    })
    .collect()
}

/// The digest of the parts and the parts without their hex chunks.
fn fold_hash_list(nodes: &[HashNode]) -> Result<([u8; 32], P4), String> {
  let mut bytes = Vec::new();
  let mut kept = Vec::new();
  for n in nodes {
    match n {
      HashNode::Str(s) => {
        bytes.extend_from_slice(s.as_bytes());
        kept.push(P4::Str(s.clone()));
      },
      HashNode::Dec(d) => {
        bytes.extend_from_slice(d.to_string().as_bytes());
        kept.push(P4::Dec(d.clone()));
      },
      HashNode::Hex(h) => bytes.extend(hex(h).ok_or_else(|| format!("Malformed hex encoding: {h}"))?),
      HashNode::List(l) => {
        let (digest, inner) = fold_hash_list(l)?;
        bytes.extend_from_slice(&digest);
        kept.push(inner);
      },
    }
  }
  Ok((sha3_256(&bytes), P4::List(kept)))
}

const ETHEREUM_HEADER: &[u8] = b"\x19Ethereum Signed Message:\n32";

/// A Hyperlane message: version, nonce, origin domain, sender,
/// destination domain, recipient, then the body, big endian.
struct HyperlaneMessage<'a> {
  version: u8,
  nonce: u32,
  origin: u32,
  sender: &'a [u8],
  destination: u32,
  recipient: &'a [u8],
  body: &'a [u8],
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
  b.get(at..at + 4)?.try_into().ok().map(u32::from_be_bytes)
}

impl<'a> HyperlaneMessage<'a> {
  fn decode(b: &'a [u8]) -> Option<Self> {
    Some(Self {
      version: *b.first()?,
      nonce: u32_at(b, 1)?,
      origin: u32_at(b, 5)?,
      sender: b.get(9..41)?,
      destination: u32_at(b, 41)?,
      recipient: b.get(45..77)?,
      body: b.get(77..)?,
    })
  }
}

/// The 65-byte signatures after a metadata's fixed part; a shorter tail
/// is ignored.
fn signatures(b: &[u8]) -> Vec<&[u8]> {
  b.chunks(65).filter(|c| c.len() == 65).collect()
}

/// The Merkle root of `leaf` at `index` along `proof`'s 32 siblings.
fn branch_root(leaf: [u8; 32], proof: &[u8], index: u32) -> [u8; 32] {
  let mut current = leaf;
  for i in 0..32 {
    let sibling = &proof[i * 32..i * 32 + 32];
    let mut buf = Vec::with_capacity(64);
    if (index >> i) & 1 == 1 {
      buf.extend_from_slice(sibling);
      buf.extend_from_slice(&current);
    } else {
      buf.extend_from_slice(&current);
      buf.extend_from_slice(sibling);
    }
    current = keccak256(&buf);
  }
  current
}

/// What a checkpoint's signers signed: the origin's merkle tree address
/// and the digest's end, from either metadata layout.
struct Checkpoint<'a> {
  origin: &'a [u8],
  digest_end: Vec<u8>,
  signatures: Vec<&'a [u8]>,
}

/// `MerkleRootMultisigIsmMetadata`: origin, leaf index, checkpoint
/// message id, a 32-level proof, checkpoint index, signatures.
fn merkle_metadata<'a>(meter: &mut Meter, m: &'a [u8], message_id: [u8; 32]) -> Result<Checkpoint<'a>, String> {
  if m.len() < 1096 {
    return Err("error decoding metadata from bytes".to_owned());
  }
  let index = u32_at(m, 32).unwrap_or_default();
  let checkpoint_id = &m[36..68];
  let proof = &m[68..1092];
  let checkpoint_index = u32_at(m, 1092).unwrap_or_default();
  meter.charge(18)?;
  let mut digest_end = branch_root(message_id, proof, index).to_vec();
  digest_end.extend_from_slice(&checkpoint_index.to_be_bytes());
  digest_end.extend_from_slice(checkpoint_id);
  Ok(Checkpoint {
    origin: &m[..32],
    digest_end,
    signatures: signatures(&m[1096..]),
  })
}

/// `MessageIdMultisigIsmMetadata`: origin, root, index, signatures.
fn message_id_metadata(m: &[u8], message_id: [u8; 32]) -> Result<Checkpoint<'_>, String> {
  if m.len() < 68 {
    return Err("error decoding metadata from bytes".to_owned());
  }
  let mut digest_end = m[32..68].to_vec();
  digest_end.extend_from_slice(&message_id);
  Ok(Checkpoint {
    origin: &m[..32],
    digest_end,
    signatures: signatures(&m[68..]),
  })
}

fn whole(l: &P4, what: &str) -> Result<Integer, String> {
  match l {
    P4::Int(i) => Ok(i.clone()),
    P4::Dec(d) if d.round_to(0).cmp(d) == Ordering::Equal => Ok(d.round_to(0).mantissa().clone()),
    _ => Err(format!("{what} is not an integer")),
  }
}

/// The message plugin's capability: the message id, the message with its
/// numbers as integers, the validators and the threshold.
fn hyperlane_cap(args: &[P4]) -> Result<(P4, P4, Vec<String>, Integer), String> {
  Ok(match args {
    [
      id,
      message,
      P4::List(signers),
      threshold @ (P4::Int(_) | P4::Dec(_) | P4::Str(_) | P4::Bool(_)),
    ] => {
      let threshold = whole(threshold, "Threshold")?;
      let signers = signers
        .iter()
        .map(|s| match s {
          P4::Str(s) => Ok(s.clone()),
          _ => Err("Only string signers are supported".to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()?;
      let P4::Obj(fields) = message else {
        return Err("Message should be an object".to_owned());
      };
      let mut fields = fields.clone();
      for k in ["version", "nonce", "originDomain", "destinationDomain"] {
        let Some((_, v)) = fields.iter_mut().find(|(f, _)| f == k) else {
          return Err(format!("{k} is missing"));
        };
        if matches!(v, P4::List(_) | P4::Obj(_) | P4::Other(_)) {
          return Err(format!("{k} is missing"));
        }
        *v = P4::Int(whole(v, k)?);
      }
      (id.clone(), P4::Obj(fields), signers, threshold)
    },
    _ => {
      return Err(
        "Incorrect number of capability arguments. Expected: messageId, message, signers, threshold.".to_owned(),
      );
    },
  })
}

/// `hyperlane_v3_message` from Chainweb 2.25: a Hyperlane message, its
/// id, and a threshold of the listed validators' signatures over a
/// checkpoint that commits to it.
fn hyperlane_message(meter: &mut Meter, v: &Verifier) -> Result<(), String> {
  let caps = caps(v);
  let [(_, args)] = caps.as_slice() else {
    return Err("Expected one capability.".to_owned());
  };
  let (cap_id, cap_message, signers, threshold) = hyperlane_cap(args)?;
  let (message_b64, metadata_b64) = match P4::of(&v.proof) {
    P4::List(items) => match items.as_slice() {
      [P4::Str(m), P4::Str(d)] => (m.clone(), d.clone()),
      _ => return Err("Expected a proof data as a list".to_owned()),
    },
    _ => return Err("Expected a proof data as a list".to_owned()),
  };
  meter.charge(5)?;
  let binary = decode_base64url(message_b64.as_bytes()).map_err(|_| UNCAUGHT.to_owned())?;
  let message = HyperlaneMessage::decode(&binary).ok_or_else(|| UNCAUGHT.to_owned())?;
  let message_id = keccak256(&binary);
  let id = P4::Str(encode_base64url(&message_id));
  if id != cap_id {
    return Err(format!(
      "Invalid message id. Expected: {} but got {}",
      id.show(),
      cap_id.show()
    ));
  }
  let int = |n: u64| P4::Int(Integer::from(i64::try_from(n).unwrap_or(i64::MAX)));
  let mut expected = vec![
    ("destinationDomain".to_owned(), int(u64::from(message.destination))),
    ("messageBody".to_owned(), P4::Str(encode_base64url(message.body))),
    ("nonce".to_owned(), int(u64::from(message.nonce))),
    ("originDomain".to_owned(), int(u64::from(message.origin))),
    ("recipient".to_owned(), P4::Str(encode_base64url(message.recipient))),
    ("sender".to_owned(), P4::Str(encode_base64url(message.sender))),
    ("version".to_owned(), int(u64::from(message.version))),
  ];
  expected.sort_by(|a, b| a.0.cmp(&b.0));
  let expected = P4::Obj(expected);
  let cap_message = match cap_message {
    P4::Obj(mut f) => {
      f.sort_by(|a, b| a.0.cmp(&b.0));
      P4::Obj(f)
    },
    other => other,
  };
  if expected != cap_message {
    return Err(format!(
      "Invalid message. Expected: {} but got {}",
      expected.show(),
      cap_message.show()
    ));
  }
  meter.charge(5)?;
  let metadata =
    decode_base64url(metadata_b64.as_bytes()).map_err(|_| "error decoding metadata from base64".to_owned())?;
  // Chainweb tries the Merkle layout first and falls back to the message
  // id layout on any failure of it, running out of gas included.
  let checkpoint = match merkle_metadata(meter, &metadata, message_id) {
    Ok(c) => c,
    Err(_) => message_id_metadata(&metadata, message_id)?,
  };
  let mut domain = message.origin.to_be_bytes().to_vec();
  domain.extend_from_slice(checkpoint.origin);
  domain.extend_from_slice(b"HYPERLANE");
  let mut signed = keccak256(&domain).to_vec();
  signed.extend_from_slice(&checkpoint.digest_end);
  let mut eth = ETHEREUM_HEADER.to_vec();
  eth.extend_from_slice(&keccak256(&signed));
  let digest = keccak256(&eth);

  // Haskell's `fromIntegral` to `Int` wraps.
  let threshold = threshold.wrapping_to_i64();
  if threshold <= 0 {
    return Err("Threshold should be greater than 0".to_owned());
  }
  let threshold = usize::try_from(threshold).unwrap_or(usize::MAX);
  if checkpoint.signatures.len() < threshold {
    return Err("The number of signatures can't be less than threshold".to_owned());
  }
  let mut validators = signers.as_slice();
  for sig in checkpoint.signatures.iter().take(threshold) {
    meter.charge(16250)?;
    let sig: [u8; 65] = (*sig).try_into().map_err(|_| UNCAUGHT.to_owned())?;
    let key = secp256k1_recover(&digest, &sig).map_err(|_| UNCAUGHT.to_owned())?;
    let Some(key) = key else {
      return Err("Failed to recover an address: incorrect signature".to_owned());
    };
    let address = format!("0x{}", encode_base16(&keccak256(&key[1..])[12..]));
    let Some(i) = validators.iter().position(|v| *v == address) else {
      return Err("Verification failed".to_owned());
    };
    validators = &validators[i + 1..];
  }
  Ok(())
}

const ZK_GROTH16_MAX_VK_BYTES: usize = 64 * 1024;
const ZK_GROTH16_MAX_PROOF_BYTES: usize = GROTH16_PROOF_SIZE;
const ZK_GROTH16_MAX_PUBLIC_INPUTS: usize = 2048;
// Calibrated on Pact 5's table, where one gas is 2.5 microseconds: a
// verification takes about 1.4 ms plus 55 us a public input (decompressing
// and checking its key point, then a scalar multiplication), and is charged
// about four times that. The base is charged before any decoding.
const ZK_GROTH16_BASE_GAS: u64 = 2_500;
const ZK_GROTH16_PER_INPUT_GAS: u64 = 100;

/// Unpadded base64url only, so that a proof has one encoding.
fn decode_zk_base64(value: Option<&PactValue>, label: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
  let Some(PactValue::String(text)) = value else {
    return Err(format!("Proof field {label} must be a string"));
  };
  if text.len() > max_bytes.div_ceil(3) * 4 {
    return Err(format!("{label} exceeds maximum size of {max_bytes} bytes"));
  }
  if text.contains('=') {
    return Err(format!("{label} must be unpadded base64url"));
  }
  let bytes = decode_base64url(text.as_bytes()).map_err(|_| format!("{label} must be unpadded base64url"))?;
  if bytes.len() > max_bytes {
    return Err(format!("{label} exceeds maximum size of {max_bytes} bytes"));
  }
  Ok(bytes)
}

/// `zk_groth16_bn254_v1`, on `development-zk` only: the proof is
/// `{"vk": <key>, "proof": <proof>}`, both unpadded base64url of
/// `kda_pact_crypto::zk_verify`'s compressed encodings, and it grants one
/// capability whose arguments are the key's hash and the public inputs,
/// `(vk-hash:string inputs:[integer])`. Any capability of that shape is
/// granted: the capability's own body pins the key it trusts.
fn zk_groth16_bn254(meter: &mut Meter, v: &Verifier) -> Result<(), String> {
  meter.charge(ZK_GROTH16_BASE_GAS)?;

  let [cap] = v.clist.as_slice() else {
    return Err("Expected exactly one capability".to_owned());
  };
  let (cap_vk_hash, inputs) = match cap.args.as_slice() {
    [PactValue::String(hash), PactValue::List(inputs)] => (hash.as_ref(), inputs.as_ref()),
    _ => return Err("Capability args must be: (vk-hash:string, public-inputs:[integer])".to_owned()),
  };
  if inputs.len() > ZK_GROTH16_MAX_PUBLIC_INPUTS {
    return Err("Too many public inputs in capability".to_owned());
  }
  let count = u64::try_from(inputs.len()).unwrap_or(u64::MAX);
  meter.charge(ZK_GROTH16_PER_INPUT_GAS.saturating_mul(count))?;
  let inputs = inputs
    .iter()
    .map(|val| match val {
      PactValue::Integer(i) if i.bits() <= 254 => Ok(i.to_big()),
      PactValue::Integer(_) => Err("Capability public inputs must be in the BN254 scalar field".to_owned()),
      _ => Err("Capability public inputs must be integers".to_owned()),
    })
    .collect::<Result<Vec<_>, _>>()?;

  let PactValue::Object(proof) = &v.proof else {
    return Err("Proof must be an object with exactly the fields vk and proof".to_owned());
  };
  if proof.len() != 2 {
    return Err("Proof must be an object with exactly the fields vk and proof".to_owned());
  }
  let vk_bytes = decode_zk_base64(proof.get("vk"), "vk", ZK_GROTH16_MAX_VK_BYTES)?;
  let proof_bytes = decode_zk_base64(proof.get("proof"), "proof", ZK_GROTH16_MAX_PROOF_BYTES)?;

  let actual_vk_hash = vk_hash(&vk_bytes);
  if actual_vk_hash != cap_vk_hash {
    return Err(format!(
      "Verifying key hash mismatch: expected {cap_vk_hash}, got {actual_vk_hash}"
    ));
  }
  match verify_groth16_bn254(&vk_bytes, &proof_bytes, &inputs) {
    Ok(true) => Ok(()),
    Ok(false) => Err("Groth16 BN254 proof verification failed".to_owned()),
    Err(err) => Err(format!("Invalid Groth16 BN254 proof inputs: {err}")),
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_api::SigCapability;

  use super::*;

  const ALL: &[&str] = &["allow", "hyperlane_v3_message", "signed_list"];

  fn verifier(name: &str, proof: &str, cap: &str, args: Vec<PactValue>) -> Verifier {
    Verifier {
      name: name.to_owned(),
      proof: PactValue::String(proof.into()),
      clist: vec![SigCapability {
        name: QualifiedName::parse(cap).expect("qualified"),
        args,
      }],
    }
  }

  #[test]
  fn allow_grants_the_capability_in_its_proof() {
    let s = |t: &str| PactValue::String(t.into());
    let ok = verifier("allow", r#"{"name":"m.CAP","args":["a"]}"#, "m.CAP", vec![s("a")]);
    assert_eq!(run(std::slice::from_ref(&ok), ALL, 150_000_000), Ok(100_000));
    assert_eq!(run(std::slice::from_ref(&ok), ALL, 150_500), Ok(99_500));
    let other = verifier("allow", r#"{"name":"m.CAP","args":["b"]}"#, "m.CAP", vec![s("a")]);
    assert_eq!(
      run(&[other], ALL, 1_000_000),
      Err("granted capability is not the one in the proof".to_owned())
    );
    assert_eq!(
      run(&[verifier("allow", "nope", "m.CAP", vec![])], ALL, 1_000_000),
      Err("argument was not a JSON-encoded capability: nope".to_owned())
    );
    assert_eq!(
      run(std::slice::from_ref(&ok), ALL, 50_000),
      Err("gas exhausted in verifier. attempted to charge 100 with only 50 remaining.".to_owned())
    );
    assert_eq!(
      run(
        &[verifier("signed_list_v2", "x", "m.CAP", vec![]), ok.clone()],
        ALL,
        1_000_000
      ),
      Err("verifier does not exist: signed_list_v2".to_owned())
    );
    assert_eq!(
      run(std::slice::from_ref(&ok), &["hyperlane_v3_message"], 1_000_000),
      Err("verifier does not exist: allow".to_owned())
    );
  }

  fn proof(json: &str) -> PactValue {
    PactValue::from_json(&Json::parse(json).expect("json")).expect("a value")
  }

  fn list(items: Vec<PactValue>) -> PactValue {
    PactValue::List(items.into())
  }

  fn s(t: &str) -> PactValue {
    PactValue::String(t.into())
  }

  fn plugin(name: &str, proof: PactValue, args: Vec<PactValue>) -> Verifier {
    Verifier {
      name: name.to_owned(),
      proof,
      clist: vec![SigCapability {
        name: QualifiedName::parse("free.m.K").expect("qualified"),
        args,
      }],
    }
  }

  const KEY: &str = "02fd7923740a775c95ce17e9bb7239ff9096689f70db9263a7efb9a9ad08e9fed7";
  const SIMPLE: &str = r#"[[{"0x":"faf3fd67e908cd840298a6f3523631716d4c8df06d69c9a32415f59eaa56825d"},{"0x":"e8a6bc590ed71a70e2507ad842a237cf55bbb751abb38fca61c0c83c4b07bd5f"}],"02fd7923740a775c95ce17e9bb7239ff9096689f70db9263a7efb9a9ad08e9fed7","db96110667579fd876c6b74d8fd848d29d0fb22f114c912202661010a27ef5087b3c9e33fc9af83e1f025e7d180612c7fc0c5f847a61e348dd35309855b29a44"]"#;

  /// Chainweb's `SignedListPluginTests`.
  #[test]
  fn signed_list_takes_chainwebs_vectors() {
    let run1 = |v: Verifier| run(&[v], ALL, 100_000_000);
    assert_eq!(
      run1(plugin("signed_list", proof(SIMPLE), vec![list(vec![]), s(KEY)])),
      Ok(650_000)
    );
    let nested = r#"[[[{"0x":"16f56a399856b1a6243f5b9afb3e523ea73294be4c95ef0a0000000066d97261"},"issue","finp2p","citi:102:d0c3eb56-0fff-4670-adfd-ad291a4314c3","finId","02fd7923740a775c95ce17e9bb7239ff9096689f70db9263a7efb9a9ad08e9fed7",1],{"0x":"e8a6bc590ed71a70e2507ad842a237cf55bbb751abb38fca61c0c83c4b07bd5f"}],"02fd7923740a775c95ce17e9bb7239ff9096689f70db9263a7efb9a9ad08e9fed7","db96110667579fd876c6b74d8fd848d29d0fb22f114c912202661010a27ef5087b3c9e33fc9af83e1f025e7d180612c7fc0c5f847a61e348dd35309855b29a44"]"#;
    let mut parts: Vec<PactValue> = [
      "issue",
      "finp2p",
      "citi:102:d0c3eb56-0fff-4670-adfd-ad291a4314c3",
      "finId",
      KEY,
    ]
    .into_iter()
    .map(s)
    .collect();
    parts.push(PactValue::Decimal(Decimal::parse("1.0").expect("decimal")));
    assert_eq!(
      run1(plugin(
        "signed_list",
        proof(nested),
        vec![list(vec![list(parts)]), s(KEY)]
      )),
      Ok(650_000)
    );
    assert_eq!(
      run1(plugin("signed_list", proof(r#"["bad_data"]"#), vec![])),
      Err("Capability args must be: (list, pubKey)".to_owned())
    );
    assert_eq!(
      run1(plugin(
        "signed_list",
        proof(SIMPLE),
        vec![list(vec![s("wrong")]), s("invalid")]
      )),
      Err("Capability arguments do not match proof data".to_owned())
    );
    let bad = SIMPLE.replace("b29a44", "b29a45");
    assert_eq!(
      run1(plugin("signed_list", proof(&bad), vec![list(vec![]), s(KEY)])),
      Err("Signature verification failed".to_owned())
    );
  }

  const MESSAGE_BODY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAHsABHsicHJlZCI6ICJrZXlzLWFsbCIsICJrZXlzIjpbImRhMWEzMzliZDgyZDJjMmU5MTgwNjI2YTAwZGMwNDMyNzVkZWIzYWJhYmIyN2I1NzM4YWJmNmI5ZGNlZThkYjYiXX0";
  const SENDER: &str = "AAAAAAAAAAAAAAAAf6k4W-ECrD6sKXSD3WIz1is-FJY";
  const RECIPIENT: &str = "AAAAAAAAAADpgrOqkM0BOY-FQnNzkDXuYlsVcf50GRU";
  const VALID_SIGNER: &str = "0x2bd2e3ba4861fae19d87cd77f8557bbad8e92d23";
  const VALID_SIGNATURE: &str = "fabe80dd5bf4440e5e7fbc3cdf12325df9c00beb1281c5ddf12e77177046790c49f531ccebb29ba9c9664a581ed1870873850e0cf0c231b779e21f48a1d0dcea1b";
  const PROOF: &str = "0000000000000000000000000000000000000000000000000000000000000000ad3228b676f7d3cd4284a5443f17f1962b36e491b30a40b2405849e597ba5fb5b4c11951957c6f8f642c4af61cd6b24640fec6dc7fc607ee8206a99e92410d3021ddb9a356815c3fac1026b6dec5df3124afbadb485c9ba5a3e3398a04b7ba85e58769b32a1beaf1ea27375a44095a0d1fb664ce2dd358e7fcbfb78c26a193440eb01ebfc9ed27500cd4dfc979272d1f0913cc9f66540d7e8005811109e1cf2d887c22bd8750d34016ac3c66b5ff102dacdd73f6b014e710b51e8022af9a1968ffd70157e48063fc33c97a050f7f640233bf646cc98d9524c6b92bcf3ab56f839867cc5f7f196b93bae1e27e6320742445d290f2263827498b54fec539f756afcefad4e508c098b9a7e1d8feb19955fb02ba9675585078710969d3440f5054e0f9dc3e7fe016e050eff260334f18a5d4fe391d82092319f5964f2e2eb7c1c3a5f8b13a49e282f609c317a833fb8d976d11517c571d1221a265d25af778ecf8923490c6ceeb450aecdc82e28293031d10c7d73bf85e57bf041a97360aa2c5d99cc1df82d9c4b87413eae2ef048f94b4d3554cea73d92b0f7af96e0271c691e2bb5c67add7c6caf302256adedf7ab114da0acfe870d449a3a489f781d659e8beccda7bce9f4e8618b6bd2f4132ce798cdc7a60e7e1460a7299e3c6342a579626d22733e50f526ec2fa19a22b31e8ed50f23cd1fdf94c9154ed3a7609a2f1ff981fe1d3b5c807b281e4683cc6d6315cf95b9ade8641defcb32372f1c126e398ef7a5a2dce0a8a7f68bb74560f8f71837c2c2ebbcbf7fffb42ae1896f13f7c7479a0b46a28b6f55540f89444f63de0378e3d121be09e06cc9ded1c20e65876d36aa0c65e9645644786b620e2dd2ad648ddfcbf4a7e5b1a3a4ecfe7f64667a3f0b7e2f4418588ed35a2458cffeb39b93d26f18d2ab13bdce6aee58e7b99359ec2dfd95a9c16dc00d6ef18b7933a6f8dc65ccb55667138776f7dea101070dc8796e3774df84f40ae0c8229d0d6069e5c8f39a7c299677a09d367fc7b05e3bc380ee652cdc72595f74c7b1043d0e1ffbab734648c838dfb0527d971b602bc216c9619ef0abf5ac974a1ed57f4050aa510dd9c74f508277b39d7973bb2dfccc5eeb0618db8cd74046ff337f0a7bf2c8e03e10f642c1886798d71806ab1e888d9e5ee87d0838c5655cb21c6cb83313b5a631175dff4963772cce9108188b34ac87c81c41e662ee4dd2dd7b2bc707961b1e646c4047669dcb6584f0d8d770daf5d7e7deb2e388ab20e2573d171a88108e79d820e98f26c0b84aa8b2f4aa4968dbb818ea32293237c50ba75ee485f4c22adf2f741400bdf8d6a9cc7df7ecae576221665d7358448818bb4ae4562849e949e17ac16e0be16688e156b5cf15e098c627c0056a9";

  fn b64(t: &str) -> Vec<u8> {
    decode_base64url(t.as_bytes()).expect("base64url")
  }

  /// Chainweb's `HyperlanePluginTests` message: version 3, nonce 0, from
  /// domain 31337 to 626, carrying a token message.
  fn hyperlane_message_bytes() -> Vec<u8> {
    let mut m = vec![3u8];
    m.extend_from_slice(&0u32.to_be_bytes());
    m.extend_from_slice(&31337u32.to_be_bytes());
    m.extend(b64(SENDER));
    m.extend_from_slice(&626u32.to_be_bytes());
    m.extend(b64(RECIPIENT));
    m.extend(b64(MESSAGE_BODY));
    m
  }

  fn hyperlane(merkle_proof: &[u8], sigs: &[&str], signers: &[&str], threshold: i64) -> Verifier {
    let message = hyperlane_message_bytes();
    let id = keccak256(&message);
    let mut metadata = vec![0u8; 12];
    metadata.extend(hex("2e234dae75c793f67a35089c9d99245e1c58470b").expect("hex"));
    metadata.extend_from_slice(&0u32.to_be_bytes());
    metadata.extend_from_slice(&id);
    metadata.extend_from_slice(merkle_proof);
    metadata.extend_from_slice(&0u32.to_be_bytes());
    for sig in sigs {
      metadata.extend(hex(sig).expect("hex"));
    }
    let int = |i: i64| PactValue::Integer(Integer::from(i));
    let object = PactValue::Object(std::sync::Arc::new(kda_pact_value::Object::from_fields(
      [
        ("version", int(3)),
        ("nonce", int(0)),
        ("originDomain", int(31337)),
        ("destinationDomain", int(626)),
        ("sender", s(SENDER)),
        ("recipient", s(RECIPIENT)),
        ("messageBody", s(MESSAGE_BODY)),
      ]
      .into_iter()
      .map(|(k, v)| (kda_pact_value::Field(k.into()), v)),
    )));
    plugin(
      "hyperlane_v3_message",
      list(vec![s(&encode_base64url(&message)), s(&encode_base64url(&metadata))]),
      vec![
        s(&encode_base64url(&id)),
        object,
        list(signers.iter().map(|t| s(t)).collect()),
        int(threshold),
      ],
    )
  }

  /// Chainweb's `HyperlanePluginTests` for the message plugin.
  #[test]
  fn hyperlane_message_takes_chainwebs_vectors() {
    let proof = hex(PROOF).expect("hex");
    let run1 = |v: Verifier| run(&[v], ALL, 100_000_000);
    assert_eq!(
      run1(hyperlane(&proof, &[VALID_SIGNATURE], &[VALID_SIGNER], 1)),
      Ok((5 + 5 + 18 + 16250) * 1000)
    );
    assert_eq!(
      run1(hyperlane(&proof, &[VALID_SIGNATURE], &["wrongSigner", VALID_SIGNER], 1)),
      Ok((5 + 5 + 18 + 16250) * 1000)
    );
    assert_eq!(
      run1(hyperlane(&proof, &[], &[], 0)),
      Err("Threshold should be greater than 0".to_owned())
    );
    assert_eq!(
      run1(hyperlane(&proof, &[VALID_SIGNATURE], &["wrongSigner"], 1)),
      Err("Verification failed".to_owned())
    );
    assert_eq!(
      run1(hyperlane(&proof, &[], &["wrongSigner"], 1)),
      Err("The number of signatures can't be less than threshold".to_owned())
    );
    assert_eq!(
      run1(hyperlane(
        &proof,
        &[VALID_SIGNATURE, VALID_SIGNATURE],
        &[VALID_SIGNER],
        2
      )),
      Err("Verification failed".to_owned())
    );
    assert_eq!(
      run1(hyperlane(
        &proof,
        &[VALID_SIGNATURE, VALID_SIGNATURE],
        &["wrongSigner", VALID_SIGNER, "wrongSigner"],
        2
      )),
      Err("Verification failed".to_owned())
    );
    let mut wrong = proof.clone();
    wrong[31] = 0x19;
    assert_eq!(
      run1(hyperlane(&wrong, &[VALID_SIGNATURE], &[VALID_SIGNER], 1)),
      Err("Verification failed".to_owned())
    );
    let mut bad_id = hyperlane(&proof, &[VALID_SIGNATURE], &[VALID_SIGNER], 1);
    bad_id.clist[0].args[0] = s("x");
    assert_eq!(
      run1(bad_id),
      Err(format!(
        "Invalid message id. Expected: PLiteral (LString {{_lString = \"{}\"}}) but got PLiteral (LString {{_lString = \"x\"}})",
        encode_base64url(&keccak256(&hyperlane_message_bytes()))
      ))
    );
  }

  const ZK_PLUGINS: &[&str] = &["allow", "hyperlane_v3_message", "signed_list", "zk_groth16_bn254_v1"];
  const ZK_SMALL_VK: &str = "eOD_q4ZrOph2vQG47MZvy4aTYnf0JVOadY270y4rBxfTnP6R39IgC4PKadyZxvIH_6PYFU5hsvxgs_apVhG7EojOxe39HL_-hDGv6y1YBfzH-Hd0IHMIkomL8hdaUYui9wWpchUVzWQn--UduURiMSTR6_o1lgR13KnMp_NmrSPRl5BSrgqDqy5tuyfUNzzuTAnMilg5EfVWjIpp8NqegJiAH7TBmeIW_0mPjVW1AoC3y9ydcyl7ZxkxHbZno1EMLJxJrk4WpPG_M7lZMnodcLwVsrVLUIvtRzv_pbtxcCIDAAAAaAGFAENtNxu_89SzI6s-2UXErh57FsRSssFp2jkPMqXeS76JTwsM50hnZWZ7KWOMn4Vcdin8Z07ScjVPnjZ8i2W8Ht843-rqAGYQ7_OWmLfEEElcQ5cJ9nXVQfNJw3Ej";
  const ZK_SMALL_PROOF: &str = "Hx5K6l9LY7tPtQyR1oni0DoephnebgKnirPN8aRTdwQ79AF5CbUS6VYMbamOGf07ezUnytQYjzmUSAUMjy_3HIyChSGH1ANlA8DaswRMpXsbsd01kd8LejB-LObHTDyBga3BBRMOUkXOVfW6mmMVxk-VwKpEN6B3yfINUa4kry4";
  const ZK_SMALL_VK_HASH: &str = "8h4epCVx1KYmNg4AkVLkXyF-SHYdcSy4W01SFxSoZNU";

  const ZK_LARGE_VK: &str = "eOD_q4ZrOph2vQG47MZvy4aTYnf0JVOadY270y4rBxfTnP6R39IgC4PKadyZxvIH_6PYFU5hsvxgs_apVhG7EojOxe39HL_-hDGv6y1YBfzH-Hd0IHMIkomL8hdaUYui9wWpchUVzWQn--UduURiMSTR6_o1lgR13KnMp_NmrSPRl5BSrgqDqy5tuyfUNzzuTAnMilg5EfVWjIpp8NqegJiAH7TBmeIW_0mPjVW1AoC3y9ydcyl7ZxkxHbZno1EMLJxJrk4WpPG_M7lZMnodcLwVsrVLUIvtRzv_pbtxcCIfAAAAaAGFAENtNxu_89SzI6s-2UXErh57FsRSssFp2jkPMqXeS76JTwsM50hnZWZ7KWOMn4Vcdin8Z07ScjVPnjZ8i2W8Ht843-rqAGYQ7_OWmLfEEElcQ5cJ9nXVQfNJw3Ejb9OG9_b97Ae__lsFwn24sIP2JARNUFk0jRO8Dw5cfI0Cra3O3aCtDU6xSaju-ssICDPsmPKK9uHudUXcDWCFDPPAvD8_-2EHKMBaGkrJagUq1xmahGaboJ_PyyIM9m4gibOpU3-JsmNlsslvmR701PXGm0ZyyetrTWF74vU7AxdRyCsA0bfAn7AmZfPk2Vr3ZgEEjRG0yZqr0YwcRyzTpZy1ZBQ63bhI9_kSgS75_LAIH9rUTYKk8GTB5Jla7kQCYCfbIOcWFmWBN1KC5ZtwTIm3iJE-tcDqVrOYpQHESAuLpvrHZJnSnT9Q3nLNrfjQ6y-eJEwIoQb9w4iDdG2OJKA6Qojsg1b_XCdgbF5sCjnE13fwdz6v52G80NmwWB2iX7gPiw1L-P3kox7TSJ8JzvQDXaxsEiExAQoY7YQ-zS8un2GzkYxSP3wdeY47ht_gRqmjSDDbfSYWSiTRnCh0LfT4gYN_I9drM_oO_ZKoWY5ElDvh7Z5b545dizFw3nCAhaS8OiFyFP9niNtd5TNFkqsb29d266-PNqjOdj6HORvbEXmWutdUrllFxqsW-d502ESLLco_Y9k-8hoeOiWUjBtRaSL0_tx265QIUuzoAvRj6s99O3AXBUzClz-6q0-pOLOSG5CQu2tLYZugvk_sHsGOr3fOJbweew-_MWzxz68G1zRGJ_haSEiFE5sCHPq_A4N0ZaSgnlml0nc5pmcAljyFrb2ToH5nO_2_oqRYH2R2qVKheeO_y_SmdxIl-rSUSbXsP9--sUcXUaniOdBY7xPynrqDQkIr0K6z56WGlCJ7JeRrUajsc71MAXSRRk7U4I_wZQXaE8w1zC0XcBvFjZ_uv1un-691dRlL4iTa_yqfRzNLfrkEL9--TIk6BpAcpTMeFGmdXxU1xs1W98Vj6TjJGmD7BHYq_dvGe0kYxxYu4pJ1hZ4_uAbtBHNMUUsc7c0IWNw3s6xSpAWASMbVmhPcvXYEvLq0UGPLmb00k4PzodqXFZP3frT3ZRrFJMAeWr5AEdRI31ScFq1Nhe6gl6unrW60PdZCAy9jbcGMFw1XUa8IBJ7PNSdox6-Ijr23DH7gsEE8Lzoe-Ray4zSHq9y7wRTgPgsBn7jYHknoPhxyik1MnlVTxvmjUvxOayakBq_FjP1FcT7W9T0e9e2-8tsXF3GdHPwMOHDslgB_oac";
  const ZK_LARGE_PROOF: &str = "Hx5K6l9LY7tPtQyR1oni0DoephnebgKnirPN8aRTdwQ79AF5CbUS6VYMbamOGf07ezUnytQYjzmUSAUMjy_3HIyChSGH1ANlA8DaswRMpXsbsd01kd8LejB-LObHTDyBXyWM7qzEmHL1FpZ5h531OEhMXRXQRNETWRwhOUZJ36g";
  const ZK_LARGE_VK_HASH: &str = "ckWz0E49Cc6YszNigCveEkDpjhSeImQfUe1TRDonDDw";

  use kda_pact_crypto::encode_base64url_padded;

  fn zk_proof(fields: &[(&str, PactValue)]) -> PactValue {
    PactValue::Object(std::sync::Arc::new(kda_pact_value::Object::from_fields(
      fields
        .iter()
        .map(|(k, v)| (kda_pact_value::Field((*k).into()), v.clone())),
    )))
  }

  fn ints(inputs: &[Integer]) -> PactValue {
    list(inputs.iter().cloned().map(PactValue::Integer).collect())
  }

  fn zk_verifier(vk_b64: &str, proof_b64: &str, inputs: &[Integer], cap_vk_hash: &str) -> Verifier {
    plugin(
      "zk_groth16_bn254_v1",
      zk_proof(&[("vk", s(vk_b64)), ("proof", s(proof_b64))]),
      vec![s(cap_vk_hash), ints(inputs)],
    )
  }

  fn small_inputs() -> [Integer; 2] {
    [Integer::from(42i64), Integer::from(1337i64)]
  }

  fn big(text: &str) -> Integer {
    Integer::parse(text).expect("integer")
  }

  #[test]
  fn zk_groth16_bn254_verifies_and_charges_per_public_input() {
    let small = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &small_inputs(), ZK_SMALL_VK_HASH);
    assert_eq!(
      run(std::slice::from_ref(&small), ZK_PLUGINS, 100_000_000),
      Ok(2_700_000)
    );
    let large_inputs: Vec<Integer> = (1i64..=30).map(Integer::from).collect();
    let large = zk_verifier(ZK_LARGE_VK, ZK_LARGE_PROOF, &large_inputs, ZK_LARGE_VK_HASH);
    assert_eq!(run(&[large], ZK_PLUGINS, 100_000_000), Ok(5_500_000));
    assert_eq!(
      run(&[small], ALL, 100_000_000),
      Err("verifier does not exist: zk_groth16_bn254_v1".to_owned())
    );
  }

  #[test]
  fn zk_groth16_bn254_gas_edges() {
    let small = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &small_inputs(), ZK_SMALL_VK_HASH);
    assert_eq!(run(std::slice::from_ref(&small), ZK_PLUGINS, 2_700_000), Ok(2_700_000));
    assert_eq!(run(std::slice::from_ref(&small), ZK_PLUGINS, 2_699_001), Ok(2_699_001));
    assert_eq!(
      run(std::slice::from_ref(&small), ZK_PLUGINS, 2_699_000),
      Err("gas exhausted in verifier. attempted to charge 200 with only 199 remaining.".to_owned())
    );
    let garbage = plugin("zk_groth16_bn254_v1", s("not an object"), vec![]);
    assert_eq!(
      run(std::slice::from_ref(&garbage), ZK_PLUGINS, 2_499_000),
      Err("gas exhausted in verifier. attempted to charge 2500 with only 2499 remaining.".to_owned())
    );
    assert_eq!(
      run(&[garbage], ZK_PLUGINS, 2_500_000),
      Err("Capability args must be: (vk-hash:string, public-inputs:[integer])".to_owned())
    );
    let most: Vec<Integer> = vec![Integer::from(1i64); ZK_GROTH16_MAX_PUBLIC_INPUTS];
    let costly = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &most, ZK_SMALL_VK_HASH);
    assert_eq!(
      run(&[costly], ZK_PLUGINS, 10_000_000),
      Err("gas exhausted in verifier. attempted to charge 204800 with only 7500 remaining.".to_owned())
    );
    let too_many: Vec<Integer> = vec![Integer::from(1i64); ZK_GROTH16_MAX_PUBLIC_INPUTS + 1];
    let oversized = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &too_many, ZK_SMALL_VK_HASH);
    assert_eq!(
      run(&[oversized], ZK_PLUGINS, 1_000_000_000),
      Err("Too many public inputs in capability".to_owned())
    );
  }

  #[test]
  fn zk_groth16_bn254_takes_one_encoding_of_a_proof() {
    let shape = "Proof must be an object with exactly the fields vk and proof";
    let with = |proof: PactValue| {
      run(
        &[plugin(
          "zk_groth16_bn254_v1",
          proof,
          vec![s(ZK_SMALL_VK_HASH), ints(&small_inputs())],
        )],
        ZK_PLUGINS,
        100_000_000,
      )
    };
    let json = format!(r#"{{"vk":"{ZK_SMALL_VK}","proof":"{ZK_SMALL_PROOF}"}}"#);
    assert_eq!(with(s(&json)), Err(shape.to_owned()));
    assert_eq!(
      with(zk_proof(&[
        ("vk", s(ZK_SMALL_VK)),
        ("proof", s(ZK_SMALL_PROOF)),
        ("public-inputs", ints(&small_inputs())),
      ])),
      Err(shape.to_owned())
    );
    assert_eq!(
      with(zk_proof(&[("vk", s(ZK_SMALL_VK)), ("proofs", s(ZK_SMALL_PROOF))])),
      Err("Proof field proof must be a string".to_owned())
    );
    assert_eq!(
      with(zk_proof(&[("vk", ints(&small_inputs())), ("proof", s(ZK_SMALL_PROOF))])),
      Err("Proof field vk must be a string".to_owned())
    );
    let padded = encode_base64url_padded(&decode_base64url(ZK_SMALL_PROOF.as_bytes()).expect("proof"));
    assert!(padded.ends_with('='));
    assert_eq!(
      with(zk_proof(&[("vk", s(ZK_SMALL_VK)), ("proof", s(&padded))])),
      Err("proof must be unpadded base64url".to_owned())
    );
    let standard = ZK_SMALL_VK.replace('-', "+").replace('_', "/");
    assert_ne!(standard, ZK_SMALL_VK);
    assert_eq!(
      with(zk_proof(&[("vk", s(&standard)), ("proof", s(ZK_SMALL_PROOF))])),
      Err("vk must be unpadded base64url".to_owned())
    );
    let loose = format!("{}5", ZK_SMALL_PROOF.strip_suffix('4').expect("ends in 4"));
    assert_eq!(
      with(zk_proof(&[("vk", s(ZK_SMALL_VK)), ("proof", s(&loose))])),
      Err("proof must be unpadded base64url".to_owned())
    );
  }

  #[test]
  fn zk_groth16_bn254_rejects_security_violations() {
    let inputs = small_inputs();
    let fails = |v: Verifier| run(&[v], ZK_PLUGINS, 100_000_000);

    let hash_err = fails(zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &inputs, "wrong-vk-hash"));
    assert_eq!(
      hash_err,
      Err(format!(
        "Verifying key hash mismatch: expected wrong-vk-hash, got {ZK_SMALL_VK_HASH}"
      ))
    );
    assert_eq!(
      fails(zk_verifier(ZK_LARGE_VK, ZK_LARGE_PROOF, &inputs, ZK_SMALL_VK_HASH)),
      Err(format!(
        "Verifying key hash mismatch: expected {ZK_SMALL_VK_HASH}, got {ZK_LARGE_VK_HASH}"
      ))
    );

    let mut empty_caps = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &inputs, ZK_SMALL_VK_HASH);
    empty_caps.clist.clear();
    assert_eq!(fails(empty_caps), Err("Expected exactly one capability".to_owned()));
    let mut two_caps = zk_verifier(ZK_SMALL_VK, ZK_SMALL_PROOF, &inputs, ZK_SMALL_VK_HASH);
    let dup = two_caps.clist[0].clone();
    two_caps.clist.push(dup);
    assert_eq!(fails(two_caps), Err("Expected exactly one capability".to_owned()));
    let wrong_shape = plugin(
      "zk_groth16_bn254_v1",
      zk_proof(&[("vk", s(ZK_SMALL_VK)), ("proof", s(ZK_SMALL_PROOF))]),
      vec![s(ZK_SMALL_VK_HASH), s("42")],
    );
    assert_eq!(
      fails(wrong_shape),
      Err("Capability args must be: (vk-hash:string, public-inputs:[integer])".to_owned())
    );
    let not_ints = plugin(
      "zk_groth16_bn254_v1",
      zk_proof(&[("vk", s(ZK_SMALL_VK)), ("proof", s(ZK_SMALL_PROOF))]),
      vec![s(ZK_SMALL_VK_HASH), list(vec![s("42"), s("1337")])],
    );
    assert_eq!(
      fails(not_ints),
      Err("Capability public inputs must be integers".to_owned())
    );

    let oversized_vk = encode_base64url(&vec![0u8; ZK_GROTH16_MAX_VK_BYTES + 1]);
    assert_eq!(
      fails(zk_verifier(&oversized_vk, ZK_SMALL_PROOF, &inputs, ZK_SMALL_VK_HASH)),
      Err(format!("vk exceeds maximum size of {ZK_GROTH16_MAX_VK_BYTES} bytes"))
    );
    let oversized_proof = encode_base64url(&[0u8; ZK_GROTH16_MAX_PROOF_BYTES + 1]);
    assert_eq!(
      fails(zk_verifier(ZK_SMALL_VK, &oversized_proof, &inputs, ZK_SMALL_VK_HASH)),
      Err(format!(
        "proof exceeds maximum size of {ZK_GROTH16_MAX_PROOF_BYTES} bytes"
      ))
    );
    let short_proof = encode_base64url(&[0u8; ZK_GROTH16_MAX_PROOF_BYTES - 1]);
    assert_eq!(
      fails(zk_verifier(ZK_SMALL_VK, &short_proof, &inputs, ZK_SMALL_VK_HASH)),
      Err("Invalid Groth16 BN254 proof inputs: invalid Groth16 BN254 encoding".to_owned())
    );
  }

  #[test]
  fn zk_groth16_bn254_rejects_inputs_and_points_outside_the_groups() {
    let inputs = small_inputs();
    let fails = |v: Verifier| run(&[v], ZK_PLUGINS, 100_000_000);
    let r = "21888242871839275222246405745257275088548364400416034343698204186575808495617";
    let r_plus_42 = "21888242871839275222246405745257275088548364400416034343698204186575808495659";
    for (first, index) in [(big(r_plus_42), 0), (big(r), 0), (Integer::from(-42i64), 0)] {
      assert_eq!(
        fails(zk_verifier(
          ZK_SMALL_VK,
          ZK_SMALL_PROOF,
          &[first, Integer::from(1337i64)],
          ZK_SMALL_VK_HASH
        )),
        Err(format!(
          "Invalid Groth16 BN254 proof inputs: public input at index {index} is outside canonical BN254 scalar field"
        ))
      );
    }
    let two_to_254 = big("28948022309329048855892746252171976963317496166410141009864396001978282409984");
    assert_eq!(
      fails(zk_verifier(
        ZK_SMALL_VK,
        ZK_SMALL_PROOF,
        &[two_to_254, Integer::from(1337i64)],
        ZK_SMALL_VK_HASH
      )),
      Err("Capability public inputs must be in the BN254 scalar field".to_owned())
    );
    assert_eq!(
      fails(zk_verifier(
        ZK_SMALL_VK,
        ZK_SMALL_PROOF,
        &[Integer::from(42i64)],
        ZK_SMALL_VK_HASH
      )),
      Err("Invalid Groth16 BN254 proof inputs: public input count mismatch: expected 2, got 1".to_owned())
    );

    assert_eq!(
      fails(zk_verifier(
        ZK_SMALL_VK,
        ZK_SMALL_PROOF,
        &[Integer::from(42i64), Integer::from(1338i64)],
        ZK_SMALL_VK_HASH
      )),
      Err("Groth16 BN254 proof verification failed".to_owned())
    );

    let mut proof = decode_base64url(ZK_SMALL_PROOF.as_bytes()).expect("proof");
    proof[..32].fill(0);
    proof[31] = 0x40;
    assert_eq!(
      fails(zk_verifier(
        ZK_SMALL_VK,
        &encode_base64url(&proof),
        &inputs,
        ZK_SMALL_VK_HASH
      )),
      Err("Invalid Groth16 BN254 proof inputs: unexpected point at infinity in Groth16 BN254 inputs".to_owned())
    );
    proof[31] = 0xc0;
    assert_eq!(
      fails(zk_verifier(
        ZK_SMALL_VK,
        &encode_base64url(&proof),
        &inputs,
        ZK_SMALL_VK_HASH
      )),
      Err("Invalid Groth16 BN254 proof inputs: invalid Groth16 BN254 encoding".to_owned())
    );
  }
}
