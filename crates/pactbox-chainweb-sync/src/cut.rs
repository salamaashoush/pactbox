//! A cut as nodes tell each other about it (`GET /cut`, `PUT /cut`): each
//! chain's head height and hash, with the cut's weight, height and id as
//! the node claims them, and for a cut a peer pushes, the peer it came
//! from and any headers and payloads (without outputs) it attached. The
//! claims only order the cuts a node is offered; what it adopts is
//! computed from the headers themselves, and an attachment is used only
//! for the hash its contents hash to.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use pactbox_chainweb_header::difficulty::{add_weight, cmp_weight};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::{PayloadData, PayloadHash};
use pactbox_chainweb_version::ChainId;
use pactbox_chainweb_version::hash_map::chain_order_on;
use pactbox_crypto::{decode_base64url, encode_base64url, sha512_256};
use pactbox_value::json::{Json, string};

use crate::peer::PeerInfo;

/// Chainweb's `CutHashes`. Chainweb keeps the chains in a `HashMap`, whose
/// order its JSON and the cut's id follow ([`chain_order_on`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutHashes {
  pub hashes: BTreeMap<ChainId, (u64, BlockHash)>,
  /// The peer that pushed the cut.
  pub origin: Option<PeerInfo>,
  /// The claimed cut weight, a 256-bit little-endian number.
  pub weight: [u8; 32],
  /// The claimed cut height, the sum of the heads' heights.
  pub height: u64,
  /// The version's name.
  pub instance: String,
  /// The SHA-512/256 of the heads' hashes in the chains' `HashMap` order.
  pub id: [u8; 32],
  /// Headers the pushing node attached, by their hash.
  pub headers: BTreeMap<BlockHash, BlockHeader>,
  /// Payloads the pushing node attached, without outputs, by their hash.
  pub payloads: BTreeMap<PayloadHash, PayloadData>,
  /// Payloads a Chainweb Revolution node attached, each in its provider's
  /// encoding, by the hash it claims.
  pub encoded: BTreeMap<PayloadHash, Vec<u8>>,
}

impl CutHashes {
  /// The cut of these heads, one per chain: its height and weight summed
  /// over them, its id from their hashes in the chains' `HashMap` order.
  #[must_use]
  pub fn of<'h>(heads: impl IntoIterator<Item = &'h BlockHeader>, instance: &str, origin: Option<PeerInfo>) -> Self {
    let mut hashes = BTreeMap::new();
    let mut weight = [0u8; 32];
    for h in heads {
      hashes.insert(h.chain(), (h.height(), h.hash()));
      weight = add_weight(&weight, h.weight());
    }
    let ids: Vec<u8> = in_map_order(instance, &hashes)
      .flat_map(|(_, (_, hash))| hash.0)
      .collect();
    Self {
      height: hashes.values().map(|(h, _)| *h).sum(),
      hashes,
      origin,
      weight,
      instance: instance.to_owned(),
      id: sha512_256(&[&ids]),
      headers: BTreeMap::new(),
      payloads: BTreeMap::new(),
      encoded: BTreeMap::new(),
    }
  }

  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let json = Json::parse(text)?;
    let Json::Object(hashes) = json.get("hashes")? else {
      return None;
    };
    let hashes = hashes
      .iter()
      .map(|(chain, entry)| {
        let Json::Number(height) = entry.get("height")? else {
          return None;
        };
        let hash = BlockHash::parse(entry.get("hash")?.as_str()?)?;
        Some((chain.parse().ok()?, (height.parse().ok()?, hash)))
      })
      .collect::<Option<_>>()?;
    let origin = match json.get("origin")? {
      Json::Null => None,
      origin => Some(PeerInfo::from_json(origin)?),
    };
    let Json::Number(height) = json.get("height")? else {
      return None;
    };
    let bytes32 = |key: &str| -> Option<[u8; 32]> {
      decode_base64url(json.get(key)?.as_str()?.as_bytes())
        .ok()?
        .try_into()
        .ok()
    };
    let headers = match json.get("headers") {
      None => BTreeMap::new(),
      Some(Json::Object(attached)) => attached
        .iter()
        .map(|(key, bytes)| {
          let bytes = decode_base64url(bytes.as_str()?.as_bytes()).ok()?;
          let (header, carried) = BlockHeader::decode(&bytes)?;
          (header.hash() == carried && BlockHash::parse(key)? == carried).then_some((carried, header))
        })
        .collect::<Option<_>>()?,
      Some(_) => return None,
    };
    let mut payloads = BTreeMap::new();
    let mut encoded = BTreeMap::new();
    match json.get("payloads") {
      None => {},
      Some(Json::Object(attached)) => {
        for (key, data) in attached {
          let hash = PayloadHash::parse(key)?;
          if let Some(text) = data.as_str() {
            encoded.insert(hash, decode_base64url(text.as_bytes()).ok()?);
          } else {
            let data = PayloadData::from_json(data).ok()?;
            if hash != data.payload.hash {
              return None;
            }
            payloads.insert(hash, data);
          }
        }
      },
      Some(_) => return None,
    }
    Some(Self {
      hashes,
      origin,
      weight: bytes32("weight")?,
      height: height.parse().ok()?,
      instance: json.get("instance")?.as_str()?.to_owned(),
      id: bytes32("id")?,
      headers,
      payloads,
      encoded,
    })
  }

  /// Chainweb's JSON, in its key order.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::from("{\"hashes\":{");
    for (i, (chain, (height, hash))) in in_map_order(&self.instance, &self.hashes).enumerate() {
      if i > 0 {
        out.push(',');
      }
      string(&mut out, &chain.to_string());
      out.push_str(":{\"height\":");
      out.push_str(&height.to_string());
      out.push_str(",\"hash\":");
      string(&mut out, &hash.to_string());
      out.push('}');
    }
    out.push_str("},\"origin\":");
    match &self.origin {
      Some(o) => o.write_json(&mut out),
      None => out.push_str("null"),
    }
    out.push_str(",\"weight\":");
    string(&mut out, &encode_base64url(&self.weight));
    out.push_str(",\"height\":");
    out.push_str(&self.height.to_string());
    out.push_str(",\"instance\":");
    string(&mut out, &self.instance);
    out.push_str(",\"id\":");
    string(&mut out, &encode_base64url(&self.id));
    if !self.headers.is_empty() {
      out.push_str(",\"headers\":{");
      for (i, (hash, header)) in self.headers.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(&mut out, &hash.to_string());
        out.push(':');
        string(&mut out, &encode_base64url(&header.encode()));
      }
      out.push('}');
    }
    if !self.payloads.is_empty() || !self.encoded.is_empty() {
      out.push_str(",\"payloads\":{");
      let data = self.payloads.iter().map(|(hash, data)| (hash, data.to_json()));
      let encoded = self.encoded.iter().map(|(hash, bytes)| {
        let mut text = String::new();
        string(&mut text, &encode_base64url(bytes));
        (hash, text)
      });
      for (i, (hash, value)) in data.chain(encoded).enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(&mut out, &hash.to_string());
        out.push(':');
        out.push_str(&value);
      }
      out.push('}');
    }
    out.push('}');
    out
  }

  #[must_use]
  pub fn min_height(&self) -> Option<u64> {
    self.hashes.values().map(|(h, _)| *h).min()
  }

  #[must_use]
  pub fn max_height(&self) -> Option<u64> {
    self.hashes.values().map(|(h, _)| *h).max()
  }

  /// Chainweb's order of offered cuts: the claimed weight.
  #[must_use]
  pub fn cmp_weight(&self, other: &Self) -> Ordering {
    cmp_weight(&self.weight, &other.weight)
  }
}

fn in_map_order<'a>(
  instance: &str,
  hashes: &'a BTreeMap<ChainId, (u64, BlockHash)>,
) -> impl Iterator<Item = (&'a ChainId, &'a (u64, BlockHash))> {
  let mut entries: Vec<_> = hashes.iter().collect();
  entries.sort_by_cached_key(|(c, _)| chain_order_on(instance, **c));
  entries.into_iter()
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A bootstrap node's `GET /cut`, cut down to two chains.
  const CUT: &str = r#"{"hashes":{"16":{"height":7439218,"hash":"aXwJzLxIEjGaXxvNzqb5ZgQ9nvgjAsFMK4vlJrVSrUY"},"9":{"height":7439219,"hash":"RauiQmilvFxXJ9UNx0uvEDEKCUGhJZvJPZ5nKhwJXl8"}},"origin":null,"weight":"PnRd75EVCIm_Ny8AAAAAAAAAAAAAAAAAAAAAAAAAAAA","height":148784361,"instance":"mainnet01","id":"OZvxN63ByziX1HgQUDTvlGW5R8koTi8Kd5ERUPafkoQ"}"#;

  #[test]
  fn reads_a_nodes_cut() {
    let cut = CutHashes::parse(CUT).expect("a cut");
    assert_eq!(cut.instance, "mainnet01");
    assert_eq!(cut.height, 148_784_361);
    assert_eq!(cut.min_height(), Some(7_439_218));
    assert_eq!(cut.max_height(), Some(7_439_219));
    assert_eq!(
      cut.hashes.get(&ChainId(9)).map(|(_, h)| h.to_string()).as_deref(),
      Some("RauiQmilvFxXJ9UNx0uvEDEKCUGhJZvJPZ5nKhwJXl8")
    );
    let mut lighter = cut.clone();
    lighter.weight[0] = lighter.weight[0].wrapping_sub(1);
    assert_eq!(cut.cmp_weight(&lighter), Ordering::Greater);
    assert_eq!(CutHashes::parse(&CUT.replace("PnRd", "PnR")), None);
  }

  #[test]
  fn a_pushed_cut_carries_headers_and_payloads() {
    let v = pactbox_chainweb_version::ChainwebVersion::development();
    let payload = pactbox_chainweb_payload::PayloadWithOutputs::new(
      pactbox_chainweb_payload::BlockTransactions {
        miner_data: b"{}".to_vec(),
        transactions: vec![b"tx".to_vec()],
      },
      pactbox_chainweb_payload::BlockOutputs {
        coinbase: b"cb".to_vec(),
        outputs: vec![b"out".to_vec()],
      },
    );
    let header = pactbox_chainweb_header::genesis_header(&v, ChainId(0), payload.payload.hash).expect("a header");
    let mut cut = CutHashes::of([&header], "development", None);
    let data = PayloadData::parse(&payload.data_json()).expect("its data");
    cut.headers.insert(header.hash(), header.clone());
    cut.payloads.insert(data.payload.hash, data);
    let text = cut.to_json();
    assert!(text.contains("\"headers\":{"), "{text}");
    assert_eq!(CutHashes::parse(&text), Some(cut.clone()));
    // An attachment filed under another hash than its own is refused.
    let (head, attached) = text.split_once("\"headers\":{").expect("attached headers");
    let wrong = format!(
      "{head}\"headers\":{{{}",
      attached.replacen(&header.hash().to_string(), &BlockHash([0; 32]).to_string(), 1)
    );
    assert_eq!(CutHashes::parse(&wrong), None);
  }

  /// A Chainweb Revolution node attaches each payload in its provider's
  /// encoding, as base64url text.
  #[test]
  fn a_pushed_cut_carries_encoded_payloads() {
    let mut cut = CutHashes::parse(CUT).expect("a cut");
    cut.encoded.insert(PayloadHash([3; 32]), vec![11, 0, 0, 0, 25]);
    let text = cut.to_json();
    assert!(
      text.ends_with(&format!("\"payloads\":{{\"{}\":\"CwAAABk\"}}}}", PayloadHash([3; 32]))),
      "{text}"
    );
    assert_eq!(CutHashes::parse(&text), Some(cut));
  }

  #[test]
  fn a_pushed_cut_names_its_origin() {
    let mut cut = CutHashes::parse(CUT).expect("a cut");
    cut.origin = PeerInfo::parse("SCtJvfEZERlpWJCGF8H8t4gLtMbhaUvAoDATCei82x0@203.0.113.10:1789");
    let text = cut.to_json();
    assert!(text.contains(
      r#""origin":{"id":"SCtJvfEZERlpWJCGF8H8t4gLtMbhaUvAoDATCei82x0","address":{"hostname":"203.0.113.10","port":1789}}"#
    ));
    assert_eq!(CutHashes::parse(&text), Some(cut.clone()));
    cut.origin = None;
    // In the order a `HashMap ChainId` lists the two chains.
    assert_eq!(cut.to_json(), CUT);
  }
}
