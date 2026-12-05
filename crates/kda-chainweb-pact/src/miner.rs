//! The account a chain's blocks pay: its coinbase reward and the gas
//! fees of the commands in them.

use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};

use kda_pact_num::{Decimal, Integer};
use kda_pact_value::json::{Json, array, string};
use kda_pact_value::{Field, Object, PactValue};

/// A miner: its account and the keyset guarding it, which a coinbase
/// creates the account with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Miner {
  pub account: String,
  pub predicate: String,
  /// Ascending, as Chainweb keeps them in a set.
  pub public_keys: Vec<String>,
}

impl Miner {
  /// Chainweb's `noMiner`, which local execution and a node without a
  /// configured miner use: the account `NoMiner`, guarded by no keys.
  #[must_use]
  pub fn none() -> Self {
    Self {
      account: "NoMiner".to_owned(),
      predicate: "<".to_owned(),
      public_keys: Vec::new(),
    }
  }

  /// An account guarded by all of `keys`.
  #[must_use]
  pub fn new(account: impl Into<String>, keys: impl IntoIterator<Item = String>) -> Self {
    Self {
      account: account.into(),
      predicate: "keys-all".to_owned(),
      public_keys: keys.into_iter().collect::<BTreeSet<_>>().into_iter().collect(),
    }
  }

  /// The miner data a block's payload records.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::from("{\"account\":");
    string(&mut out, &self.account);
    out.push_str(",\"predicate\":");
    string(&mut out, &self.predicate);
    out.push_str(",\"public-keys\":");
    array(&mut out, &self.public_keys, |out, k| string(out, k));
    out.push('}');
    out
  }

  /// The miner a block's payload records, as [`Miner::to_json`] writes
  /// it; the keys stay in the order they were recorded.
  #[must_use]
  pub fn from_json(bytes: &[u8]) -> Option<Self> {
    let json = Json::parse(std::str::from_utf8(bytes).ok()?)?;
    let text = |key: &str| json.get(key).and_then(Json::as_str).map(str::to_owned);
    let public_keys = json
      .get("public-keys")?
      .as_array()?
      .iter()
      .map(|k| k.as_str().map(str::to_owned))
      .collect::<Option<Vec<_>>>()?;
    Some(Self {
      account: text("account")?,
      predicate: text("predicate")?,
      public_keys,
    })
  }

  /// The keyset as coinbase and gas redemption pass it in message data.
  pub(crate) fn keyset(&self) -> PactValue {
    let keys = self.public_keys.iter().map(|k| PactValue::String(k.as_str().into()));
    PactValue::Object(Arc::new(Object::from_fields([
      (Field("keys".into()), PactValue::List(keys.collect())),
      (Field("pred".into()), PactValue::String(self.predicate.as_str().into())),
    ])))
  }
}

/// Chainweb's miner reward table: up to each height, the reward of a block
/// summed over all chains, in `GStu`.
static REWARDS: LazyLock<Vec<(u64, u64)>> = LazyLock::new(|| {
  include_str!("../rewards/miner_rewards.csv")
    .lines()
    .filter_map(|line| {
      let (height, kda) = line.split_once(',')?;
      let gstu = Decimal::parse(kda)?.round_to(9).mantissa().to_i64()?;
      Some((height.parse().ok()?, u64::try_from(gstu).ok()?))
    })
    .collect()
});

/// A block's miner reward in `GStu` (10^-9 KDA), Chainweb's `MinerReward`:
/// what a Pact coinbase pays, in KDA, what a Minimal payload records, and
/// what an EVM block withdraws, in gwei.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MinerReward(pub u64);

impl MinerReward {
  /// The reward in KDA, with as few places as it needs.
  #[must_use]
  pub fn kda(self) -> Decimal {
    Decimal::new(9, Integer::from(i64::try_from(self.0).unwrap_or(i64::MAX))).normalize()
  }
}

/// `blockMinerReward`: the reward of a block at `height` on one of
/// `chains` chains, the table's entry at or above the height divided
/// among the chains in `GStu` with banker's rounding. Chainweb 3.2.1 divided
/// in 10^-12 KDA; on ten or twenty chains the two differ only at height
/// 125,538,056.
#[must_use]
pub fn miner_reward(height: u64, chains: usize) -> MinerReward {
  let i = REWARDS.partition_point(|(h, _)| *h < height);
  let (Some((_, total)), Ok(n)) = (REWARDS.get(i), u64::try_from(chains)) else {
    return MinerReward(0);
  };
  if n == 0 {
    return MinerReward(0);
  }
  let (q, r) = (total / n, total % n);
  let up = match (2 * r).cmp(&n) {
    std::cmp::Ordering::Less => false,
    std::cmp::Ordering::Equal => q % 2 == 1,
    std::cmp::Ordering::Greater => true,
  };
  MinerReward(q + u64::from(up))
}

/// [`miner_reward`] in KDA, as a coinbase pays it.
#[must_use]
pub fn block_reward(height: u64, chains: usize) -> Decimal {
  miner_reward(height, chains).kda()
}

/// The rewards of the blocks at heights `from` to `to` (inclusive) on
/// one of `chains` chains, summed a row of the table at a time.
#[must_use]
pub fn rewards_between(from: u64, to: u64, chains: usize) -> Decimal {
  let mut total = Decimal::from_integer(Integer::ZERO);
  let mut low = 1u64;
  for (high, _) in REWARDS.iter() {
    let (a, b) = (low.max(from), (*high).min(to));
    if a <= b {
      let blocks = Decimal::from_integer(Integer::from(i64::try_from(b - a + 1).unwrap_or(i64::MAX)));
      total = total.add(&block_reward(*high, chains).mul(&blocks));
    }
    if *high >= to {
      break;
    }
    low = high + 1;
  }
  total
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rewards_follow_chainwebs_table() {
    assert_eq!(block_reward(1, 20).to_string(), "1.1522615");
    assert_eq!(block_reward(87_600, 20).to_string(), "1.1522615");
    assert_eq!(block_reward(87_601, 20).to_string(), "1.148939");
    assert_eq!(block_reward(1, 10).to_string(), "2.304523");
    assert_eq!(block_reward(1, 3).to_string(), "7.681743333");
    assert_eq!(miner_reward(1, 98), MinerReward(235_155_408));
    assert_eq!(miner_reward(87_601, 98), MinerReward(234_477_347));
    assert_eq!(block_reward(200_000_000, 20).to_string(), "0");
    let summed = (1..=87_602).fold(Decimal::from_integer(Integer::ZERO), |t, h| t.add(&block_reward(h, 20)));
    assert_eq!(rewards_between(1, 87_602, 20), summed);
    assert_eq!(rewards_between(87_601, 87_601, 20), block_reward(87_601, 20));
    assert_eq!(rewards_between(5, 4, 20), Decimal::from_integer(Integer::ZERO));
    assert_eq!(REWARDS.len(), 1436);
  }

  /// The one height where ten and twenty chains' rewards in `GStu` differ
  /// from Chainweb 3.2.1's in 10^-12 KDA (0.00119996665 and
  /// 0.0023999333).
  #[test]
  fn rewards_in_gstu_differ_from_3_2_1_at_one_height() {
    assert_eq!(block_reward(125_538_055, 20).to_string(), "0.05");
    assert_eq!(block_reward(125_538_056, 20).to_string(), "0.001199967");
    assert_eq!(block_reward(125_538_056, 10).to_string(), "0.002399933");
    assert_eq!(block_reward(125_538_057, 20).to_string(), "0");
  }

  #[test]
  fn miner_data() {
    assert_eq!(
      Miner::none().to_json(),
      r#"{"account":"NoMiner","predicate":"<","public-keys":[]}"#
    );
    assert_eq!(
      Miner::new("m", ["b".to_owned(), "a".to_owned(), "b".to_owned()]).to_json(),
      r#"{"account":"m","predicate":"keys-all","public-keys":["a","b"]}"#
    );
    let m = Miner::new("m", ["k".to_owned()]);
    assert_eq!(Miner::from_json(m.to_json().as_bytes()), Some(m));
    assert_eq!(Miner::from_json(b"{}"), None);
  }
}
