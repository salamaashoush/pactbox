//! `/spv2` and `/spv/eth`, with Chainweb's checks in its order and its
//! texts: refusals carry no content type, but for a request key of the
//! wrong length, which is plain text.

use axum::http::StatusCode;
use pactbox_api::{Spv2Request, SpvAlgorithm, SpvSubjectType};
use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_payload::merkle::MerkleHash;
use pactbox_chainweb_spv::eth::{EthError, receipt_proof};
use pactbox_chainweb_spv::events_proof;
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::{PactHash, encode_base64url};

use crate::backend::Backend;
use crate::http::plain;
use crate::routes::{Failure, decode_failure, refused};

fn bad(text: impl Into<String>) -> Failure {
  Failure::from(plain(StatusCode::BAD_REQUEST, text.into()))
}

/// `/spv2` on `chain`: a proof of the events of a command on the chain.
/// A result proof is refused whatever the command: chainweb-node 3.2.1
/// checks that the stored payload's hash differs from the block's, so its
/// own consistent payload always fails the check.
pub(crate) fn spv2(b: &dyn Backend, chain: ChainId, text: &str) -> Result<String, Failure> {
  let request = Spv2Request::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let algorithm = match (request.subject.kind, request.algorithm) {
    (SpvSubjectType::Result, SpvAlgorithm::Keccak256) => {
      return Err(bad(format!(
        "Algorithm {} is not supported with SPV result proofs.",
        request.show()
      )));
    },
    (SpvSubjectType::Events, _) if request.subject.chain != chain.0 => {
      return Err(bad("Cross chain SPV proofs for are not supported for Pact events"));
    },
    (_, SpvAlgorithm::Sha512t256) => MerkleHash::Sha512t256,
    (_, SpvAlgorithm::Keccak256) => MerkleHash::Keccak256,
  };
  let key = &request.subject.request_key;
  let Ok(bytes) = <[u8; 32]>::try_from(key.as_slice()) else {
    return Err(Failure::from(refused(format!(
      "Request Key {} has incorrect hash of length {}",
      encode_base64url(key),
      key.len()
    ))));
  };
  let key = PactHash::from_bytes(bytes);
  prove(b, chain, &key, &request, algorithm)
}

fn prove(
  b: &dyn Backend,
  chain: ChainId,
  key: &PactHash,
  request: &Spv2Request,
  algorithm: MerkleHash,
) -> Result<String, Failure> {
  let internal = |_| Failure::from(crate::http::status(StatusCode::INTERNAL_SERVER_ERROR));
  let Some(header) = b.locate(chain, key).map_err(internal)? else {
    return Err(bad(format!("Transaction hash not found: \"{key}\"")));
  };
  let depth = request
    .minimal_proof_depth
    .unwrap_or_else(|| u64::from(b.version().graph_at(header.height()).diameter()));
  let Some(payload) = b.payload(chain, &header.payload_hash()).map_err(internal)? else {
    return Err(Failure::from(crate::http::status(StatusCode::INTERNAL_SERVER_ERROR)));
  };
  if request.subject.kind == SpvSubjectType::Result {
    return Err(bad(format!(
      "SPV proof creation failed:SpvExceptionInconsistentPayloadData {{_spvExceptionMsg = \"The stored payload hash \
       doesn't match the the db index\", _spvExceptionMsgPayloadHash = BlockPayloadHash (MerkleLogHash {})}}",
      header.payload_hash()
    )));
  }
  let highest = b
    .heads()
    .map_err(internal)?
    .iter()
    .find(|h| h.chain() == chain)
    .map_or(0, BlockHeader::height);
  if header.height().saturating_add(depth) > highest {
    return Err(bad(format!(
      "SPV proof creation failed:SpvExceptionInsufficientProofDepth {{_spvExceptionMsg = \"Insufficient depth of \
       root header for SPV proof\", _spvExceptionExpectedDepth = Expected {{getExpected = {depth}}}, \
       _spvExceptionActualDepth = Actual {{getActual = {}}}}}",
      highest.saturating_sub(header.height())
    )));
  }
  events_proof(&payload.outputs, key, algorithm)
    .map(|p| p.to_json())
    .map_err(|e| bad(format!("SPV proof creation failed:{e}")))
}

/// `/spv/eth`: a proof of an Ethereum receipt, from the blocks and
/// receipts the request carries; no chain's data is read.
pub(crate) fn eth_spv(text: &str) -> Result<String, Failure> {
  receipt_proof(text.as_bytes()).map_err(|e| match e {
    EthError::Decode(e) => Failure::from(decode_failure(e.to_string())),
    EthError::Refused(text) => bad(text),
  })
}
