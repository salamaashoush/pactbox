//! A cut as nodes tell each other about it (`GET /cut`): each chain's
//! head height and hash, with the cut's weight and height as the node
//! claims them. The claims only order the cuts a node is offered; what it
//! adopts is computed from the headers themselves.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use kda_chainweb_header::BlockHash;
use kda_chainweb_header::difficulty::cmp_weight;
use kda_chainweb_version::ChainId;
use kda_pact_crypto::decode_base64url;
use kda_pact_value::json::Json;

/// Chainweb's `CutHashes`, without the headers and payloads a node may
/// attach to one it pushes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutHashes {
  pub hashes: BTreeMap<ChainId, (u64, BlockHash)>,
  /// The claimed cut weight, a 256-bit little-endian number.
  pub weight: [u8; 32],
  /// The claimed cut height, the sum of the heads' heights.
  pub height: u64,
  /// The version's name.
  pub instance: String,
}

impl CutHashes {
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
    let Json::Number(height) = json.get("height")? else {
      return None;
    };
    Some(Self {
      hashes,
      weight: decode_base64url(json.get("weight")?.as_str()?.as_bytes())
        .ok()?
        .try_into()
        .ok()?,
      height: height.parse().ok()?,
      instance: json.get("instance")?.as_str()?.to_owned(),
    })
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
}
