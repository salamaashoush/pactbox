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
use std::sync::{Arc, LazyLock};

use kda_pact_api::CommandResult;
use kda_pact_crypto::{PactHash, decode_base64url, encode_base64url};
use kda_pact_db::DefPactExec;
use kda_pact_num::Integer;
use kda_pact_value::json::{Json, decimal_from_number, string};
use kda_pact_value::{Field, Object, PactValue, Text};

use kda_chainweb_header::BlockHash;
use kda_chainweb_payload::merkle::{MerkleError, MerkleNode, MerkleProof};
use kda_chainweb_payload::output_bytes;
use kda_chainweb_version::ChainId;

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
  /// Whether the `ZK_COMMITMENT` SPV proof type is enabled for this block.
  fn zk_spv_enabled(&self) -> bool {
    false
  }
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

/// BN254 scalar field order `r` for canonical ZK public input validation.
static BN254_FR_MODULUS: LazyLock<Integer> = LazyLock::new(|| {
  Integer::parse("21888242871839275222246405745257275088548364400416034343698204186575808495617")
    .unwrap_or(Integer::ZERO)
});

fn is_canonical_fr(n: &Integer) -> bool {
  n.signum() >= 0 && n < &*BN254_FR_MODULUS
}

fn verify_output_proof_object(oracle: &dyn HeaderOracle, proof: &OutputProof) -> Result<Object, Text> {
  if proof.chain != oracle.chain() {
    return Err("verifySPV: cannot redeem spv proof on wrong target chain".into());
  }
  let output = verify_output_pact5(oracle, proof)?;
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
}

fn verify_txout(oracle: &dyn HeaderOracle, payload: &Object) -> Result<Object, Text> {
  let text = PactValue::Object(Arc::new(payload.clone())).to_stable_json();
  let proof = Json::parse(&text)
    .as_ref()
    .and_then(OutputProof::from_json)
    .ok_or_else(|| Text::from("pactObjectOutputProof: Failed to decode proof object"))?;
  verify_output_proof_object(oracle, &proof)
}

fn require_non_empty_string<'a>(obj: &'a Object, key: &str) -> Result<&'a PactValue, Text> {
  match obj.get(key) {
    Some(val @ PactValue::String(s)) if !s.is_empty() => Ok(val),
    _ => Err(format!("verifySPV: ZK_COMMITMENT missing or invalid field: {key}").into()),
  }
}

fn require_canonical_scalar_or_string<'a>(obj: &'a Object, key: &str) -> Result<&'a PactValue, Text> {
  match obj.get(key) {
    Some(val @ PactValue::String(s)) if !s.is_empty() => Ok(val),
    Some(val @ PactValue::Integer(n)) if is_canonical_fr(n) => Ok(val),
    _ => Err(format!("verifySPV: ZK_COMMITMENT missing or invalid field: {key}").into()),
  }
}

fn scalar_or_string_eq(a: &PactValue, b: &PactValue) -> bool {
  match (a, b) {
    (PactValue::String(x), PactValue::String(y)) => x == y,
    (PactValue::Integer(x), PactValue::Integer(y)) => x == y,
    _ => false,
  }
}

/// Verifies a `ZK_COMMITMENT` SPV payload anchored via an `OutputProof` against
/// `oracle`, enforcing the unlinkability invariant by projecting ONLY
/// `{nullifier, source-chain, source-module, source-root, vk-hash, public-inputs}`
/// and never exposing any source `commitment`.
fn verify_zk_commitment(oracle: &dyn HeaderOracle, payload: &Object) -> Result<Object, Text> {
  let output_proof = match payload.get("output-proof") {
    Some(PactValue::Object(proof_obj)) => {
      let text = PactValue::Object(Arc::clone(proof_obj)).to_stable_json();
      Json::parse(&text)
        .as_ref()
        .and_then(OutputProof::from_json)
        .ok_or_else(|| Text::from("verifySPV: ZK_COMMITMENT failed to decode output-proof"))?
    },
    Some(PactValue::String(b64)) => {
      let bytes = decode_base64url(b64.as_bytes())
        .map_err(|_| Text::from("verifySPV: ZK_COMMITMENT failed to decode output-proof"))?;
      std::str::from_utf8(&bytes)
        .ok()
        .and_then(Json::parse)
        .as_ref()
        .and_then(OutputProof::from_json)
        .ok_or_else(|| Text::from("verifySPV: ZK_COMMITMENT failed to decode output-proof"))?
    },
    _ => return Err("verifySPV: ZK_COMMITMENT missing output-proof".into()),
  };

  let source_chain = require_non_empty_string(payload, "source-chain")?;
  let source_module = require_non_empty_string(payload, "source-module")?;
  let source_root = require_canonical_scalar_or_string(payload, "source-root")?;
  let nullifier = require_canonical_scalar_or_string(payload, "nullifier")?;
  let vk_hash = require_non_empty_string(payload, "vk-hash")?;

  let public_inputs = match payload.get("public-inputs") {
    Some(val @ PactValue::List(items))
      if items
        .iter()
        .all(|item| matches!(item, PactValue::Integer(n) if is_canonical_fr(n))) =>
    {
      val
    },
    _ => return Err("verifySPV: ZK_COMMITMENT missing or invalid field: public-inputs".into()),
  };

  let anchored = verify_output_proof_object(oracle, &output_proof)?;
  if !anchored
    .get("source-chain")
    .is_some_and(|v| scalar_or_string_eq(v, source_chain))
  {
    return Err("verifySPV: ZK_COMMITMENT source-chain does not match anchored output".into());
  }
  if !anchored
    .get("source-module")
    .is_some_and(|v| scalar_or_string_eq(v, source_module))
  {
    return Err("verifySPV: ZK_COMMITMENT source-module does not match anchored output".into());
  }
  if !anchored
    .get("source-root")
    .is_some_and(|v| scalar_or_string_eq(v, source_root))
  {
    return Err("verifySPV: ZK_COMMITMENT source-root does not match anchored output".into());
  }

  // Unlinkability invariant: never copy or expose any source `commitment` field.
  Ok(Object::from_fields([
    (Field("nullifier".into()), nullifier.clone()),
    (Field("public-inputs".into()), public_inputs.clone()),
    (Field("source-chain".into()), source_chain.clone()),
    (Field("source-module".into()), source_module.clone()),
    (Field("source-root".into()), source_root.clone()),
    (Field("vk-hash".into()), vk_hash.clone()),
  ]))
}

/// `verify-spv`: verifies a `TXOUT` proof's command output, or (when enabled by
/// the oracle) a `ZK_COMMITMENT` anchored source-chain root proof.
///
/// # Errors
///
/// Chainweb's message for the first check that fails.
pub fn verify_spv(oracle: &dyn HeaderOracle, proof_type: &str, payload: &Object) -> Result<Object, Text> {
  match proof_type {
    "ETH" => Err("verifySPV: ETH proof type is not yet supported in Pact5.".into()),
    "TXOUT" => verify_txout(oracle, payload),
    "ZK_COMMITMENT" if oracle.zk_spv_enabled() => verify_zk_commitment(oracle, payload),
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
  use kda_chainweb_payload::merkle::MerkleTree;
  use kda_chainweb_payload::output_node;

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

  struct AnchoredOracle {
    chain: ChainId,
    allowed_root: BlockHash,
    zk_enabled: bool,
  }

  impl HeaderOracle for AnchoredOracle {
    fn chain(&self) -> ChainId {
      self.chain
    }

    fn in_bounds(&self, hash: &BlockHash) -> bool {
      *hash == self.allowed_root
    }

    fn post_chainweb231(&self) -> bool {
      true
    }

    fn zk_spv_enabled(&self) -> bool {
      self.zk_enabled
    }
  }

  fn build_zk_payload(output_proof_val: PactValue, source_root: &str, inputs: Vec<PactValue>) -> Object {
    Object::from_fields([
      (Field("source-chain".into()), PactValue::String("0".into())),
      (Field("source-module".into()), PactValue::String("free.zk-pool".into())),
      (Field("source-root".into()), PactValue::String(source_root.into())),
      (Field("nullifier".into()), PactValue::String("nullifier-999".into())),
      (Field("vk-hash".into()), PactValue::String("vk-hash-abc".into())),
      (Field("public-inputs".into()), PactValue::List(inputs.into())),
      (Field("output-proof".into()), output_proof_val),
      // Even if a caller attaches a source commitment, it must never appear in the output.
      (
        Field("commitment".into()),
        PactValue::String("secret-commitment-leaf".into()),
      ),
    ])
  }

  #[test]
  fn zk_commitment_pre_fork_preserves_exact_unsupported_error() {
    let payload = Object::from_fields(std::iter::empty::<(Field, PactValue)>());
    // Default HeaderOracle implementation has zk_spv_enabled() == false.
    let err = verify_spv(&Nowhere { post_chainweb231: true }, "ZK_COMMITMENT", &payload).err();
    assert_eq!(err, Some(Text::from("Unsupported SPV type: ZK_COMMITMENT")));
  }

  fn sample_anchored_proof() -> (OutputProof, BlockHash) {
    let anchored_output = br#"{"reqKey":"rk1","result":{"status":"success","data":{"source-chain":"0","source-module":"free.zk-pool","source-root":"root-hash-42","commitment":"secret-source-leaf"}}}"#;
    let subject = output_node(anchored_output);
    let tree = MerkleTree::new(std::slice::from_ref(&subject));
    let Ok(merkle_proof) = MerkleProof::compose(subject, &[(0, &tree)]) else {
      panic!("failed to compose merkle proof");
    };
    let output_proof = OutputProof {
      chain: ChainId(1),
      proof: merkle_proof,
    };
    let Ok(expected_root) = output_proof.root() else {
      panic!("failed to compute proof root");
    };
    (output_proof, expected_root)
  }

  #[test]
  fn zk_commitment_post_fork_verifies_anchored_root_and_omits_commitment() {
    let (output_proof, expected_root) = sample_anchored_proof();
    let oracle = AnchoredOracle {
      chain: ChainId(1),
      allowed_root: expected_root,
      zk_enabled: true,
    };

    let inputs = vec![PactValue::Integer(Integer::from(42i64))];
    let payload = build_zk_payload(
      PactValue::String(output_proof.to_base64().into()),
      "root-hash-42",
      inputs,
    );
    let Ok(verified) = verify_spv(&oracle, "ZK_COMMITMENT", &payload) else {
      panic!("expected ZK_COMMITMENT verification to succeed");
    };

    assert_eq!(verified.len(), 6);
    assert!(matches!(
      verified.get("nullifier"),
      Some(PactValue::String(s)) if &**s == "nullifier-999"
    ));
    assert!(matches!(
      verified.get("source-chain"),
      Some(PactValue::String(s)) if &**s == "0"
    ));
    assert!(matches!(
      verified.get("source-module"),
      Some(PactValue::String(s)) if &**s == "free.zk-pool"
    ));
    assert!(matches!(
      verified.get("source-root"),
      Some(PactValue::String(s)) if &**s == "root-hash-42"
    ));
    assert!(matches!(
      verified.get("vk-hash"),
      Some(PactValue::String(s)) if &**s == "vk-hash-abc"
    ));
    assert!(matches!(
      verified.get("public-inputs"),
      Some(PactValue::List(items))
        if matches!(items.as_ref(), [PactValue::Integer(n)] if *n == Integer::from(42i64))
    ));
    // Unlinkability invariant: `commitment` must NEVER be present in verified output.
    assert!(verified.get("commitment").is_none());

    // Also accepts `output-proof` as an inline Pact object.
    let Some(proof_val) = PactValue::from_stable_json(&output_proof.to_json()) else {
      panic!("output proof json should decode to PactValue");
    };
    let obj_payload = build_zk_payload(
      proof_val,
      "root-hash-42",
      vec![PactValue::Integer(Integer::from(42i64))],
    );
    let Ok(verified_obj) = verify_spv(&oracle, "ZK_COMMITMENT", &obj_payload) else {
      panic!("expected inline object output-proof verification to succeed");
    };
    assert_eq!(
      PactValue::Object(Arc::new(verified_obj)).to_stable_json(),
      PactValue::Object(Arc::new(verified)).to_stable_json()
    );
  }

  #[test]
  fn zk_commitment_post_fork_rejects_invalid_anchor_and_inputs() {
    let (output_proof, expected_root) = sample_anchored_proof();
    let oracle = AnchoredOracle {
      chain: ChainId(1),
      allowed_root: expected_root,
      zk_enabled: true,
    };

    // Tampered source-root rejected.
    let tampered = build_zk_payload(
      PactValue::String(output_proof.to_base64().into()),
      "wrong-root",
      vec![PactValue::Integer(Integer::from(42i64))],
    );
    assert_eq!(
      verify_spv(&oracle, "ZK_COMMITMENT", &tampered).err(),
      Some(Text::from(
        "verifySPV: ZK_COMMITMENT source-root does not match anchored output"
      ))
    );

    // Non-canonical public input (>= BN254_FR) rejected.
    let Some(modulus) = Integer::parse("21888242871839275222246405745257275088548364400416034343698204186575808495617")
    else {
      panic!("valid modulus literal");
    };
    let aliased = build_zk_payload(
      PactValue::String(output_proof.to_base64().into()),
      "root-hash-42",
      vec![PactValue::Integer(modulus)],
    );
    assert_eq!(
      verify_spv(&oracle, "ZK_COMMITMENT", &aliased).err(),
      Some(Text::from(
        "verifySPV: ZK_COMMITMENT missing or invalid field: public-inputs"
      ))
    );

    let payload = build_zk_payload(
      PactValue::String(output_proof.to_base64().into()),
      "root-hash-42",
      vec![PactValue::Integer(Integer::from(42i64))],
    );

    // Wrong target chain rejected.
    let wrong_chain_oracle = AnchoredOracle {
      chain: ChainId(2),
      allowed_root: expected_root,
      zk_enabled: true,
    };
    assert_eq!(
      verify_spv(&wrong_chain_oracle, "ZK_COMMITMENT", &payload).err(),
      Some(Text::from("verifySPV: cannot redeem spv proof on wrong target chain"))
    );

    // Out-of-bounds header rejected.
    let unanchored_oracle = AnchoredOracle {
      chain: ChainId(1),
      allowed_root: BlockHash([0u8; 32]),
      zk_enabled: true,
    };
    assert_eq!(
      verify_spv(&unanchored_oracle, "ZK_COMMITMENT", &payload).err(),
      Some(Text::from(
        "spv verification failed: target header is not in the chain or is out of bounds"
      ))
    );
  }
}
