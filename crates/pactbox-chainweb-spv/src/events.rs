//! Events proofs, `/spv2`'s `events` subject: the Pact events of one
//! command's output, in a Merkle tree of every command's events in the
//! block, compact enough to check in Solidity. The tree is not part of the
//! chain, so a proof's root has to be trusted by other means.
//!
//! The encoding takes only strings, integers and decimals within 256 bits.
//! Chainweb reads the outputs with Pact 4's decoders, which read every
//! module reference Pact 5 writes as naming its interfaces, which the
//! encoding refuses. Anything else fails the whole block's tree, named as
//! Haskell shows the Pact 4 value.

use std::fmt;

use pactbox_api::CommandResult;
use pactbox_chainweb_payload::BlockOutputs;
use pactbox_chainweb_payload::merkle::{MerkleHash, MerkleNode, MerkleProof, MerkleTree, tag, tagged};
use pactbox_crypto::{PactHash, encode_base64url};
use pactbox_num::{Decimal, Integer};
use pactbox_value::json::string;
use pactbox_value::{PactValue, show};

/// Why a block's events proof could not be made, as Chainweb shows the
/// exception.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventsError {
  /// An output that does not decode as a command result.
  Decode(String),
  /// The command is not in the block.
  NotFound(PactHash),
  /// A parameter the encoding does not take, as Haskell shows the Pact 4
  /// value.
  UnsupportedValue(String),
  /// A module reference, which Pact 4 reads as naming its interfaces.
  ModRefWithSpec(String),
  IntegerOutOfBounds(Integer),
  DecimalOutOfBounds(Decimal),
}

impl fmt::Display for EventsError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Decode(e) => write!(f, "DecodeException {}", show::string(e)),
      Self::NotFound(k) => write!(f, "RequestKeyNotFoundException \"{k}\""),
      Self::UnsupportedValue(v) => write!(f, "UnsupportedPactValueException ({v})"),
      Self::ModRefWithSpec(name) => write!(f, "UnsupportedModRefWithSpec {}", show::string(name)),
      Self::IntegerOutOfBounds(i) if i.signum() < 0 => write!(f, "IntegerOutOfBoundsException ({i})"),
      Self::IntegerOutOfBounds(i) => write!(f, "IntegerOutOfBoundsException {i}"),
      Self::DecimalOutOfBounds(d) => write!(f, "DecimalOutOfBoundsException {d}"),
    }
  }
}

impl std::error::Error for EventsError {}

/// A proof that a command's events are the item at its position in the
/// block's events tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventsProof {
  pub algorithm: MerkleHash,
  pub proof: MerkleProof,
}

impl EventsProof {
  /// `PayloadProof`'s JSON: `{"rootType":"blockEvents","object":<b64>,
  /// "subject":{"input":<b64>},"algorithm":<name>}`.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::from("{\"rootType\":\"blockEvents\",\"object\":");
    string(&mut out, &encode_base64url(self.proof.object()));
    out.push_str(",\"subject\":{");
    match &self.proof.subject {
      MerkleNode::Input(bytes) => {
        out.push_str("\"input\":");
        string(&mut out, &encode_base64url(bytes));
      },
      MerkleNode::Tree(root) => {
        out.push_str("\"tree\":");
        string(&mut out, &encode_base64url(root));
      },
    }
    out.push_str("},\"algorithm\":");
    string(&mut out, self.algorithm.name());
    out.push('}');
    out
  }
}

/// The proof of the events of the command `key` among `outputs`' commands,
/// in a tree built with `algorithm`.
///
/// # Errors
///
/// An output that does not decode, the command not among them, or a
/// parameter of any command's events the encoding does not take.
pub fn events_proof(outputs: &BlockOutputs, key: &PactHash, algorithm: MerkleHash) -> Result<EventsProof, EventsError> {
  let results = outputs
    .outputs
    .iter()
    .map(|o| CommandResult::from_json(o).map_err(|e| EventsError::Decode(e.to_string())))
    .collect::<Result<Vec<_>, _>>()?;
  let position = results
    .iter()
    .position(|r| r.req_key.as_bytes() == key.as_bytes())
    .ok_or(EventsError::NotFound(*key))?;
  let items = results
    .iter()
    .map(|r| encode(r).map(|bytes| tagged(tag::OUTPUT_EVENTS, &bytes)))
    .collect::<Result<Vec<_>, _>>()?;
  let tree = MerkleTree::with_hash(algorithm, &items);
  let subject = items[position].clone();
  let proof = tree
    .proof(subject, position)
    .map_err(|e| EventsError::Decode(e.to_string()))?;
  Ok(EventsProof { algorithm, proof })
}

/// `encodeOutputEvents`: the request key, then each event's name, module,
/// module hash and parameters, every length and count a little-endian
/// `u32`.
fn encode(result: &CommandResult) -> Result<Vec<u8>, EventsError> {
  let mut out = Vec::new();
  bytes(&mut out, result.req_key.as_bytes());
  count(&mut out, result.events.len());
  for e in &result.events {
    bytes(&mut out, e.name.as_bytes());
    bytes(&mut out, e.module.to_string().as_bytes());
    bytes(&mut out, &e.module_hash.0.0);
    count(&mut out, e.params.len());
    for p in &e.params {
      param(&mut out, p)?;
    }
  }
  Ok(out)
}

fn count(out: &mut Vec<u8>, n: usize) {
  out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
}

fn bytes(out: &mut Vec<u8>, b: &[u8]) {
  count(out, b.len());
  out.extend_from_slice(b);
}

fn param(out: &mut Vec<u8>, p: &PactValue) -> Result<(), EventsError> {
  match p {
    PactValue::String(s) => {
      out.push(0);
      bytes(out, s.as_bytes());
    },
    PactValue::Integer(i) => {
      out.push(1);
      int256(out, i)?;
    },
    PactValue::Decimal(d) => {
      out.push(2);
      if d.places() > 18 {
        return Err(EventsError::DecimalOutOfBounds(d.clone()));
      }
      int256(out, &(d.mantissa() * &Integer::ten_pow(u32::from(18 - d.places()))))?;
    },
    PactValue::ModRef(m) => return Err(EventsError::ModRefWithSpec(m.module.to_string())),
    other => return Err(EventsError::UnsupportedValue(show::legacy_pact_value(other))),
  }
  Ok(())
}

/// A signed 256-bit integer, two's complement, little-endian.
fn int256(out: &mut Vec<u8>, i: &Integer) -> Result<(), EventsError> {
  let bound = Integer::from(2).pow(255);
  if *i >= bound || *i < -&bound {
    return Err(EventsError::IntegerOutOfBounds(i.clone()));
  }
  let mut rest = if i.signum() < 0 {
    &(&bound + &bound) + i
  } else {
    i.clone()
  };
  let byte = Integer::from(256);
  for _ in 0..32 {
    let (q, r) = rest.quot_rem(&byte).unwrap_or_default();
    out.push(u8::try_from(r.to_i64().unwrap_or(0)).unwrap_or(0));
    rest = q;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn integers_are_256_bit_twos_complement_little_endian() {
    let encode = |i: &Integer| {
      let mut out = Vec::new();
      int256(&mut out, i).map(|()| out)
    };
    assert_eq!(encode(&Integer::from(-1)), Ok(vec![0xff; 32]));
    assert_eq!(encode(&Integer::from(258)).map(|b| b[..3].to_vec()), Ok(vec![2, 1, 0]));
    let bound = Integer::from(2).pow(255);
    let mut least = vec![0; 31];
    least.push(0x80);
    assert_eq!(encode(&-&bound), Ok(least));
    assert_eq!(encode(&bound), Err(EventsError::IntegerOutOfBounds(bound.clone())));
    assert_eq!(
      EventsError::IntegerOutOfBounds(-&(&bound + &bound)).to_string(),
      format!("IntegerOutOfBoundsException ({})", -&(&bound + &bound))
    );
  }
}
