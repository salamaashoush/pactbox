//! Block payloads as Chainweb hashes them. A payload's hash is the root of
//! a tree over the roots of two more: its transactions (the miner data,
//! then each command's JSON) and its outputs (the coinbase result, then
//! each command's result JSON).

use std::fmt;

use kda_pact_crypto::{decode_base64url, encode_base64url};
use kda_pact_value::json::{Json, string};

use crate::merkle::{Digest, MerkleNode, MerkleTree, tag, tagged};

/// The root of a payload tree, or of its transactions or outputs tree,
/// written as unpadded base64url.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PayloadHash(pub Digest);

impl PayloadHash {
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    decode_base64url(text.as_bytes()).ok()?.try_into().ok().map(Self)
  }
}

impl fmt::Display for PayloadHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&encode_base64url(&self.0))
  }
}

impl fmt::Debug for PayloadHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "PayloadHash({self})")
  }
}

/// The outputs root's position among the payload tree's items.
pub const OUTPUTS_POSITION: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockTransactions {
  pub miner_data: Vec<u8>,
  pub transactions: Vec<Vec<u8>>,
}

impl BlockTransactions {
  #[must_use]
  pub fn tree(&self) -> MerkleTree {
    let mut items = Vec::with_capacity(1 + self.transactions.len());
    items.push(tagged(tag::MINER_DATA, &self.miner_data));
    items.extend(self.transactions.iter().map(|t| tagged(tag::TRANSACTION, t)));
    MerkleTree::new(&items)
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockOutputs {
  pub coinbase: Vec<u8>,
  pub outputs: Vec<Vec<u8>>,
}

impl BlockOutputs {
  #[must_use]
  pub fn tree(&self) -> MerkleTree {
    let mut items = Vec::with_capacity(1 + self.outputs.len());
    items.push(tagged(tag::COINBASE_OUTPUT, &self.coinbase));
    items.extend(self.outputs.iter().map(|o| output_node(o)));
    MerkleTree::new(&items)
  }

  /// The tree item of the `index`th output and its position.
  #[must_use]
  pub fn output(&self, index: usize) -> Option<(MerkleNode, usize)> {
    self.outputs.get(index).map(|o| (output_node(o), 1 + index))
  }
}

#[must_use]
pub fn output_node(bytes: &[u8]) -> MerkleNode {
  tagged(tag::TRANSACTION_OUTPUT, bytes)
}

/// The output bytes a proof subject carries, if it is tagged as one.
#[must_use]
pub fn output_bytes(subject: &MerkleNode) -> Option<&[u8]> {
  match subject {
    MerkleNode::Input(bytes) => bytes.strip_prefix(&tag::TRANSACTION_OUTPUT.to_be_bytes()[..]),
    MerkleNode::Tree(_) => None,
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockPayload {
  pub hash: PayloadHash,
  pub transactions_hash: PayloadHash,
  pub outputs_hash: PayloadHash,
}

impl BlockPayload {
  #[must_use]
  pub fn new(transactions: &BlockTransactions, outputs: &BlockOutputs) -> Self {
    let transactions_hash = PayloadHash(transactions.tree().root());
    let outputs_hash = PayloadHash(outputs.tree().root());
    let hash = PayloadHash(payload_tree(transactions_hash, outputs_hash).root());
    Self {
      hash,
      transactions_hash,
      outputs_hash,
    }
  }

  #[must_use]
  pub fn tree(&self) -> MerkleTree {
    payload_tree(self.transactions_hash, self.outputs_hash)
  }
}

fn payload_tree(transactions: PayloadHash, outputs: PayloadHash) -> MerkleTree {
  MerkleTree::new(&[MerkleNode::Tree(transactions.0), MerkleNode::Tree(outputs.0)])
}

/// A block's transactions and their outputs, with the hashes computed
/// from them: what Chainweb's `/payload/<hash>/outputs` serves and what
/// its genesis payload modules record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadWithOutputs {
  pub transactions: BlockTransactions,
  pub outputs: BlockOutputs,
  pub payload: BlockPayload,
}

/// Why a payload's JSON was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayloadError {
  /// Not JSON, or a field missing or of the wrong type.
  Malformed(&'static str),
  /// A hash the JSON carries that its contents do not hash to.
  HashMismatch {
    field: &'static str,
    carried: PayloadHash,
    computed: PayloadHash,
  },
}

impl fmt::Display for PayloadError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Malformed(what) => write!(f, "malformed payload: {what}"),
      Self::HashMismatch {
        field,
        carried,
        computed,
      } => write!(f, "payload {field} is {carried} but its contents hash to {computed}"),
    }
  }
}

impl std::error::Error for PayloadError {}

impl PayloadWithOutputs {
  #[must_use]
  pub fn new(transactions: BlockTransactions, outputs: BlockOutputs) -> Self {
    let payload = BlockPayload::new(&transactions, &outputs);
    Self {
      transactions,
      outputs,
      payload,
    }
  }

  /// Chainweb's JSON: `transactions` as `[transaction, output]` pairs,
  /// `minerData` and `coinbase`, each unpadded base64url, and the hashes.
  /// The hashes are computed from the contents; any the JSON carries
  /// (`payloadHash`, `transactionsHash`, `outputsHash`) must agree.
  ///
  /// # Errors
  ///
  /// Malformed JSON, or a carried hash the contents do not hash to.
  pub fn from_json(json: &Json) -> Result<Self, PayloadError> {
    let bytes = |j: Option<&Json>, what: &'static str| -> Result<Vec<u8>, PayloadError> {
      j.and_then(Json::as_str)
        .and_then(|t| decode_base64url(t.as_bytes()).ok())
        .ok_or(PayloadError::Malformed(what))
    };
    let pairs = json
      .get("transactions")
      .and_then(Json::as_array)
      .ok_or(PayloadError::Malformed("transactions"))?;
    let mut transactions = Vec::with_capacity(pairs.len());
    let mut outputs = Vec::with_capacity(pairs.len());
    for pair in pairs {
      match pair.as_array() {
        Some([tx, out]) => {
          transactions.push(bytes(Some(tx), "transaction")?);
          outputs.push(bytes(Some(out), "output")?);
        },
        _ => return Err(PayloadError::Malformed("transaction pair")),
      }
    }
    let payload = Self::new(
      BlockTransactions {
        miner_data: bytes(json.get("minerData"), "minerData")?,
        transactions,
      },
      BlockOutputs {
        coinbase: bytes(json.get("coinbase"), "coinbase")?,
        outputs,
      },
    );
    for (field, computed) in [
      ("payloadHash", payload.payload.hash),
      ("transactionsHash", payload.payload.transactions_hash),
      ("outputsHash", payload.payload.outputs_hash),
    ] {
      if let Some(j) = json.get(field) {
        let carried = j
          .as_str()
          .and_then(PayloadHash::parse)
          .ok_or(PayloadError::Malformed(field))?;
        if carried != computed {
          return Err(PayloadError::HashMismatch {
            field,
            carried,
            computed,
          });
        }
      }
    }
    Ok(payload)
  }

  /// [`PayloadWithOutputs::from_json`] of text.
  ///
  /// # Errors
  ///
  /// As [`PayloadWithOutputs::from_json`].
  pub fn parse(text: &str) -> Result<Self, PayloadError> {
    Self::from_json(&Json::parse(text).ok_or(PayloadError::Malformed("not JSON"))?)
  }

  /// Chainweb's JSON, in its key order.
  #[must_use]
  pub fn to_json(&self) -> String {
    let b64 = |out: &mut String, bytes: &[u8]| string(out, &encode_base64url(bytes));
    let mut out = String::from("{\"transactions\":[");
    for (i, (tx, o)) in self
      .transactions
      .transactions
      .iter()
      .zip(&self.outputs.outputs)
      .enumerate()
    {
      if i > 0 {
        out.push(',');
      }
      out.push('[');
      b64(&mut out, tx);
      out.push(',');
      b64(&mut out, o);
      out.push(']');
    }
    out.push_str("],\"minerData\":");
    b64(&mut out, &self.transactions.miner_data);
    out.push_str(",\"transactionsHash\":");
    string(&mut out, &self.payload.transactions_hash.to_string());
    out.push_str(",\"outputsHash\":");
    string(&mut out, &self.payload.outputs_hash.to_string());
    out.push_str(",\"payloadHash\":");
    string(&mut out, &self.payload.hash.to_string());
    out.push_str(",\"coinbase\":");
    b64(&mut out, &self.outputs.coinbase);
    out.push('}');
    out
  }

  /// Chainweb's `PayloadData`, what `/payload/<hash>` serves: the
  /// transactions without their outputs, the miner data and the hashes.
  #[must_use]
  pub fn data_json(&self) -> String {
    let b64 = |out: &mut String, bytes: &[u8]| string(out, &encode_base64url(bytes));
    let mut out = String::from("{\"transactions\":[");
    for (i, tx) in self.transactions.transactions.iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      b64(&mut out, tx);
    }
    out.push_str("],\"minerData\":");
    b64(&mut out, &self.transactions.miner_data);
    out.push_str(",\"transactionsHash\":");
    string(&mut out, &self.payload.transactions_hash.to_string());
    out.push_str(",\"outputsHash\":");
    string(&mut out, &self.payload.outputs_hash.to_string());
    out.push_str(",\"payloadHash\":");
    string(&mut out, &self.payload.hash.to_string());
    out.push('}');
    out
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn json_round_trips_and_checks_its_hashes() {
    let p = PayloadWithOutputs::new(
      BlockTransactions {
        miner_data: b"{\"account\":\"NoMiner\"}".to_vec(),
        transactions: vec![b"tx0".to_vec(), b"tx1".to_vec()],
      },
      BlockOutputs {
        coinbase: b"cb".to_vec(),
        outputs: vec![b"out0".to_vec(), b"out1".to_vec()],
      },
    );
    let json = p.to_json();
    assert_eq!(PayloadWithOutputs::parse(&json), Ok(p.clone()));
    let tampered = json.replace(&p.payload.outputs_hash.to_string(), &p.payload.hash.to_string());
    assert!(matches!(
      PayloadWithOutputs::parse(&tampered),
      Err(PayloadError::HashMismatch {
        field: "outputsHash",
        ..
      })
    ));
    let bare = format!(
      "{{\"transactions\":[],\"minerData\":\"{}\",\"coinbase\":\"{}\"}}",
      encode_base64url(b"m"),
      encode_base64url(b"c")
    );
    assert_eq!(
      PayloadWithOutputs::parse(&bare).map(|p| p.transactions.transactions.len()),
      Ok(0)
    );
    assert_eq!(
      PayloadWithOutputs::parse("{}"),
      Err(PayloadError::Malformed("transactions"))
    );
  }
}
