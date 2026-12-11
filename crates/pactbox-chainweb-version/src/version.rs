//! A Chainweb network's definition: the name commands carry as their
//! `networkId`, the code its block headers commit to, its chain graphs over
//! time, where each fork activates, the upgrade transactions it runs, its
//! difficulty and genesis settings, and the rules that change with height.
//! Everything here is consensus data; the bytes of genesis payloads and
//! upgrade transactions are in `pactbox-chainweb-genesis`.

use crate::chain::ChainId;
use crate::fork::{Fork, ForkHeight, Forks, OnChains};
use crate::graph::ChainGraph;

/// A 256-bit hash target, little endian: a block's proof-of-work hash
/// must not exceed it.
pub type HashTarget = [u8; 32];

/// The largest target, the difficulty of 1.
pub const MAX_TARGET: HashTarget = [0xff; 32];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainwebVersion {
  pub name: String,
  pub code: u32,
  /// The graph the chains are braided with now.
  pub graph: ChainGraph,
  /// The graphs before `graph`, oldest first, each with the height at
  /// which the next one replaced it.
  pub earlier_graphs: Vec<(ChainGraph, u64)>,
  pub forks: Forks,
  /// The fork number this definition votes for once fork voting starts.
  pub fork_number: u32,
  /// Blocks of each fork epoch that cast votes; the rest of the epoch
  /// counts them.
  pub fork_vote_casting_length: u64,
  /// The time between blocks the difficulty adjustment aims at, in
  /// microseconds.
  pub block_delay: u64,
  /// Blocks per difficulty epoch.
  pub window: u64,
  pub genesis: Genesis,
  pub upgrades: Vec<ScheduledUpgrade>,
  pub max_block_gas_limit: Rule<Option<u64>>,
  /// How many blocks below the parent an SPV proof's root may be; `None`
  /// for any.
  pub spv_proof_root_valid_window: Rule<Option<u64>>,
  pub initial_gas_model: Rule<InitialGasModel>,
  pub verifier_plugins: Rule<&'static [&'static str]>,
  /// The signature schemes a command's signers may use, by the names
  /// commands give them.
  pub signature_schemes: OnChains<Rule<&'static [&'static str]>>,
  /// Commands whose recorded gas differs from what their evaluation
  /// charged, which a node must reproduce to arrive at the same outputs.
  pub gas_fee_quirks: Vec<GasFeeQuirk>,
  pub cheats: Cheats,
  /// What runs each chain's blocks.
  pub payload_providers: OnChains<ProviderKind>,
  /// The peers a new node first contacts, `host:port`, each with a public
  /// DNS name and a certificate a public authority signed.
  pub bootstrap_peers: &'static [&'static str],
  /// Peers from reserved address ranges (loopback, private networks) are
  /// refused, the inverse of Chainweb's `disablePeerValidation`.
  pub peer_validation: bool,
}

/// The graph in force at `height`: the first of `earlier` it is below
/// the end of, else `graph`.
pub(crate) fn graph_at<'a>(graph: &'a ChainGraph, earlier: &'a [(ChainGraph, u64)], height: u64) -> &'a ChainGraph {
  earlier
    .iter()
    .find(|(_, until)| height < *until)
    .map_or(graph, |(g, _)| g)
}

/// Whether `network` is one only the Chainweb Revolution branch defines
/// (`evm-development`, `evm-testnet`). Its nodes speak the branch's APIs;
/// a 3.2.1 network keeps 3.2.1's until a release adopts the branch's.
#[must_use]
pub fn revolution_network(network: &str) -> bool {
  matches!(network, "evm-development" | "evm-testnet")
}

impl ChainwebVersion {
  /// Whether only the Chainweb Revolution branch defines this network
  /// ([`revolution_network`]).
  #[must_use]
  pub fn is_revolution(&self) -> bool {
    revolution_network(&self.name)
  }

  /// What runs `chain`'s blocks; `None` for a chain the version has no
  /// provider for.
  #[must_use]
  pub fn provider(&self, chain: ChainId) -> Option<ProviderKind> {
    self.payload_providers.get(chain).copied()
  }

  /// The graph in force at `height`.
  #[must_use]
  pub fn graph_at(&self, height: u64) -> &ChainGraph {
    graph_at(&self.graph, &self.earlier_graphs, height)
  }

  /// The height after the last change in the version's behaviour that a
  /// height decides (a fork, an upgrade at a height, the latest graph),
  /// Chainweb's `latestBehaviorAt`.
  #[must_use]
  pub fn latest_behavior_height(&self) -> u64 {
    let upgrades = self.upgrades.iter().filter_map(|u| match u.at {
      UpgradeAt::Height(h) => Some(h),
      UpgradeAt::Fork(_) => None,
    });
    let graph = self.earlier_graphs.last().map(|(_, until)| *until);
    self
      .forks
      .block_heights()
      .chain(upgrades)
      .chain(graph)
      .max()
      .unwrap_or(0)
      + 1
  }

  /// The height of `chain`'s genesis block: 0 for the chains of the
  /// first graph, and for a chain a later graph added, the height that
  /// graph took over at. `None` for a chain no graph has.
  #[must_use]
  pub fn genesis_height(&self, chain: ChainId) -> Option<u64> {
    let mut start = 0;
    for (graph, until) in &self.earlier_graphs {
      if graph.contains(chain) {
        return Some(start);
      }
      start = *until;
    }
    self.graph.contains(chain).then_some(start)
  }

  /// The graph `chain`'s genesis header is braided with.
  #[must_use]
  pub fn genesis_graph(&self, chain: ChainId) -> Option<&ChainGraph> {
    self.genesis_height(chain).map(|h| self.graph_at(h))
  }

  /// The blocks of the difficulty epoch a block at `height` belongs to:
  /// the version's window, except in the first window after genesis, which
  /// adjusts ten times as often to follow the hash power of a new network.
  #[must_use]
  pub fn effective_window(&self, height: u64) -> u64 {
    if height <= self.window {
      (self.window / 10).max(1)
    } else {
      self.window
    }
  }

  /// Whether the block at `height` ends its difficulty epoch, so that its
  /// child starts a new one with an adjusted target.
  #[must_use]
  pub fn is_last_in_epoch(&self, height: u64) -> bool {
    (u128::from(height) + 1).is_multiple_of(u128::from(self.effective_window(height)))
  }

  /// Blocks per fork epoch: the blocks that cast votes, then those that
  /// count them.
  #[must_use]
  pub fn fork_epoch_length(&self) -> u64 {
    self.fork_vote_casting_length + VOTE_COUNTING_LENGTH
  }

  #[must_use]
  pub fn is_fork_epoch_start(&self, height: u64) -> bool {
    height.is_multiple_of(self.fork_epoch_length())
  }

  /// Whether a block at `height` may cast a vote; the rest of the fork
  /// epoch counts them.
  #[must_use]
  pub fn is_fork_vote_block(&self, height: u64) -> bool {
    height % self.fork_epoch_length() < self.fork_vote_casting_length
  }

  /// Whether a fork epoch whose vote count ended at `votes` raises the fork
  /// number: two thirds of the casting blocks, the count rounded half to
  /// even to whole votes.
  #[must_use]
  pub fn votes_decide(&self, votes: u32) -> bool {
    let (whole, part) = (votes / VOTE_STEP, votes % VOTE_STEP);
    let rounded = match part.cmp(&(VOTE_STEP / 2)) {
      std::cmp::Ordering::Less => whole,
      std::cmp::Ordering::Equal if whole % 2 == 0 => whole,
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => whole + 1,
    };
    u128::from(rounded) * 3 >= u128::from(self.fork_vote_casting_length) * 2
  }

  /// The signature schemes commands may use in the block at `height` on
  /// `chain` whose parent is at `fork_number` (`isValidPPKScheme`).
  #[must_use]
  pub fn signature_schemes_at(&self, chain: ChainId, height: u64, fork_number: u32) -> &'static [&'static str] {
    self
      .signature_schemes
      .get(chain)
      .map_or(&[], |rule| *rule.at(height, fork_number))
  }

  /// This network with `Chainweb33`, post-quantum signatures, activating
  /// at `at` on every chain: the fork, and the rules it changes (the
  /// `post33` initial gas model and the SLH-DSA schemes), whose entries
  /// move to `at`. No network enables it; this is how a test or a local
  /// network runs with it. `at` must not precede the rules' other points.
  #[must_use]
  pub fn with_chainweb33(mut self, at: ForkHeight) -> Self {
    self.forks = self.forks.with(Fork::Chainweb33, at);
    self
      .initial_gas_model
      .above
      .retain(|(_, m)| *m != InitialGasModel::Post33);
    self.initial_gas_model.above.insert(0, (at, InitialGasModel::Post33));
    let rules = match &mut self.signature_schemes {
      OnChains::All(rule) => vec![rule],
      OnChains::Each(m) => m.values_mut().collect(),
    };
    for rule in rules {
      rule.above.retain(|(_, s)| *s != POST_QUANTUM_SCHEMES);
      rule.above.insert(0, (at, POST_QUANTUM_SCHEMES));
    }
    self
  }

  /// The upgrade transactions `chain` runs in the block at `height`, if
  /// any: those of a fork activating at exactly that height (never at
  /// genesis), or scheduled at the height itself.
  #[must_use]
  pub fn upgrade_at(&self, chain: ChainId, height: u64) -> Option<(Upgrade, &ScheduledUpgrade)> {
    self.upgrades.iter().find_map(|scheduled| {
      let at = match scheduled.at {
        UpgradeAt::Fork(fork) => match self.forks.height(fork, chain) {
          ForkHeight::Height(h) => h,
          ForkHeight::Genesis | ForkHeight::Number(_) | ForkHeight::Never => return None,
        },
        UpgradeAt::Height(h) => h,
      };
      let upgrade = scheduled.transactions.get(chain)?;
      (at == height).then_some((*upgrade, scheduled))
    })
  }
}

/// The blocks at the end of each fork epoch that count its votes.
pub const VOTE_COUNTING_LENGTH: u64 = 120;

/// One vote in a header's fork vote count, which is kept in thousandths so
/// that averaging the counts of adjacent chains converges.
pub const VOTE_STEP: u32 = 1000;

/// What every chain's genesis header carries besides its payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Genesis {
  /// Creation time, which is also the start of the first epoch, in
  /// microseconds since the POSIX epoch.
  pub time: OnChains<i64>,
  pub target: OnChains<HashTarget>,
}

/// A set of upgrade transactions and when they run: in the coinbase of
/// the block at a fork's height on each chain, or at a fixed height.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledUpgrade {
  pub at: UpgradeAt,
  pub transactions: OnChains<Upgrade>,
  /// Run with the forks of the block after the one that holds them,
  /// which some early upgrades did.
  pub precocious: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeAt {
  Fork(Fork),
  Height(u64),
}

/// The upgrade transaction sets Chainweb ships, each a list of Pact 4
/// commands, named for chainweb-node's `Chainweb.Pact.Transactions`
/// modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Upgrade {
  /// `Mainnet<n>Transactions`: coin v2 on chain `n` of the first ten,
  /// which testnet04 also runs.
  CoinV2(u8),
  /// `RecapDevelopmentTransactions`: coin v2 on recap-development.
  RecapCoinV2,
  /// `OtherTransactions`: fungible-v2 and coin v2, without the
  /// remediations, on every chain of testnet06.
  OtherCoinV2,
  CoinV3,
  /// fungible-xchain-v1 and coin v4.
  CoinV4,
  CoinV5,
  CoinV6,
  /// `MainnetKADTransactions`: the remediation run on chain 0 when the
  /// network grew to twenty chains.
  Kad20Chains,
}

impl Upgrade {
  /// The chainweb-node module the transactions come from.
  #[must_use]
  pub fn module(self) -> String {
    match self {
      Self::CoinV2(n) => format!("Mainnet{n}Transactions"),
      Self::RecapCoinV2 => "RecapDevelopmentTransactions".to_owned(),
      Self::OtherCoinV2 => "OtherTransactions".to_owned(),
      Self::CoinV3 => "CoinV3Transactions".to_owned(),
      Self::CoinV4 => "CoinV4Transactions".to_owned(),
      Self::CoinV5 => "CoinV5Transactions".to_owned(),
      Self::CoinV6 => "CoinV6Transactions".to_owned(),
      Self::Kad20Chains => "MainnetKADTransactions".to_owned(),
    }
  }
}

/// A value that changes at fork points: the first entry of `above` (the
/// newest first) whose point is reached, else `bottom`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule<T> {
  pub above: Vec<(ForkHeight, T)>,
  pub bottom: T,
}

impl<T> Rule<T> {
  #[must_use]
  pub fn always(value: T) -> Self {
    Self {
      above: Vec::new(),
      bottom: value,
    }
  }

  /// The value for the block at `height` whose parent is at
  /// `fork_number`.
  #[must_use]
  pub fn at(&self, height: u64, fork_number: u32) -> &T {
    self
      .above
      .iter()
      .find(|(point, _)| point.reached(height, fork_number))
      .map_or(&self.bottom, |(_, v)| v)
  }
}

/// How Pact 5 charges a command's size and signatures before it runs:
/// Chainweb's `pre31GasModel`, `post31GasModel`, `post32GasModel` and
/// `post33GasModel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialGasModel {
  Pre31,
  Post31,
  Post32,
  Post33,
}

impl InitialGasModel {
  /// A signature's gas under this model, by its scheme's name. A scheme
  /// the model does not price costs the most gas there is
  /// (`absoluteGasLimit`), so its command cannot run.
  #[must_use]
  pub fn signature_cost(self, scheme: &str) -> u64 {
    match (self, scheme) {
      (Self::Pre31 | Self::Post31, _) => 0,
      (Self::Post32 | Self::Post33, "ED25519") => 21,
      (Self::Post33, "ED448") => 145,
      (Self::Post32 | Self::Post33, "WebAuthn") => 526,
      (Self::Post33, "SLH-DSA-SHA2-128s") => 816,
      (Self::Post33, "SLH-DSA-SHA2-192s") => 1_584,
      (Self::Post33, "SLH-DSA-SHA2-256s") => 3_992,
      _ => u64::MAX,
    }
  }
}

/// Ed25519 alone, Chainweb's schemes before `chainweb221Pact`.
pub const ED25519_SCHEMES: &[&str] = &["ED25519"];
/// Ed25519 and WebAuthn.
pub const CLASSIC_SCHEMES: &[&str] = &["ED25519", "WebAuthn"];
/// Every scheme, with Ed448 and SLH-DSA from `Chainweb33`.
pub const POST_QUANTUM_SCHEMES: &[&str] = &[
  "ED25519",
  "ED448",
  "WebAuthn",
  "SLH-DSA-SHA2-128s",
  "SLH-DSA-SHA2-192s",
  "SLH-DSA-SHA2-256s",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GasFeeQuirk {
  pub chain: ChainId,
  pub height: u64,
  /// The command's index in its block.
  pub index: u32,
  /// The gas recorded, in Pact 4's whole units.
  pub gas: u64,
}

/// Shortcuts a test or development network takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cheats {
  /// Blocks need no proof of work.
  pub disable_pow: bool,
  /// The first epoch after genesis starts at the first block rather than
  /// at genesis.
  pub fake_first_epoch_start: bool,
}

/// What runs a chain's blocks: Pact; an Ethereum execution client, with
/// the Ethereum chain id it answers to; or the Minimal provider, whose
/// blocks only record the miner's claim to the block reward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
  Pact,
  Evm { chain_id: u64 },
  Minimal,
}

/// `maxBound `div` n` over 256 bits, little endian: a target `n` times as
/// hard as [`MAX_TARGET`].
#[must_use]
pub const fn max_target_div(n: u64) -> HashTarget {
  let mut target = [0u8; 32];
  let mut rem: u64 = 0;
  let mut i = 32;
  while i > 0 {
    i -= 1;
    let cur = (rem << 8) | 0xff;
    target[i] = (cur / n).to_le_bytes()[0];
    rem = cur % n;
  }
  target
}

/// A target written as Chainweb's source writes it, 64 hexadecimal digits
/// most significant first.
///
/// # Panics
///
/// When `hex` is not 64 hexadecimal digits, at compile time in a constant.
#[must_use]
pub const fn target_from_hex(hex: &str) -> HashTarget {
  let bytes = hex.as_bytes();
  assert!(bytes.len() == 64, "a target is 64 hexadecimal digits");
  let mut target = [0u8; 32];
  let mut i = 0;
  while i < 32 {
    target[31 - i] = (digit(bytes[2 * i]) << 4) | digit(bytes[2 * i + 1]);
    i += 1;
  }
  target
}

const fn digit(c: u8) -> u8 {
  match c {
    b'0'..=b'9' => c - b'0',
    b'a'..=b'f' => c - b'a' + 10,
    b'A'..=b'F' => c - b'A' + 10,
    _ => panic!("not a hexadecimal digit"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn targets() {
    let t = max_target_div(100_000);
    assert_eq!(&t[29..], &[0xa7, 0x00, 0x00][..]);
    assert_eq!(t[0], 0xa0);
    assert_eq!(max_target_div(1), MAX_TARGET);
    let h = target_from_hex("000000000000cb73de4be95ba21db5b9178dd85974c194e3ee05717dd8afa830");
    assert_eq!(h[0], 0x30);
    assert_eq!(h[25], 0xcb);
    assert_eq!(&h[26..], &[0; 6]);
  }

  #[test]
  fn signature_prices() {
    use InitialGasModel::{Post31, Post32, Post33, Pre31};
    let post33: Vec<u64> = POST_QUANTUM_SCHEMES.iter().map(|s| Post33.signature_cost(s)).collect();
    assert_eq!(post33, [21, 145, 526, 816, 1_584, 3_992]);
    assert_eq!(
      [Pre31, Post31, Post32, Post33].map(|m| m.signature_cost("ED448")),
      [0, 0, u64::MAX, 145]
    );
  }

  #[test]
  fn rules_take_the_newest_point_reached() {
    let rule = Rule {
      above: vec![(ForkHeight::Number(1), "post32"), (ForkHeight::Height(10), "post31")],
      bottom: "pre31",
    };
    assert_eq!(*rule.at(9, 0), "pre31");
    assert_eq!(*rule.at(10, 0), "post31");
    assert_eq!(*rule.at(u64::MAX, 0), "post31");
    assert_eq!(*rule.at(0, 1), "post32");
    let never = Rule {
      above: vec![(ForkHeight::Never, 1)],
      bottom: 0,
    };
    assert_eq!(*never.at(u64::MAX, u32::MAX), 0);
  }
}
