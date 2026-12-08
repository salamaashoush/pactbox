//! Chainweb's SPV: transaction output proofs, as `/spv` returns them and
//! as `verify-spv "TXOUT"` and cross-chain continuations redeem them;
//! events proofs, as `/spv2` returns them ([`events_proof`]); and Ethereum
//! receipt proofs, as `/spv/eth` returns them ([`eth`]). Pact 5 redeems
//! only output proofs.
//!
//! A proof runs from a command's output, tagged, through its block's
//! outputs tree, payload tree and header tree, up the source chain and
//! across adjacent-parent links to a header on the target chain. Verifying
//! it computes that header's hash and asks the target chain whether the
//! header is in its history (a header oracle); the subject is then the
//! output's bytes, the command result's JSON.

mod build;
pub mod eth;
mod events;

use std::fmt;
use std::sync::Arc;

use pactbox_api::CommandResult;
use pactbox_crypto::{PactHash, decode_base64url, encode_base64url};
use pactbox_db::DefPactExec;
use pactbox_value::json::{Json, decimal_from_number, string};
use pactbox_value::{Object, PactValue, Text};

use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_payload::merkle::{MerkleError, MerkleNode, MerkleProof};
use pactbox_chainweb_payload::output_bytes;
use pactbox_chainweb_version::ChainId;

pub use build::{ProofSource, output_proof};
pub use events::{EventsError, EventsProof, events_proof};

const ALGORITHM: &str = "SHA512t_256";

/// `TransactionOutputProof SHA512t_256`: the chain the proof is for and
/// the Merkle proof from the output to a header on that chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputProof {
  pub chain: ChainId,
  pub proof: MerkleProof,
}

impl OutputProof {
  /// Chainweb's JSON: `{"chain":<n>,"object":<b64>,"subject":{"input":<b64>},"algorithm":"SHA512t_256"}`.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    out.push_str("{\"chain\":");
    out.push_str(&self.chain.to_string());
    out.push_str(",\"object\":");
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
    string(&mut out, ALGORITHM);
    out.push('}');
    out
  }

  /// What `/spv` returns: the JSON, as unpadded base64url.
  #[must_use]
  pub fn to_base64(&self) -> String {
    encode_base64url(self.to_json().as_bytes())
  }

  #[must_use]
  pub fn from_json(j: &Json) -> Option<Self> {
    if j.get("algorithm")?.as_str()? != ALGORITHM {
      return None;
    }
    let chain = match j.get("chain")? {
      Json::Number(n) => {
        let d = decimal_from_number(n)?;
        if d.places() != 0 {
          return None;
        }
        ChainId(u32::try_from(d.mantissa().to_i64()?).ok()?)
      },
      _ => return None,
    };
    let s = j.get("subject")?;
    let subject = if let Some(t) = s.get("tree") {
      MerkleNode::Tree(base64(t)?.try_into().ok()?)
    } else {
      MerkleNode::Input(base64(s.get("input")?)?)
    };
    let proof = MerkleProof::decode(subject, base64(j.get("object")?)?).ok()?;
    Some(Self { chain, proof })
  }

  /// The block hash the proof leads to.
  ///
  /// # Errors
  ///
  /// A malformed step in the proof object.
  pub fn root(&self) -> Result<BlockHash, MerkleError> {
    self.proof.run().map(BlockHash)
  }
}

fn base64(j: &Json) -> Option<Vec<u8>> {
  decode_base64url(j.as_str()?.as_bytes()).ok()
}

/// A chain's view of its own history, bounded as Chainweb bounds it for a
/// block being built: from the start of the proof window (genesis on
/// development) up to the block's parent.
pub trait HeaderOracle {
  fn chain(&self) -> ChainId;
  fn in_bounds(&self, hash: &BlockHash) -> bool;
  /// Whether the oracle's upper bound is at or after `chainweb231Pact`,
  /// which changed the text of a proof out of bounds.
  fn post_chainweb231(&self) -> bool;
}

/// Why `/spv` could not produce a proof, in Chainweb's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProofError {
  UnknownChain(ChainId),
  TransactionNotFound(PactHash),
  /// The target chain has not yet built the header the proof needs.
  TargetNotReachable,
  Merkle(MerkleError),
}

impl fmt::Display for ProofError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownChain(c) => write!(f, "Unknown chain id: {c}"),
      // `show` of a hash, quotes included.
      Self::TransactionNotFound(h) => write!(f, "Transaction hash not found: \"{h}\""),
      Self::TargetNotReachable => {
        f.write_str("SPV target not reachable: target chain not reachable. Chainweb instance is too young")
      },
      Self::Merkle(e) => write!(f, "Internal error: SPV verification failed: {e}"),
    }
  }
}

impl std::error::Error for ProofError {}

impl From<MerkleError> for ProofError {
  fn from(e: MerkleError) -> Self {
    Self::Merkle(e)
  }
}

/// Why `verifyTransactionOutputProof` refused a proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OutputError {
  /// A malformed step in the proof object.
  Merkle(MerkleError),
  /// `SpvExceptionVerificationFailed`, with its message.
  NotInChain(&'static str),
  NotAnOutput,
}

/// `verifyTransactionOutputProof`: the output the proof proves, once its
/// root is a header in the oracle's bounds.
pub(crate) fn verify_output<'p>(oracle: &dyn HeaderOracle, proof: &'p OutputProof) -> Result<&'p [u8], OutputError> {
  let root = proof.root().map_err(OutputError::Merkle)?;
  if !oracle.in_bounds(&root) {
    return Err(OutputError::NotInChain(if oracle.post_chainweb231() {
      "target header is not in the chain or is out of bounds"
    } else {
      "target header is not in the chain"
    }));
  }
  output_bytes(&proof.proof.subject).ok_or(OutputError::NotAnOutput)
}

/// [`verify_output`] with Pact 5's texts. Chainweb's decoder throws on a
/// subject that is not a transaction output, an exception outside SPV's
/// error handling; here it is an ordinary verification failure.
fn verify_output_pact5<'p>(oracle: &dyn HeaderOracle, proof: &'p OutputProof) -> Result<&'p [u8], Text> {
  verify_output(oracle, proof).map_err(|e| match e {
    OutputError::Merkle(e) => Text::from(e.to_string()),
    OutputError::NotInChain(m) => format!("spv verification failed: {m}").into(),
    OutputError::NotAnOutput => Text::from("proof subject is not a transaction output"),
  })
}

/// The command result an output holds, if it decodes as one.
fn command_result(output: &[u8]) -> Option<Json> {
  let j = Json::parse(std::str::from_utf8(output).ok()?)?;
  j.get("reqKey")?.as_str()?;
  j.get("result")?.get("status")?.as_str()?;
  Some(j)
}

/// `verify-spv`: the object a `TXOUT` proof's command returned. Chainweb's
/// Pact 5 verifier supports no other proof type.
///
/// # Errors
///
/// Chainweb's message for the first check that fails.
pub fn verify_spv(oracle: &dyn HeaderOracle, proof_type: &str, payload: &Object) -> Result<Object, Text> {
  match proof_type {
    "ETH" => Err("verifySPV: ETH proof type is not yet supported in Pact5.".into()),
    "TXOUT" => {
      let text = PactValue::Object(Arc::new(payload.clone())).to_stable_json();
      let proof = Json::parse(&text)
        .as_ref()
        .and_then(OutputProof::from_json)
        .ok_or_else(|| Text::from("pactObjectOutputProof: Failed to decode proof object"))?;
      if proof.chain != oracle.chain() {
        return Err("verifySPV: cannot redeem spv proof on wrong target chain".into());
      }
      let output = verify_output_pact5(oracle, &proof)?;
      let result =
        command_result(output).ok_or_else(|| Text::from("verifySPV: Unable to decode SPV transaction output"))?;
      let result = result
        .get("result")
        .ok_or_else(|| Text::from("verifySPV: Unable to decode SPV transaction output"))?;
      if result.get("status").and_then(Json::as_str) != Some("success") {
        return Err("verifySPV: Failed command result in tx output proof".into());
      }
      match &result.get("data").and_then(PactValue::from_json) {
        Some(PactValue::Object(o)) => Ok(Object::clone(o)),
        Some(_) => Err("verifySPV: command result not an object".into()),
        None => Err("verifySPV: Unable to decode SPV transaction output".into()),
      }
    },
    other => Err(format!("Unsupported SPV type: {other}").into()),
  }
}

/// A continuation's proof: the defpact state the source chain's command
/// left, which the continuation resumes.
///
/// # Errors
///
/// Chainweb's message for the first check that fails; a continuation
/// reports it as `Continuation error: <message>`.
pub fn verify_continuation(oracle: &dyn HeaderOracle, proof: &str) -> Result<DefPactExec, Text> {
  let bytes = decode_base64url(proof.as_bytes())
    .map_err(|_| Text::from("verifyCont: Invalid base64-encoded transaction output proof"))?;
  let proof = std::str::from_utf8(&bytes)
    .ok()
    .and_then(Json::parse)
    .as_ref()
    .and_then(OutputProof::from_json)
    .ok_or_else(|| Text::from("verifyCont: Cannot decode transaction output proof"))?;
  if proof.chain != oracle.chain() {
    // Chainweb's text, misspelling included: it is the transaction's error.
    return Err("verifyCont: cannot redeem continuation proof on wrong targget chain".into());
  }
  let output = verify_output_pact5(oracle, &proof)?;
  let result = std::str::from_utf8(output)
    .ok()
    .and_then(|text| CommandResult::from_json(text).ok())
    .ok_or_else(|| Text::from("verifyCont: Unable to decode SPV transaction output"))?;
  result
    .continuation
    .ok_or_else(|| "verifyCont: No pact exec found in command result".into())
}

#[cfg(test)]
mod tests {
  use pactbox_chainweb_payload::merkle::MerkleTree;
  use pactbox_chainweb_payload::output_node;

  use super::*;

  struct Nowhere {
    post_chainweb231: bool,
  }

  impl HeaderOracle for Nowhere {
    fn chain(&self) -> ChainId {
      ChainId(1)
    }

    fn in_bounds(&self, _: &BlockHash) -> bool {
      false
    }

    fn post_chainweb231(&self) -> bool {
      self.post_chainweb231
    }
  }

  #[test]
  fn a_root_out_of_bounds_reads_as_its_fork_has_it() {
    let subject = output_node(b"{}");
    let tree = MerkleTree::new(std::slice::from_ref(&subject));
    let proof = OutputProof {
      chain: ChainId(1),
      proof: MerkleProof::compose(subject, &[(0, &tree)]).expect("in the tree"),
    }
    .to_base64();
    let before = verify_continuation(
      &Nowhere {
        post_chainweb231: false,
      },
      &proof,
    );
    assert_eq!(
      before.map(|_| ()),
      Err(Text::from("spv verification failed: target header is not in the chain"))
    );
    let after = verify_continuation(&Nowhere { post_chainweb231: true }, &proof);
    assert_eq!(
      after.map(|_| ()),
      Err(Text::from(
        "spv verification failed: target header is not in the chain or is out of bounds"
      ))
    );
  }
}
