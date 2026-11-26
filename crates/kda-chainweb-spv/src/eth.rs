//! Ethereum receipt proofs, as `/spv/eth` builds them with
//! kadena-ethereum-bridge: the receipts of the block holding a
//! transaction, in Ethereum's Merkle Patricia trie, with the block's
//! consensus header and the headers of the blocks after it that chain to
//! it, RLP-encoded. The request carries the blocks and receipts in the
//! form of Ethereum's JSON-RPC.
//!
//! Chainweb asks for the proof of the receipt at index 28 whatever the
//! transaction, so the proof witnesses that receipt, or that there is none.
//! The bridge encodes receipts and headers as they were before typed
//! transactions and the London fork; a later block's receipts do not hash
//! to its receipts root.

use std::cmp::Ordering;
use std::fmt;

use kda_pact_api::DecodeError;
use kda_pact_api::aeson::{At, Decoded, Obj, Path, decode, fail, type_name};
use kda_pact_crypto::{decode_base16, encode_base16, encode_base64url, keccak256};
use kda_pact_num::Integer;
use kda_pact_value::json::{Json, string};
use kda_pact_value::show;

/// The receipt index Chainweb proves.
const PROVED_INDEX: u64 = 28;

/// Why `/spv/eth` has no proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EthError {
  /// The body does not decode, with aeson's message.
  Decode(DecodeError),
  /// Chainweb's text for a request it cannot prove.
  Refused(String),
}

impl fmt::Display for EthError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Decode(e) => e.fmt(f),
      Self::Refused(text) => f.write_str(text),
    }
  }
}

impl std::error::Error for EthError {}

/// `/spv/eth`: `{"proof": <base64url of the RLP proof>}` for the request
/// `body`.
///
/// # Errors
///
/// A body that does not decode, a transaction in none of the blocks, a
/// receipt missing for one of its block's transactions, or receipts or
/// headers that do not chain to the block.
pub fn receipt_proof(body: &[u8]) -> Result<String, EthError> {
  let request = decode(body, request).map_err(EthError::Decode)?;
  let mut blocks: Vec<&RpcBlock> = request.blocks.iter().collect();
  blocks.sort_by(|a, b| compare_natural(&a.header.number, &b.header.number));
  let Some(at) = blocks
    .iter()
    .position(|b| b.transactions.contains(&request.transaction))
  else {
    return Err(EthError::Refused(format!(
      "the transaction {} is not contained in any of the provided blocks",
      show_transaction(&request.transaction)
    )));
  };
  let block = blocks[at];
  let mut receipts = Vec::with_capacity(block.transactions.len());
  for tx in &block.transactions {
    let Some(r) = request.receipts.iter().find(|r| r.transaction_hash == *tx) else {
      return Err(EthError::Refused(format!(
        "missing receipt for tx {}",
        show_transaction(tx)
      )));
    };
    receipts.push(r);
  }
  let mut extra = Vec::new();
  let mut last = block.hash;
  for b in &blocks[at + 1..] {
    if b.header.parent_hash == last {
      extra.push(&b.header);
      last = b.hash;
    }
  }
  let entries: Vec<(Vec<u8>, Vec<u8>)> = receipts
    .iter()
    .map(|r| (rlp_natural(&r.transaction_index), r.encode()))
    .collect();
  let trie = Trie::new(&entries).map_err(EthError::Refused)?;
  let proof = trie.proof(&rlp_natural(&natural_of(PROVED_INDEX)));
  let refuse = |e: &str| EthError::Refused(format!("failed to create proof: {e}"));
  if proof.root != block.header.receipts_root {
    return Err(refuse("ReceiptProofRootMismatch"));
  }
  let mut parent = block.header.hash();
  for h in &extra {
    if h.parent_hash != parent {
      return Err(refuse("ReceiptProofBrokenHeaderChain"));
    }
    parent = h.hash();
  }
  let encoded = rlp_list(&[
    proof.encode(),
    block.header.encode(),
    rlp_list(&extra.iter().map(|h| h.encode()).collect::<Vec<_>>()),
  ]);
  let mut out = String::from("{\"proof\":");
  string(&mut out, &encode_base64url(&encoded));
  out.push('}');
  Ok(out)
}

/// The bridge's `show` of a transaction hash.
fn show_transaction(hash: &[u8; 32]) -> String {
  format!("TransactionHash (Keccak256Hash BytesN 32 0x{})", encode_base16(hash))
}

struct Request {
  transaction: [u8; 32],
  blocks: Vec<RpcBlock>,
  receipts: Vec<RpcReceipt>,
}

/// A natural number as its minimal big-endian bytes.
type Natural = Vec<u8>;

fn natural_of(n: u64) -> Natural {
  let bytes = n.to_be_bytes();
  let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
  bytes[start..].to_vec()
}

fn compare_natural(a: &Natural, b: &Natural) -> Ordering {
  a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

struct Header {
  parent_hash: [u8; 32],
  ommers_hash: [u8; 32],
  beneficiary: [u8; 20],
  state_root: [u8; 32],
  transactions_root: [u8; 32],
  receipts_root: [u8; 32],
  bloom: Vec<u8>,
  difficulty: Natural,
  number: Natural,
  gas_limit: Natural,
  gas_used: Natural,
  timestamp: Natural,
  extra_data: Vec<u8>,
  mix_hash: [u8; 32],
  nonce: [u8; 8],
}

impl Header {
  fn encode(&self) -> Vec<u8> {
    rlp_list(&[
      rlp_bytes(&self.parent_hash),
      rlp_bytes(&self.ommers_hash),
      rlp_bytes(&self.beneficiary),
      rlp_bytes(&self.state_root),
      rlp_bytes(&self.transactions_root),
      rlp_bytes(&self.receipts_root),
      rlp_bytes(&self.bloom),
      rlp_natural(&self.difficulty),
      rlp_natural(&self.number),
      rlp_natural(&self.gas_limit),
      rlp_natural(&self.gas_used),
      rlp_natural(&self.timestamp),
      rlp_bytes(&self.extra_data),
      rlp_bytes(&self.mix_hash),
      rlp_bytes(&self.nonce),
    ])
  }

  /// The block hash: Keccak-256 of the header's RLP.
  fn hash(&self) -> [u8; 32] {
    keccak256(&self.encode())
  }
}

struct RpcBlock {
  header: Header,
  transactions: Vec<[u8; 32]>,
  /// The hash the block claims, which chains the blocks after it.
  hash: [u8; 32],
}

struct LogEntry {
  address: [u8; 20],
  topics: Vec<[u8; 32]>,
  data: Vec<u8>,
}

struct RpcReceipt {
  bloom: Vec<u8>,
  logs: Vec<LogEntry>,
  status: Natural,
  cumulative_gas_used: Natural,
  transaction_hash: [u8; 32],
  transaction_index: Natural,
}

impl RpcReceipt {
  /// The receipt's RLP before typed transactions: status, cumulative gas,
  /// bloom and logs.
  fn encode(&self) -> Vec<u8> {
    let status = match self.status.as_slice() {
      [1] => rlp_bytes(&[1]),
      _ => rlp_bytes(&[]),
    };
    let logs: Vec<Vec<u8>> = self
      .logs
      .iter()
      .map(|l| {
        let topics: Vec<Vec<u8>> = l.topics.iter().map(|t| rlp_bytes(t)).collect();
        rlp_list(&[rlp_bytes(&l.address), rlp_list(&topics), rlp_bytes(&l.data)])
      })
      .collect();
    rlp_list(&[
      status,
      rlp_natural(&self.cumulative_gas_used),
      rlp_bytes(&self.bloom),
      rlp_list(&logs),
    ])
  }
}

fn request(at: At<'_>) -> Decoded<Request> {
  let o = at.object("EthSpvRequest")?;
  Ok(Request {
    transaction: field(&o, "transactionHash", fixed)?,
    blocks: field(&o, "blocks", |at| at.list(block))?,
    receipts: field(&o, "receipts", |at| at.list(receipt))?,
  })
}

fn field<'a, T>(o: &Obj<'a>, key: &'a str, decoder: impl FnOnce(At<'_>) -> Decoded<T>) -> Decoded<T> {
  let member = o.required(key)?;
  decoder(member.at())
}

fn block(at: At<'_>) -> Decoded<RpcBlock> {
  let o = at.object("Block")?;
  let header = Header {
    parent_hash: field(&o, "parentHash", fixed)?,
    ommers_hash: field(&o, "sha3Uncles", fixed)?,
    beneficiary: field(&o, "miner", |at| within(at, "Beneficiary", fixed))?,
    state_root: field(&o, "stateRoot", fixed)?,
    transactions_root: field(&o, "transactionsRoot", fixed)?,
    receipts_root: field(&o, "receiptsRoot", fixed)?,
    bloom: field(&o, "logsBloom", |at| fixed::<256>(at).map(|b| b.to_vec()))?,
    difficulty: field(&o, "difficulty", quantity)?,
    number: field(&o, "number", quantity)?,
    gas_limit: field(&o, "gasLimit", quantity)?,
    gas_used: field(&o, "gasUsed", quantity)?,
    timestamp: field(&o, "timestamp", |at| within(at, "Timestamp", word64))?,
    extra_data: field(&o, "extraData", hex_bytes)?,
    mix_hash: field(&o, "mixHash", fixed)?,
    nonce: field(&o, "nonce", |at| within(at, "Nonce", fixed))?,
  };
  let transactions = field(&o, "transactions", |at| at.list(fixed))?;
  field(&o, "uncles", |at| at.list(fixed::<32>))?;
  let hash = field(&o, "hash", fixed)?;
  field(&o, "totalDifficulty", quantity)?;
  field(&o, "size", quantity)?;
  Ok(RpcBlock {
    header,
    transactions,
    hash,
  })
}

fn receipt(at: At<'_>) -> Decoded<RpcReceipt> {
  let o = at.object("RpcReceipt")?;
  field(&o, "gasUsed", quantity)?;
  let bloom = field(&o, "logsBloom", |at| fixed::<256>(at).map(|b| b.to_vec()))?;
  let logs = field(&o, "logs", |at| at.list(log_entry))?;
  let status = field(&o, "status", quantity)?;
  field(&o, "blockHash", fixed::<32>)?;
  field(&o, "blockNumber", quantity)?;
  field(&o, "contractAddress", optional_address)?;
  let cumulative_gas_used = field(&o, "cumulativeGasUsed", quantity)?;
  field(&o, "from", fixed::<20>)?;
  field(&o, "to", optional_address)?;
  let transaction_hash = field(&o, "transactionHash", fixed)?;
  let transaction_index = field(&o, "transactionIndex", quantity)?;
  Ok(RpcReceipt {
    bloom,
    logs,
    status,
    cumulative_gas_used,
    transaction_hash,
    transaction_index,
  })
}

fn log_entry(at: At<'_>) -> Decoded<LogEntry> {
  let o = at.object("RpcLogEntry")?;
  let address = field(&o, "address", fixed)?;
  let topics = field(&o, "topics", |at| at.list(fixed))?;
  let data = field(&o, "data", hex_bytes)?;
  field(&o, "blockHash", fixed::<32>)?;
  field(&o, "blockNumber", quantity)?;
  field(&o, "logIndex", quantity)?;
  field(&o, "removed", |at| match at.json {
    Json::Bool(_) => Ok(()),
    j => fail(at.path, format!("expected Bool, but encountered {}", type_name(j))),
  })?;
  field(&o, "transactionHash", fixed::<32>)?;
  field(&o, "transactionIndex", quantity)?;
  Ok(LogEntry { address, topics, data })
}

fn optional_address(at: At<'_>) -> Decoded<()> {
  match at.json {
    Json::Null => Ok(()),
    _ => fixed::<20>(at).map(|_| ()),
  }
}

/// The bridge's `JsonCtx`: a decoder whose failures name `label` in their
/// path.
fn within<T>(at: At<'_>, label: &str, decoder: impl FnOnce(At<'_>) -> Decoded<T>) -> Decoded<T> {
  let path = Path::Key(at.path, label);
  decoder(At {
    json: at.json,
    path: &path,
  })
}

/// `strip0x`.
fn strip_0x<'t>(at: At<'_>, text: &'t str) -> Decoded<&'t str> {
  match text.strip_prefix("0x") {
    Some(rest) => Ok(rest),
    None => fail(at.path, format!("Missing hex prefix 0x in {}", show::string(text))),
  }
}

/// `HexBytes ByteString`: `0x` and hex digits.
fn hex_bytes(at: At<'_>) -> Decoded<Vec<u8>> {
  let text = at.text_named("HexBytes")?;
  let digits = strip_0x(at, text)?;
  decode_base16(digits.as_bytes()).or_else(|e| fail(at.path, e.to_string()))
}

/// `HexBytes (BytesN n)`: hex bytes of exactly `N` bytes.
fn fixed<const N: usize>(at: At<'_>) -> Decoded<[u8; N]> {
  let label = format!("HexBytes (BytesN {N}");
  let path = Path::Key(at.path, &label);
  let at = At {
    json: at.json,
    path: &path,
  };
  let bytes = hex_bytes(at)?;
  <[u8; N]>::try_from(bytes).or_else(|_| fail(at.path, "bytesN: initialized with wrong number of bytes"))
}

/// The hex digits `Data.Text.Read.hexadecimal` reads, after an optional
/// second `0x`, and what follows them.
fn hexadecimal(text: &str) -> Option<(&str, &str)> {
  let text = text
    .strip_prefix("0x")
    .or_else(|| text.strip_prefix("0X"))
    .unwrap_or(text);
  let end = text.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(text.len());
  (end > 0).then(|| text.split_at(end))
}

/// Hex digits as a natural number's minimal big-endian bytes.
fn natural_from_hex(digits: &str) -> Natural {
  let digits = digits.trim_start_matches('0');
  let padded = if digits.len() % 2 == 1 {
    format!("0{digits}")
  } else {
    digits.to_owned()
  };
  decode_base16(padded.as_bytes()).unwrap_or_default()
}

fn decimal_of_hex(digits: &str) -> String {
  Integer::parse_radix(digits, 16).map_or_else(String::new, |i| i.to_string())
}

/// `HexQuantity Natural`.
fn quantity(at: At<'_>) -> Decoded<Natural> {
  let text = at.text_named("HexQuantity")?;
  let digits = strip_0x(at, text)?;
  match hexadecimal(digits) {
    None => fail(at.path, "input does not start with a hexadecimal digit"),
    Some((hex, "")) => Ok(natural_from_hex(hex)),
    Some((hex, _)) => fail(
      at.path,
      format!("pending characters after parsing {}", decimal_of_hex(hex)),
    ),
  }
}

/// `HexQuantity Word64`, which also refuses leading zeros.
fn word64(at: At<'_>) -> Decoded<Natural> {
  let text = at.text_named("HexQuantity")?;
  let digits = strip_0x(at, text)?;
  if digits == "0" {
    return Ok(Vec::new());
  }
  if digits.starts_with('0') {
    return fail(
      at.path,
      format!("Invalid HexQuantity: leading 0 digits. {}", show::string(digits)),
    );
  }
  match hexadecimal(digits) {
    None => fail(at.path, "input does not start with a hexadecimal digit"),
    Some((hex, "")) => {
      let n = natural_from_hex(hex);
      if n.len() > 8 {
        return fail(at.path, format!("value out of bounds: {}", decimal_of_hex(hex)));
      }
      Ok(n)
    },
    Some((hex, _)) => fail(
      at.path,
      format!("pending characters after parsing {}", decimal_of_hex(hex)),
    ),
  }
}

fn length_prefix(out: &mut Vec<u8>, short: u8, len: usize) {
  if len < 56 {
    out.push(short + u8::try_from(len).unwrap_or(0));
  } else {
    let len = natural_of(len as u64);
    out.push(short + 55 + u8::try_from(len.len()).unwrap_or(0));
    out.extend_from_slice(&len);
  }
}

fn rlp_bytes(b: &[u8]) -> Vec<u8> {
  if let [single] = b
    && *single < 0x80
  {
    return vec![*single];
  }
  let mut out = Vec::with_capacity(b.len() + 9);
  length_prefix(&mut out, 0x80, b.len());
  out.extend_from_slice(b);
  out
}

fn rlp_natural(n: &Natural) -> Vec<u8> {
  rlp_bytes(n)
}

fn rlp_list(items: &[Vec<u8>]) -> Vec<u8> {
  let len = items.iter().map(Vec::len).sum();
  let mut out = Vec::with_capacity(len + 9);
  length_prefix(&mut out, 0xc0, len);
  for item in items {
    out.extend_from_slice(item);
  }
  out
}

/// Nibbles of a key, each `0..16`.
type Nibbles = Vec<u8>;

fn nibbles(key: &[u8]) -> Nibbles {
  key.iter().flat_map(|b| [b >> 4, b & 0x0f]).collect()
}

/// The hex-prefix encoding of a leaf's (`leaf`) or extension's path.
fn hex_prefix(path: &[u8], leaf: bool) -> Vec<u8> {
  let flag = if leaf { 2 } else { 0 };
  let mut out = Vec::with_capacity(path.len() / 2 + 1);
  let rest = if path.len() % 2 == 1 {
    out.push(16 * (flag + 1) + path[0]);
    &path[1..]
  } else {
    out.push(16 * flag);
    path
  };
  for pair in rest.chunks(2) {
    out.push(16 * pair[0] + pair[1]);
  }
  out
}

enum Node {
  Empty,
  Leaf(Nibbles, Vec<u8>),
  Extension(Nibbles, Box<Node>),
  Branch(Vec<Node>, Option<Vec<u8>>),
}

impl Node {
  fn encode(&self) -> Vec<u8> {
    match self {
      Self::Empty => rlp_bytes(&[]),
      Self::Leaf(path, value) => rlp_list(&[rlp_bytes(&hex_prefix(path, true)), rlp_bytes(value)]),
      Self::Extension(path, child) => rlp_list(&[rlp_bytes(&hex_prefix(path, false)), child.reference()]),
      Self::Branch(children, value) => {
        let mut items: Vec<Vec<u8>> = children.iter().map(Node::reference).collect();
        items.push(rlp_bytes(value.as_deref().unwrap_or_default()));
        rlp_list(&items)
      },
    }
  }

  /// How a parent refers to the node: inline under 32 bytes, else by the
  /// hash of its encoding.
  fn reference(&self) -> Vec<u8> {
    match self {
      Self::Empty => rlp_bytes(&[]),
      node => {
        let encoded = node.encode();
        if encoded.len() < 32 {
          encoded
        } else {
          rlp_bytes(&keccak256(&encoded))
        }
      },
    }
  }

  /// Whether the parent refers to this node by its hash, so that a proof
  /// carries it.
  fn is_hashed(&self) -> bool {
    !matches!(self, Self::Empty) && self.encode().len() >= 32
  }
}

/// A Merkle Patricia trie built from all of its entries at once.
struct Trie {
  root: Node,
}

/// A proof of a key's value, or of its absence.
struct TrieProof {
  key: Vec<u8>,
  value: Option<Vec<u8>>,
  nodes: Vec<Vec<u8>>,
  root: [u8; 32],
}

impl TrieProof {
  /// `(key, value or (), nodes, root)`.
  fn encode(&self) -> Vec<u8> {
    let value = match &self.value {
      Some(v) => rlp_bytes(v),
      None => rlp_list(&[]),
    };
    let nodes: Vec<Vec<u8>> = self.nodes.iter().map(|n| rlp_bytes(n)).collect();
    rlp_list(&[rlp_bytes(&self.key), value, rlp_list(&nodes), rlp_bytes(&self.root)])
  }
}

impl Trie {
  /// The trie over `entries`; a key given twice with different values is
  /// refused.
  fn new(entries: &[(Vec<u8>, Vec<u8>)]) -> Result<Self, String> {
    let mut sorted: Vec<(Nibbles, &[u8])> = entries.iter().map(|(k, v)| (nibbles(k), v.as_slice())).collect();
    sorted.sort_unstable();
    Ok(Self { root: build(&sorted)? })
  }

  fn proof(&self, key: &[u8]) -> TrieProof {
    let root_encoding = self.root.encode();
    let mut nodes = vec![root_encoding.clone()];
    let path = nibbles(key);
    let mut rest = path.as_slice();
    let mut node = &self.root;
    let value = loop {
      match node {
        Node::Empty => break None,
        Node::Leaf(k, v) => break (k.as_slice() == rest).then(|| v.clone()),
        Node::Extension(k, child) => {
          let Some(after) = rest.strip_prefix(k.as_slice()) else {
            break None;
          };
          rest = after;
          node = child;
        },
        Node::Branch(children, v) => {
          let Some((first, after)) = rest.split_first() else {
            break v.clone();
          };
          let child = &children[usize::from(*first)];
          if matches!(child, Node::Empty) {
            break None;
          }
          rest = after;
          node = child;
        },
      }
      if node.is_hashed() {
        nodes.push(node.encode());
      }
    };
    TrieProof {
      key: key.to_vec(),
      value,
      nodes,
      root: keccak256(&root_encoding),
    }
  }
}

/// `createTrie` over keys sorted by nibbles.
fn build(entries: &[(Nibbles, &[u8])]) -> Result<Node, String> {
  match entries {
    [] => Ok(Node::Empty),
    [(path, value)] => Ok(Node::Leaf(path.clone(), value.to_vec())),
    _ if entries
      .iter()
      .all(|(k, _)| !k.is_empty() && k.first() == entries[0].0.first()) =>
    {
      let common = shared_prefix(entries);
      let rest: Vec<(Nibbles, &[u8])> = entries.iter().map(|(k, v)| (k[common..].to_vec(), *v)).collect();
      Ok(Node::Extension(
        entries[0].0[..common].to_vec(),
        Box::new(build(&rest)?),
      ))
    },
    _ => {
      let mut children: Vec<Node> = (0..16).map(|_| Node::Empty).collect();
      let mut value = None;
      let mut i = 0;
      while i < entries.len() {
        let first = entries[i].0.first().copied();
        let end = entries[i..]
          .iter()
          .position(|(k, _)| k.first().copied() != first)
          .map_or(entries.len(), |n| i + n);
        let group = &entries[i..end];
        match first {
          None => {
            if group.iter().any(|(_, v)| *v != group[0].1) {
              return Err("ConflictingEntries".to_owned());
            }
            value = Some(group[0].1.to_vec());
          },
          Some(nibble) => {
            let rest: Vec<(Nibbles, &[u8])> = group.iter().map(|(k, v)| (k[1..].to_vec(), *v)).collect();
            children[usize::from(nibble)] = build(&rest)?;
          },
        }
        i = end;
      }
      Ok(Node::Branch(children, value))
    },
  }
}

/// The common prefix of keys that share their first nibble, at least one
/// nibble, and shorter than every key.
fn shared_prefix(entries: &[(Nibbles, &[u8])]) -> usize {
  let mut i = 1;
  while entries.iter().all(|(k, _)| k.len() > i) && entries.iter().all(|(k, _)| k[i] == entries[0].0[i]) {
    i += 1;
  }
  i
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rlp_encodes_as_the_yellow_paper_does() {
    assert_eq!(rlp_bytes(&[]), vec![0x80]);
    assert_eq!(rlp_bytes(&[0x7f]), vec![0x7f]);
    assert_eq!(rlp_bytes(&[0x80]), vec![0x81, 0x80]);
    assert_eq!(rlp_natural(&natural_of(0)), vec![0x80]);
    assert_eq!(rlp_natural(&natural_of(1024)), vec![0x82, 0x04, 0x00]);
    assert_eq!(rlp_list(&[]), vec![0xc0]);
    let long = vec![0; 60];
    assert_eq!(&rlp_bytes(&long)[..2], &[0xb8, 60]);
  }

  #[test]
  fn an_empty_trie_hashes_to_ethereums_empty_root() {
    let trie = Trie::new(&[]).expect("a trie");
    assert_eq!(
      encode_base16(&trie.proof(&[0x80]).root),
      "56e81f171bcc55a6ff8345e692c0f86e5b48e01b996cadc001622fb5e363b421"
    );
  }
}
