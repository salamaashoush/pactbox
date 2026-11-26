//! What the mempool's P2P API carries, in Chainweb's JSON: `getPending`'s
//! answer and high-water mark, `member`'s and `lookup`'s hashes and
//! results, and `insert`'s transactions.

use kda_pact_crypto::PactHash;
use kda_pact_value::json::{Json, array};

use crate::transaction::Transaction;

/// Where a peer's view of a pool's recent insertions stands: the pool's
/// nonce, which changes when the pool is recreated, and the id of the
/// next insertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HighwaterMark {
  pub nonce: i64,
  pub tx_id: i64,
}

/// `getPending`'s answer: pending hashes and the pool's high-water mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTransactions {
  pub hashes: Vec<PactHash>,
  pub high_water_mark: HighwaterMark,
}

/// A transaction looked up by hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookupResult<T> {
  Missing,
  Pending(T),
}

impl<T> LookupResult<T> {
  pub fn map<U>(self, f: impl FnOnce(T) -> U) -> LookupResult<U> {
    match self {
      Self::Missing => LookupResult::Missing,
      Self::Pending(t) => LookupResult::Pending(f(t)),
    }
  }
}

fn string(s: &str) -> String {
  Json::String(s.to_owned()).to_text()
}

impl PendingTransactions {
  /// `{"hashes":[...],"highwaterMark":[nonce,id]}`.
  #[must_use]
  pub fn to_json(&self) -> String {
    let hashes: Vec<String> = self.hashes.iter().map(|h| string(&h.to_text())).collect();
    format!(
      "{{\"hashes\":[{}],\"highwaterMark\":[{},{}]}}",
      hashes.join(","),
      self.high_water_mark.nonce,
      self.high_water_mark.tx_id
    )
  }

  /// Reads the JSON [`PendingTransactions::to_json`] writes.
  #[must_use]
  pub fn from_json(text: &str) -> Option<Self> {
    let json = Json::parse(text)?;
    let Json::Array(hashes) = json.get("hashes")? else {
      return None;
    };
    let hashes = hashes
      .iter()
      .map(|h| h.as_str().and_then(PactHash::parse))
      .collect::<Option<Vec<_>>>()?;
    let Json::Array(mark) = json.get("highwaterMark")? else {
      return None;
    };
    let int = |j: &Json| match j {
      Json::Number(n) => n.parse::<i64>().ok(),
      _ => None,
    };
    let [nonce, tx_id] = mark.as_slice() else {
      return None;
    };
    Some(Self {
      hashes,
      high_water_mark: HighwaterMark {
        nonce: int(nonce)?,
        tx_id: int(tx_id)?,
      },
    })
  }
}

impl LookupResult<String> {
  /// `{"tag":"Missing"}` or `{"tag":"Pending","contents":<transaction>}`.
  #[must_use]
  pub fn to_json(&self) -> String {
    match self {
      Self::Missing => "{\"tag\":\"Missing\"}".to_owned(),
      Self::Pending(t) => format!("{{\"tag\":\"Pending\",\"contents\":{}}}", string(t)),
    }
  }

  /// Reads the JSON [`LookupResult::to_json`] writes.
  #[must_use]
  pub fn from_json(text: &str) -> Option<Self> {
    Self::from_value(&Json::parse(text)?)
  }

  fn from_value(json: &Json) -> Option<Self> {
    match json.get("tag")?.as_str()? {
      "Missing" => Some(Self::Missing),
      "Pending" => Some(Self::Pending(json.get("contents")?.as_str()?.to_owned())),
      _ => None,
    }
  }
}

/// `member`'s and `lookup`'s request: `[<hash>, ...]`.
#[must_use]
pub fn hashes_json(hashes: &[PactHash]) -> String {
  let mut out = String::new();
  array(&mut out, hashes, |out, h| out.push_str(&string(&h.to_text())));
  out
}

/// Reads [`hashes_json`]'s JSON.
#[must_use]
pub fn parse_hashes(text: &str) -> Option<Vec<PactHash>> {
  Json::parse(text)?
    .as_array()?
    .iter()
    .map(|h| h.as_str().and_then(PactHash::parse))
    .collect()
}

/// `member`'s answer: `[true, false, ...]`.
#[must_use]
pub fn members_json(members: &[bool]) -> String {
  let mut out = String::new();
  array(&mut out, members, |out, m| {
    out.push_str(if *m { "true" } else { "false" });
  });
  out
}

/// Reads [`members_json`]'s JSON.
#[must_use]
pub fn parse_members(text: &str) -> Option<Vec<bool>> {
  Json::parse(text)?
    .as_array()?
    .iter()
    .map(|m| match m {
      Json::Bool(b) => Some(*b),
      _ => None,
    })
    .collect()
}

/// `lookup`'s answer, a result for each hash asked.
#[must_use]
pub fn lookups_json(results: &[LookupResult<String>]) -> String {
  let mut out = String::new();
  array(&mut out, results, |out, r| out.push_str(&r.to_json()));
  out
}

/// Reads [`lookups_json`]'s JSON.
#[must_use]
pub fn parse_lookups(text: &str) -> Option<Vec<LookupResult<String>>> {
  Json::parse(text)?
    .as_array()?
    .iter()
    .map(LookupResult::from_value)
    .collect()
}

/// `insert`'s request: each transaction's encoding as a JSON string.
#[must_use]
pub fn transactions_json(txs: &[Transaction]) -> String {
  let mut out = String::new();
  array(&mut out, txs, |out, t| out.push_str(&string(&t.encode())));
  out
}

/// Reads [`transactions_json`]'s JSON: the transactions' encodings, each
/// still to decode.
#[must_use]
pub fn parse_transactions(text: &str) -> Option<Vec<String>> {
  Json::parse(text)?
    .as_array()?
    .iter()
    .map(|t| t.as_str().map(str::to_owned))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bodies_read_as_chainwebs() {
    let pending = PendingTransactions {
      hashes: vec![PactHash::from_bytes([0; 32])],
      high_water_mark: HighwaterMark { nonce: -3, tx_id: 7 },
    };
    let text = pending.to_json();
    assert_eq!(
      text,
      "{\"hashes\":[\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"],\"highwaterMark\":[-3,7]}"
    );
    assert_eq!(PendingTransactions::from_json(&text), Some(pending));
    let found = LookupResult::Pending("{\"a\":1}".to_owned());
    assert_eq!(found.to_json(), "{\"tag\":\"Pending\",\"contents\":\"{\\\"a\\\":1}\"}");
    assert_eq!(LookupResult::from_json(&found.to_json()), Some(found));
    assert_eq!(LookupResult::<String>::Missing.to_json(), "{\"tag\":\"Missing\"}");
  }
}
