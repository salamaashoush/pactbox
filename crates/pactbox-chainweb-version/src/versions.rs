//! The networks: `development`, `mainnet01`, `testnet04`, `testnet06` and
//! `recap-development`, as chainweb-node defines them in
//! `src/Chainweb/Version/*.hs` (the revision `pactbox-chainweb-genesis`'s README
//! names), and `evm-development` and `evm-testnet` as its Chainweb
//! Revolution branch does (at the revision `pactbox-chainweb-genesis`'s README
//! names).

use std::collections::BTreeMap;

use crate::chain::ChainId;
use crate::fork::{Fork, ForkHeight, Forks, OnChains};
use crate::graph::ChainGraph;
use crate::version::{
  CLASSIC_SCHEMES, ChainwebVersion, Cheats, ED25519_SCHEMES, GasFeeQuirk, Genesis, InitialGasModel, MAX_TARGET,
  POST_QUANTUM_SCHEMES, ProviderKind, Rule, ScheduledUpgrade, Upgrade, UpgradeAt, graph_at, max_target_div,
  target_from_hex,
};

/// Every verifier plugin Chainweb has.
const ALL_PLUGINS: &[&str] = &["hyperlane_v3_message", "allow", "signed_list"];
const HYPERLANE: &[&str] = &["hyperlane_v3_message"];
const REVOLUTION_PLUGINS: &[&str] = &["hyperlane_v3_message", "allow"];

/// The signature schemes of a network whose `chainweb221Pact` fork
/// activated at `chainweb221`, and whose `Chainweb33` is at `chainweb33`.
fn signature_schemes(chainweb221: u64, chainweb33: ForkHeight) -> OnChains<Rule<&'static [&'static str]>> {
  OnChains::All(Rule {
    above: vec![
      (chainweb33, POST_QUANTUM_SCHEMES),
      (ForkHeight::Height(chainweb221), CLASSIC_SCHEMES),
    ],
    bottom: ED25519_SCHEMES,
  })
}

/// 2019-07-17T18:28:37.613832Z.
const TESTNET_GENESIS_TIME: i64 = 1_563_388_117_613_832;
/// 2019-10-30T00:01:00Z.
const MAINNET_GENESIS_TIME: i64 = 1_572_393_660_000_000;
/// 2026-02-16T08:15:00Z.
const TESTNET06_GENESIS_TIME: i64 = 1_771_229_700_000_000;
/// 2025-01-01T00:00:00Z, the evm-* networks' Pact and Minimal chains.
const REVOLUTION_GENESIS_TIME: i64 = 1_735_689_600_000_000;
/// 2025-06-13T17:17:30Z (`0x684c5d2a` seconds), the evm-* networks' EVM
/// chains, the timestamp of their Ethereum genesis blocks.
const EVM_GENESIS_TIME: i64 = 1_749_835_050_000_000;
/// The evm-* networks' EVM chains.
const EVM_CHAINS: std::ops::Range<u32> = 20..25;

/// The development network's target, a hundred thousand times as hard as
/// the easiest, which it never adjusts.
pub const DEVELOPMENT_TARGET: [u8; 32] = max_target_div(100_000);

const MAINNET_TO_20_CHAINS: u64 = 852_054;
const TESTNET_TO_20_CHAINS: u64 = 332_604;
const RECAP_TO_20_CHAINS: u64 = 60;

/// `P2P.BootstrapNodes.mainnetBootstrapHosts`.
/// A public host of a network's service API (`/chainweb/0.0/...`), which
/// clients use when given no URL of their own: kda-community's, as
/// `@kadena/client`'s `kadenaHostGenerator` names them since the original
/// hosts were retired. A function of the name alone, so a client needs no
/// version table to find a host.
#[must_use]
pub fn service_api(network: &str) -> Option<&'static str> {
  match network {
    "mainnet01" => Some("https://api.chainweb-community.org"),
    "testnet06" => Some("https://api.testnet.chainweb-community.org"),
    _ => None,
  }
}

/// Where test funds come from on a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Funding {
  /// An account that transfers from itself, signed by whoever holds its
  /// key: the development genesis's first account, whose secret only the
  /// development tooling carries, so no app links it.
  Operator {
    account: &'static str,
    public: &'static str,
  },
  Faucet(Faucet),
}

/// A coin faucet: `namespace`.`module`'s `create-and-request-coin` and
/// `request-coin`, paying from `account` with gas from its own
/// `GAS_PAYER`, at most `max` per request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Faucet {
  pub namespace: &'static str,
  pub module: &'static str,
  /// The principal of the module's gas-payer guard, a capability guard
  /// on its `ALLOW_FUNDING`: it follows from the namespace and the module's
  /// name alone.
  pub account: &'static str,
  pub max: &'static str,
}

impl Faucet {
  /// The module's qualified name.
  #[must_use]
  pub fn qualified(&self) -> String {
    format!("{}.{}", self.namespace, self.module)
  }
}

/// testnet06's faucet as its bootstrap transaction deploys it
/// (`transactions/8-deploy-faucet.yaml` in `kda-community/testnet06`),
/// shared by [`funding`] and `pactbox-network`'s prelude, which installs
/// the same module locally.
pub const TESTNET06_FAUCET: Faucet = Faucet {
  namespace: "faucet",
  module: "coin-faucet-v1",
  account: "c:qMjAt3qVzls1RV3Ecbfs_H41UsOo-6Lj1jUjyuadxSo",
  max: "100.0",
};

/// The development network's operator account (`sender00`), shared by
/// [`funding`] and `pactbox-network::genesis`, which holds its secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevOperator {
  pub account: &'static str,
  pub public: &'static str,
}

pub const DEV_OPERATOR: DevOperator = DevOperator {
  account: "sender00",
  public: "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
};

/// How a network funds test accounts: the development network from its
/// genesis operator, testnet06 from its faucet.
#[must_use]
pub fn funding(network: &str) -> Option<Funding> {
  match network {
    "development" => Some(Funding::Operator {
      account: DEV_OPERATOR.account,
      public: DEV_OPERATOR.public,
    }),
    "testnet06" => Some(Funding::Faucet(TESTNET06_FAUCET)),
    _ => None,
  }
}

/// What decides whether an SPV proof still verifies on a network: how far
/// below a block's parent its root may be, the latest fork the network is
/// defined to (which a live network is at), and the graphs its proofs
/// cross. The network definitions take these from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpvProofs {
  pub graph: ChainGraph,
  pub earlier_graphs: Vec<(ChainGraph, u64)>,
  pub fork_number: u32,
  pub window: Rule<Option<u64>>,
}

impl SpvProofs {
  /// The height of the header on `target` that an SPV proof of a
  /// transaction at `height` on `source` is rooted at: the lowest whose
  /// past holds it, as chainweb-node's `/spv` picks it
  /// (`minimumTrgHeader`). `None` where the graph does not join them.
  #[must_use]
  pub fn root_height(&self, source: ChainId, target: ChainId, height: u64) -> Option<u64> {
    let at = |h| graph_at(&self.graph, &self.earlier_graphs, h);
    let graph = at(height);
    let distance = u64::from(graph.distance(target, source)?);
    let after = at(height + distance);
    if after == graph {
      Some(height + distance)
    } else {
      Some(height + distance + u64::from(after.distance(target, source)?))
    }
  }

  /// The lowest height an SPV proof's root may have for a block whose
  /// parent is at `parent_height`: the window below the parent
  /// (chainweb-node's `HeaderOracle.createSpv`), 0 where it is unbounded.
  #[must_use]
  pub fn root_floor(&self, parent_height: u64) -> u64 {
    self
      .window
      .at(parent_height, self.fork_number)
      .map_or(0, |window| parent_height.saturating_sub(window))
  }
}

/// A network's [`SpvProofs`], where its proofs expire. A function of the
/// name alone, so a client needs no version table.
#[must_use]
pub fn spv_proofs(network: &str) -> Option<SpvProofs> {
  match network {
    "mainnet01" => Some(mainnet_spv_proofs()),
    "testnet04" => Some(testnet04_spv_proofs()),
    _ => None,
  }
}

fn mainnet_spv_proofs() -> SpvProofs {
  use ForkHeight::{Height, Number};
  SpvProofs {
    graph: ChainGraph::twenty(),
    earlier_graphs: vec![(ChainGraph::petersen(), MAINNET_TO_20_CHAINS)],
    fork_number: 1,
    window: Rule {
      above: vec![
        (Number(1), Some(525_600)),
        (Height(6_510_743), None),
        (Height(6_269_345), Some(20_000)),
      ],
      bottom: None,
    },
  }
}

fn testnet04_spv_proofs() -> SpvProofs {
  SpvProofs {
    graph: ChainGraph::twenty(),
    earlier_graphs: vec![(ChainGraph::petersen(), TESTNET_TO_20_CHAINS)],
    fork_number: 0,
    window: Rule {
      above: vec![(ForkHeight::Height(5_783_986), Some(20_000))],
      bottom: None,
    },
  }
}

/// The account that pays gas for the second step of a cross-chain
/// transfer on its target chain, with no signature: guarded by
/// `coin.gas-only`, a gas price of at most 0.00000001 and a gas limit of at
/// most [`XCHAIN_GAS_LIMIT`] (kadena.js's `crosschain-transfer`, and the
/// station's guard in its devnet deploy).
#[must_use]
pub fn xchain_gas_station(network: &str) -> Option<&'static str> {
  matches!(network, "mainnet01" | "testnet06").then_some("kadena-xchain-gas")
}

/// The most gas the cross-chain gas station pays for.
pub const XCHAIN_GAS_LIMIT: u64 = 850;

const MAINNET_BOOTSTRAP_PEERS: &[&str] = &[
  "fr-1.chainweb-community.org:443",
  "nl-1.chainweb-community.org:443",
  "pl-1.chainweb-community.org:443",
  "pl-2.chainweb-community.org:443",
  "ca-1.chainweb-community.org:443",
  "us-e1.bootstrap.kadinic.com:443",
];

/// `P2P.BootstrapNodes.testnet06BootstrapHosts`.
const TESTNET06_BOOTSTRAP_PEERS: &[&str] = &[
  "testnet06-1.chainweb-community.org:443",
  "testnet06-2.chainweb-community.org:443",
];

fn each<T>(entries: impl IntoIterator<Item = (u32, T)>) -> OnChains<T> {
  OnChains::Each(
    entries
      .into_iter()
      .map(|(c, v)| (ChainId(c), v))
      .collect::<BTreeMap<_, _>>(),
  )
}

fn first_ten_then<T: Clone>(first: T, rest: T) -> OnChains<T> {
  each((0..20).map(|c| (c, if c < 10 { first.clone() } else { rest.clone() })))
}

fn heights(table: impl IntoIterator<Item = (Fork, ForkHeight)>) -> impl Iterator<Item = (Fork, OnChains<ForkHeight>)> {
  table.into_iter().map(|(f, h)| (f, OnChains::All(h)))
}

/// Coin v2 on each of the first ten chains, the transactions mainnet and
/// testnet04 run at the `coinV2` fork.
fn coin_v2_per_chain() -> ScheduledUpgrade {
  ScheduledUpgrade {
    at: UpgradeAt::Fork(Fork::CoinV2),
    transactions: each((0..10u8).map(|c| (u32::from(c), Upgrade::CoinV2(c)))),
    precocious: false,
  }
}

/// The coin upgrades from v3, at their forks on every chain.
fn coin_upgrades(with_v6: bool) -> Vec<ScheduledUpgrade> {
  let mut upgrades = vec![
    (Fork::Pact4Coin3, Upgrade::CoinV3, true),
    (Fork::Chainweb214Pact, Upgrade::CoinV4, true),
    (Fork::Chainweb215Pact, Upgrade::CoinV5, true),
  ];
  if with_v6 {
    upgrades.push((Fork::Chainweb223Pact, Upgrade::CoinV6, false));
  }
  upgrades
    .into_iter()
    .map(|(fork, upgrade, precocious)| ScheduledUpgrade {
      at: UpgradeAt::Fork(fork),
      transactions: OnChains::All(upgrade),
      precocious,
    })
    .collect()
}

fn kad_remediation(height: u64) -> ScheduledUpgrade {
  ScheduledUpgrade {
    at: UpgradeAt::Height(height),
    transactions: each([(0, Upgrade::Kad20Chains)]),
    precocious: false,
  }
}

fn gas_fee_quirks(quirks: &[(u32, u64, u64)]) -> Vec<GasFeeQuirk> {
  quirks
    .iter()
    .map(|&(chain, height, gas)| GasFeeQuirk {
      chain: ChainId(chain),
      height,
      index: 0,
      gas,
    })
    .collect()
}

/// Mainnet's fork table. The first ten chains reached `vuln797Fix` and
/// `coinV2` at slightly different heights; the chains the twenty-chain
/// graph added have them from genesis.
fn mainnet_forks() -> Forks {
  use ForkHeight::{Height, Number};
  let mut forks: Vec<(Fork, OnChains<ForkHeight>)> = vec![
    (
      Fork::Vuln797Fix,
      each(
        [
          121_452, 121_452, 121_452, 121_451, 121_451, 121_452, 121_452, 121_451, 121_452, 121_451,
        ]
        .into_iter()
        .map(Height)
        .chain(std::iter::repeat_n(ForkHeight::Genesis, 10))
        .zip(0..)
        .map(|(h, c)| (c, h)),
      ),
    ),
    (
      Fork::CoinV2,
      each(
        [
          140_808, 140_809, 140_808, 140_809, 140_808, 140_808, 140_808, 140_809, 140_808, 140_808,
        ]
        .into_iter()
        .map(Height)
        .chain(std::iter::repeat_n(ForkHeight::Genesis, 10))
        .zip(0..)
        .map(|(h, c)| (c, h)),
      ),
    ),
  ];
  forks.extend(heights([
    (Fork::SlowEpoch, Height(80_000)),
    (Fork::PactBackCompatV16, Height(328_000)),
    (Fork::ModuleNameFix, Height(448_501)),
    (Fork::SkipTxTimingValidation, Height(449_940)),
    (Fork::OldTargetGuard, Height(452_820)),
    (Fork::SkipFeatureFlagValidation, Height(530_500)),
    (Fork::ModuleNameFix2, Height(752_214)),
    (Fork::OldDaGuard, Height(771_414)),
    (Fork::PactEvents, Height(1_138_000)),
    (Fork::SpvBridge, Height(1_275_000)),
    (Fork::Pact4Coin3, Height(1_722_500)),
    (Fork::EnforceKeysetFormats, Height(2_162_000)),
    (Fork::Pact42, Height(2_334_500)),
    (Fork::CheckTxHash, Height(2_349_800)),
    (Fork::Chainweb213Pact, Height(2_447_315)),
    (Fork::Chainweb214Pact, Height(2_605_663)),
    (Fork::Chainweb215Pact, Height(2_766_630)),
    (Fork::Pact44NewTrans, Height(2_939_323)),
    (Fork::Chainweb216Pact, Height(2_988_324)),
    (Fork::Chainweb217Pact, Height(3_250_348)),
    (Fork::Chainweb218Pact, Height(3_512_363)),
    (Fork::Chainweb219Pact, Height(3_774_423)),
    (Fork::Chainweb220Pact, Height(4_056_499)),
    (Fork::Chainweb221Pact, Height(4_177_889)),
    (Fork::Chainweb222Pact, Height(4_335_753)),
    (Fork::Chainweb223Pact, Height(4_577_530)),
    (Fork::Chainweb224Pact, Height(4_819_246)),
    (Fork::Chainweb225Pact, Height(5_060_924)),
    (Fork::Pact5, Height(5_555_698)),
    (Fork::Chainweb228Pact, Height(5_659_280)),
    (Fork::HashedAdjacentRecord, ForkHeight::Never),
    (Fork::Chainweb230Pact, Height(6_027_616)),
    (Fork::Chainweb231Pact, Height(6_269_344)),
    (Fork::MigratePlatformShare, Height(6_335_858)),
    (Fork::Chainweb31, Height(6_510_742)),
    (Fork::Chainweb32, Number(1)),
    (Fork::Chainweb33, ForkHeight::Never),
  ]));
  Forks::new(forks)
}

impl ChainwebVersion {
  /// Chainweb's `development` network: twenty chains, every fork at
  /// genesis except `migratePlatformShare`, `Chainweb33` and
  /// `hashedAdjacentRecord`, which never activate, and no upgrade
  /// transactions. chainweb-node's `post_quantum_2` branch puts
  /// `Chainweb33` at genesis here; this network stays chainweb-node
  /// 3.2.1's, and [`ChainwebVersion::with_chainweb33`] turns the fork on.
  /// chainweb-node 3.2.1 has no `hashedAdjacentRecord`, and the Revolution
  /// branch's development network, which has it at genesis, pins genesis
  /// payloads that do not match the ones it runs.
  #[must_use]
  pub fn development() -> Self {
    Self {
      name: "development".to_owned(),
      code: 0x0000_0002,
      graph: ChainGraph::twenty(),
      earlier_graphs: Vec::new(),
      forks: Forks::new(Fork::ALL.into_iter().map(|fork| {
        let height = match fork {
          Fork::MigratePlatformShare | Fork::Chainweb33 | Fork::HashedAdjacentRecord => ForkHeight::Never,
          _ => ForkHeight::Genesis,
        };
        (fork, OnChains::All(height))
      })),
      fork_number: 1,
      fork_vote_casting_length: 120 * 119,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: OnChains::All(TESTNET_GENESIS_TIME),
        target: OnChains::All(DEVELOPMENT_TARGET),
      },
      upgrades: Vec::new(),
      max_block_gas_limit: Rule::always(None),
      spv_proof_root_valid_window: Rule::always(None),
      initial_gas_model: Rule {
        above: vec![(ForkHeight::Never, InitialGasModel::Post33)],
        bottom: InitialGasModel::Post32,
      },
      verifier_plugins: Rule::always(ALL_PLUGINS),
      signature_schemes: OnChains::All(Rule {
        above: vec![(ForkHeight::Never, POST_QUANTUM_SCHEMES)],
        bottom: CLASSIC_SCHEMES,
      }),
      gas_fee_quirks: Vec::new(),
      cheats: Cheats {
        disable_pow: true,
        fake_first_epoch_start: true,
      },
      payload_providers: OnChains::All(ProviderKind::Pact),
      bootstrap_peers: &[],
      peer_validation: false,
    }
  }

  /// The development network's definition over another graph.
  #[must_use]
  pub fn development_with(graph: ChainGraph) -> Self {
    Self {
      graph,
      ..Self::development()
    }
  }

  /// Kadena's main network.
  #[must_use]
  pub fn mainnet01() -> Self {
    use ForkHeight::{Height, Number};
    let mut upgrades = vec![coin_v2_per_chain()];
    upgrades.extend(coin_upgrades(true));
    upgrades.push(kad_remediation(MAINNET_TO_20_CHAINS));
    let spv = mainnet_spv_proofs();
    Self {
      name: "mainnet01".to_owned(),
      code: 0x0000_0005,
      graph: spv.graph,
      earlier_graphs: spv.earlier_graphs,
      forks: mainnet_forks(),
      fork_number: spv.fork_number,
      fork_vote_casting_length: 120 * 119,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: OnChains::All(MAINNET_GENESIS_TIME),
        // A quarter of chain 0's difficulty at 2020-07-09, for the chains
        // the twenty-chain graph added.
        target: first_ten_then(
          MAX_TARGET,
          target_from_hex("000000000000cb73de4be95ba21db5b9178dd85974c194e3ee05717dd8afa830"),
        ),
      },
      upgrades,
      max_block_gas_limit: Rule {
        above: vec![(Height(2_988_325), Some(180_000))],
        bottom: None,
      },
      spv_proof_root_valid_window: spv.window,
      initial_gas_model: Rule {
        above: vec![
          (ForkHeight::Never, InitialGasModel::Post33),
          (Number(1), InitialGasModel::Post32),
          (Height(6_510_743), InitialGasModel::Post31),
        ],
        bottom: InitialGasModel::Pre31,
      },
      verifier_plugins: Rule {
        above: vec![(Height(4_577_530), HYPERLANE)],
        bottom: &[],
      },
      signature_schemes: signature_schemes(4_177_889, ForkHeight::Never),
      gas_fee_quirks: gas_fee_quirks(&[
        (0, 4_585_419, 67_618),
        (0, 4_585_422, 67_754),
        (2, 4_594_041, 69_092),
        (3, 4_594_046, 69_092),
        (4, 4_594_048, 69_092),
        (5, 4_594_048, 69_092),
        (6, 4_594_048, 69_092),
        (7, 4_594_047, 69_092),
        (8, 4_594_051, 69_092),
        (9, 4_594_049, 69_092),
        (9, 4_594_066, 67_777),
        (10, 4_594_048, 69_092),
        (15, 4_594_049, 69_092),
        (19, 4_594_050, 69_092),
      ]),
      cheats: Cheats {
        disable_pow: false,
        fake_first_epoch_start: false,
      },
      payload_providers: OnChains::All(ProviderKind::Pact),
      bootstrap_peers: MAINNET_BOOTSTRAP_PEERS,
      peer_validation: true,
    }
  }

  /// Kadena's test network.
  #[must_use]
  pub fn testnet04() -> Self {
    use ForkHeight::{Height, Never};
    let mut forks = vec![(Fork::CoinV2, first_ten_then(Height(1), Height(337_000)))];
    forks.extend(heights([
      (Fork::SlowEpoch, ForkHeight::Genesis),
      (Fork::Vuln797Fix, ForkHeight::Genesis),
      (Fork::PactBackCompatV16, Height(0)),
      (Fork::ModuleNameFix, Height(2)),
      (Fork::SkipTxTimingValidation, Height(1)),
      (Fork::OldTargetGuard, Height(0)),
      (Fork::SkipFeatureFlagValidation, Height(0)),
      (Fork::ModuleNameFix2, Height(289_966)),
      (Fork::OldDaGuard, Height(318_204)),
      (Fork::PactEvents, Height(660_000)),
      (Fork::SpvBridge, Height(820_000)),
      (Fork::Pact4Coin3, Height(1_261_000)),
      (Fork::EnforceKeysetFormats, Height(1_701_000)),
      (Fork::Pact42, Height(1_862_000)),
      (Fork::CheckTxHash, Height(1_889_000)),
      (Fork::Chainweb213Pact, Height(1_974_556)),
      (Fork::Chainweb214Pact, Height(2_134_331)),
      (Fork::Chainweb215Pact, Height(2_295_437)),
      (Fork::Pact44NewTrans, Height(2_500_369)),
      (Fork::Chainweb216Pact, Height(2_516_739)),
      (Fork::Chainweb217Pact, Height(2_777_367)),
      (Fork::Chainweb218Pact, Height(3_038_343)),
      (Fork::Chainweb219Pact, Height(3_299_753)),
      (Fork::Chainweb220Pact, Height(3_580_964)),
      (Fork::Chainweb221Pact, Height(3_702_250)),
      (Fork::Chainweb222Pact, Height(3_859_808)),
      (Fork::Chainweb223Pact, Height(4_100_681)),
      (Fork::Chainweb224Pact, Height(4_333_587)),
      (Fork::Chainweb225Pact, Height(4_575_072)),
      (Fork::Pact5, Height(5_058_738)),
      (Fork::Chainweb228Pact, Height(5_155_146)),
      (Fork::HashedAdjacentRecord, Never),
      (Fork::Chainweb230Pact, Height(5_542_190)),
      (Fork::Chainweb231Pact, Height(5_783_985)),
      (Fork::Chainweb31, Never),
      (Fork::Chainweb32, Never),
      (Fork::Chainweb33, Never),
      (Fork::MigratePlatformShare, Never),
    ]));
    let mut upgrades = vec![coin_v2_per_chain()];
    upgrades.extend(coin_upgrades(true));
    upgrades.push(kad_remediation(TESTNET_TO_20_CHAINS));
    let spv = testnet04_spv_proofs();
    Self {
      name: "testnet04".to_owned(),
      code: 0x0000_0007,
      graph: spv.graph,
      earlier_graphs: spv.earlier_graphs,
      forks: Forks::new(forks),
      fork_number: spv.fork_number,
      fork_vote_casting_length: 120 * 119,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: OnChains::All(TESTNET_GENESIS_TIME),
        target: first_ten_then(
          MAX_TARGET,
          target_from_hex("000000001b9bf15be43824bae4c4f17722572883f7b53ed2e8c6ba9596249235"),
        ),
      },
      upgrades,
      max_block_gas_limit: Rule {
        above: vec![(Height(2_516_740), Some(180_000))],
        bottom: None,
      },
      spv_proof_root_valid_window: spv.window,
      initial_gas_model: Rule {
        above: vec![
          (Never, InitialGasModel::Post33),
          (Never, InitialGasModel::Post32),
          (Height(5_783_986), InitialGasModel::Post31),
        ],
        bottom: InitialGasModel::Pre31,
      },
      verifier_plugins: Rule {
        above: vec![(Height(4_100_681), HYPERLANE)],
        bottom: &[],
      },
      signature_schemes: signature_schemes(3_702_250, Never),
      gas_fee_quirks: gas_fee_quirks(&[(1, 4_104_500, 66_239), (2, 4_108_311, 65_130)]),
      cheats: Cheats {
        disable_pow: false,
        fake_first_epoch_start: false,
      },
      payload_providers: OnChains::All(ProviderKind::Pact),
      bootstrap_peers: &[],
      peer_validation: true,
    }
  }

  /// Kadena's test network: twenty chains from genesis, mainnet's history
  /// of forks and upgrades replayed within its first 700 blocks, and fork
  /// voting from the start.
  #[must_use]
  pub fn testnet06() -> Self {
    use ForkHeight::{Height, Never, Number};
    let mut forks = vec![(
      Fork::CoinV2,
      each((0..20).map(|c| (c, Height(if c == 0 { 3 } else { 4 })))),
    )];
    forks.extend(heights([
      (Fork::SlowEpoch, Height(0)),
      (Fork::Vuln797Fix, Height(0)),
      (Fork::PactBackCompatV16, Height(0)),
      (Fork::OldTargetGuard, Height(0)),
      (Fork::SkipFeatureFlagValidation, Height(0)),
      (Fork::SkipTxTimingValidation, Height(2)),
      (Fork::ModuleNameFix, Height(2)),
      (Fork::ModuleNameFix2, Height(2)),
      (Fork::OldDaGuard, Height(13)),
      (Fork::PactEvents, Height(40)),
      (Fork::SpvBridge, Height(50)),
      (Fork::Pact4Coin3, Height(80)),
      (Fork::Pact42, Height(90)),
      (Fork::EnforceKeysetFormats, Height(100)),
      (Fork::CheckTxHash, Height(110)),
      (Fork::Chainweb213Pact, Height(95)),
      (Fork::Chainweb214Pact, Height(115)),
      (Fork::Chainweb215Pact, Height(165)),
      (Fork::Pact44NewTrans, Height(185)),
      (Fork::Chainweb216Pact, Height(215)),
      (Fork::Chainweb217Pact, Height(470)),
      (Fork::Chainweb218Pact, Height(500)),
      (Fork::Chainweb219Pact, Height(550)),
      (Fork::Chainweb220Pact, Height(560)),
      (Fork::Chainweb221Pact, Height(580)),
      (Fork::Chainweb222Pact, Height(590)),
      (Fork::Chainweb223Pact, Height(600)),
      (Fork::Chainweb224Pact, Height(610)),
      (Fork::Chainweb225Pact, Height(620)),
      (Fork::Pact5, Height(640)),
      (Fork::Chainweb228Pact, Height(650)),
      (Fork::HashedAdjacentRecord, Never),
      (Fork::Chainweb230Pact, Height(680)),
      (Fork::Chainweb231Pact, Height(690)),
      (Fork::Chainweb31, Height(700)),
      (Fork::Chainweb32, Number(1)),
      (Fork::Chainweb33, Never),
      (Fork::MigratePlatformShare, Never),
    ]));
    let mut upgrades = vec![ScheduledUpgrade {
      at: UpgradeAt::Fork(Fork::CoinV2),
      transactions: OnChains::All(Upgrade::OtherCoinV2),
      precocious: false,
    }];
    upgrades.extend(coin_upgrades(true));
    Self {
      name: "testnet06".to_owned(),
      code: 0x0000_0008,
      graph: ChainGraph::twenty(),
      earlier_graphs: Vec::new(),
      forks: Forks::new(forks),
      fork_number: 1,
      fork_vote_casting_length: 120 * 119,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: OnChains::All(TESTNET06_GENESIS_TIME),
        target: OnChains::All(max_target_div(100_000)),
      },
      upgrades,
      max_block_gas_limit: Rule::always(Some(180_000)),
      spv_proof_root_valid_window: Rule::always(None),
      initial_gas_model: Rule {
        above: vec![(Never, InitialGasModel::Post33), (Number(1), InitialGasModel::Post32)],
        bottom: InitialGasModel::Post31,
      },
      verifier_plugins: Rule {
        above: vec![(Height(600), HYPERLANE)],
        bottom: &[],
      },
      signature_schemes: OnChains::All(Rule {
        above: vec![(Never, POST_QUANTUM_SCHEMES)],
        bottom: CLASSIC_SCHEMES,
      }),
      gas_fee_quirks: Vec::new(),
      cheats: Cheats {
        disable_pow: false,
        fake_first_epoch_start: false,
      },
      payload_providers: OnChains::All(ProviderKind::Pact),
      bootstrap_peers: TESTNET06_BOOTSTRAP_PEERS,
      peer_validation: true,
    }
  }

  /// Chainweb's `recap-development`: mainnet's history of forks and
  /// upgrades replayed within its first 710 blocks.
  #[must_use]
  pub fn recap_development() -> Self {
    use ForkHeight::{Height, Never};
    let mut forks = vec![(
      Fork::CoinV2,
      each((0..20).map(|c| (c, Height(if c == 0 { 3 } else { 4 })))),
    )];
    forks.extend(heights([
      (Fork::SlowEpoch, Height(0)),
      (Fork::Vuln797Fix, Height(0)),
      (Fork::PactBackCompatV16, Height(0)),
      (Fork::SkipTxTimingValidation, Height(2)),
      (Fork::OldTargetGuard, Height(0)),
      (Fork::SkipFeatureFlagValidation, Height(0)),
      (Fork::ModuleNameFix, Height(2)),
      (Fork::ModuleNameFix2, Height(2)),
      (Fork::OldDaGuard, Height(13)),
      (Fork::PactEvents, Height(40)),
      (Fork::SpvBridge, Height(50)),
      (Fork::Pact4Coin3, Height(80)),
      (Fork::EnforceKeysetFormats, Height(100)),
      (Fork::Pact42, Height(90)),
      (Fork::CheckTxHash, Height(110)),
      (Fork::Chainweb213Pact, Height(95)),
      (Fork::Chainweb214Pact, Height(115)),
      (Fork::Chainweb215Pact, Height(165)),
      (Fork::Pact44NewTrans, Height(0)),
      (Fork::Chainweb216Pact, Height(215)),
      (Fork::Chainweb217Pact, Height(470)),
      (Fork::Chainweb218Pact, Height(500)),
      (Fork::Chainweb219Pact, Height(550)),
      (Fork::Chainweb220Pact, Height(560)),
      (Fork::Chainweb221Pact, Height(580)),
      (Fork::Chainweb222Pact, Height(590)),
      (Fork::Chainweb223Pact, Height(600)),
      (Fork::Chainweb224Pact, Height(610)),
      (Fork::Chainweb225Pact, Height(620)),
      (Fork::Pact5, Height(640)),
      (Fork::Chainweb228Pact, Height(650)),
      (Fork::HashedAdjacentRecord, Never),
      (Fork::Chainweb230Pact, Height(680)),
      (Fork::Chainweb231Pact, Height(690)),
      (Fork::MigratePlatformShare, Height(700)),
      (Fork::Chainweb31, Height(710)),
      (Fork::Chainweb32, ForkHeight::Genesis),
      (Fork::Chainweb33, Never),
    ]));
    let mut upgrades = vec![ScheduledUpgrade {
      at: UpgradeAt::Fork(Fork::CoinV2),
      transactions: each((0..10).map(|c| (c, Upgrade::RecapCoinV2))),
      precocious: false,
    }];
    upgrades.extend(coin_upgrades(false));
    upgrades.push(kad_remediation(RECAP_TO_20_CHAINS));
    Self {
      name: "recap-development".to_owned(),
      code: 0x0000_0001,
      graph: ChainGraph::twenty(),
      earlier_graphs: vec![(ChainGraph::petersen(), RECAP_TO_20_CHAINS)],
      forks: Forks::new(forks),
      fork_number: 0,
      fork_vote_casting_length: 120 * 119,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: OnChains::All(TESTNET_GENESIS_TIME),
        target: first_ten_then(
          DEVELOPMENT_TARGET,
          target_from_hex("0000088f99632cadf39b0db7655be62cb7dbc84ebbd9a90e5b5756d3e7d9196c"),
        ),
      },
      upgrades,
      max_block_gas_limit: Rule::always(Some(180_000)),
      spv_proof_root_valid_window: Rule::always(None),
      initial_gas_model: Rule {
        above: vec![
          (Never, InitialGasModel::Post33),
          (Never, InitialGasModel::Post32),
          (Height(691), InitialGasModel::Post31),
        ],
        bottom: InitialGasModel::Pre31,
      },
      verifier_plugins: Rule {
        above: vec![(Height(600), ALL_PLUGINS)],
        bottom: &[],
      },
      signature_schemes: signature_schemes(580, Never),
      gas_fee_quirks: Vec::new(),
      cheats: Cheats {
        disable_pow: false,
        fake_first_epoch_start: true,
      },
      payload_providers: OnChains::All(ProviderKind::Pact),
      bootstrap_peers: &[],
      peer_validation: false,
    }
  }

  /// The Chainweb Revolution branch's `evm-development`: 98 chains
  /// (Pact on 0 to 19, EVM chains 1789 to 1793 on 20 to 24, Minimal on the
  /// rest), every fork at genesis.
  #[must_use]
  pub fn evm_development() -> Self {
    Self::evm("evm-development", 0x0000_000b, 1789)
  }

  /// The Chainweb Revolution branch's `evm-testnet`: `evm-development`'s
  /// shape with EVM chains 5920 to 5924 and no bootstrap peers.
  #[must_use]
  pub fn evm_testnet() -> Self {
    Self::evm("evm-testnet", 0x0000_000a, 5920)
  }

  /// The two evm-* networks, which differ in name, code and the EVM chain
  /// ids. Every fork is at genesis, as the branch defines them, though
  /// its node then cannot run their Pact chains: `migratePlatformShare`
  /// at genesis makes its guard fail. Here the migration runs only at a
  /// fork height, so it never runs on these networks.
  fn evm(name: &str, code: u32, evm_chain_ids: u64) -> Self {
    let chain_time = |c: u32| {
      if EVM_CHAINS.contains(&c) {
        EVM_GENESIS_TIME
      } else {
        REVOLUTION_GENESIS_TIME
      }
    };
    let provider = |c: u32| match c {
      c if c < EVM_CHAINS.start => ProviderKind::Pact,
      c if EVM_CHAINS.contains(&c) => ProviderKind::Evm {
        chain_id: evm_chain_ids + u64::from(c - EVM_CHAINS.start),
      },
      _ => ProviderKind::Minimal,
    };
    Self {
      name: name.to_owned(),
      code,
      graph: ChainGraph::d4k4(),
      earlier_graphs: Vec::new(),
      // The Revolution branch has every fork it knows at genesis; it does
      // not know the post-quantum branch's `Chainweb33`.
      forks: Forks::new(Fork::ALL.into_iter().map(|fork| {
        let at = if fork == Fork::Chainweb33 {
          ForkHeight::Never
        } else {
          ForkHeight::Genesis
        };
        (fork, OnChains::All(at))
      })),
      fork_number: 1,
      fork_vote_casting_length: 20,
      block_delay: 30_000_000,
      window: 120,
      genesis: Genesis {
        time: each((0..98).map(|c| (c, chain_time(c)))),
        target: OnChains::All(DEVELOPMENT_TARGET),
      },
      upgrades: Vec::new(),
      max_block_gas_limit: Rule::always(None),
      spv_proof_root_valid_window: Rule::always(None),
      initial_gas_model: Rule::always(InitialGasModel::Post32),
      verifier_plugins: Rule::always(REVOLUTION_PLUGINS),
      signature_schemes: OnChains::All(Rule {
        above: vec![(ForkHeight::Never, POST_QUANTUM_SCHEMES)],
        bottom: CLASSIC_SCHEMES,
      }),
      gas_fee_quirks: Vec::new(),
      cheats: Cheats {
        disable_pow: true,
        fake_first_epoch_start: true,
      },
      payload_providers: each((0..98).map(|c| (c, provider(c)))),
      bootstrap_peers: &[],
      peer_validation: false,
    }
  }

  /// A known network by the code its block headers carry.
  #[must_use]
  pub fn by_code(code: u32) -> Option<Self> {
    match code {
      0x0000_0001 => Some(Self::recap_development()),
      0x0000_0002 => Some(Self::development()),
      0x0000_0005 => Some(Self::mainnet01()),
      0x0000_0007 => Some(Self::testnet04()),
      0x0000_0008 => Some(Self::testnet06()),
      0x0000_000a => Some(Self::evm_testnet()),
      0x0000_000b => Some(Self::evm_development()),
      _ => None,
    }
  }

  /// A known network by the name its commands carry.
  #[must_use]
  pub fn by_name(name: &str) -> Option<Self> {
    match name {
      "development" => Some(Self::development()),
      "mainnet01" => Some(Self::mainnet01()),
      "testnet04" => Some(Self::testnet04()),
      "testnet06" => Some(Self::testnet06()),
      "recap-development" => Some(Self::recap_development()),
      "evm-development" => Some(Self::evm_development()),
      "evm-testnet" => Some(Self::evm_testnet()),
      _ => None,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn development_has_every_fork_at_genesis_but_the_platform_share_migration_chainweb33_and_hashed_work() {
    let v = ChainwebVersion::development();
    let never = [Fork::MigratePlatformShare, Fork::Chainweb33, Fork::HashedAdjacentRecord];
    for chain in (0..20).map(ChainId) {
      for fork in Fork::ALL {
        let expected = if never.contains(&fork) {
          ForkHeight::Never
        } else {
          ForkHeight::Genesis
        };
        assert_eq!(v.forks.height(fork, chain), expected, "{} on {chain}", fork.name());
        assert_eq!(v.forks.active(fork, chain, 0, 0), !never.contains(&fork));
      }
      assert_eq!(v.upgrade_at(chain, 0), None);
    }
  }

  /// `Chainweb33` is a fork-number fork, never in force on a network this
  /// repository ships, so their gas model and signature schemes are what
  /// chainweb-node 3.2.1 has at every height and fork number.
  #[test]
  fn chainweb33_is_off_everywhere_until_turned_on() {
    for v in [
      ChainwebVersion::development(),
      ChainwebVersion::mainnet01(),
      ChainwebVersion::testnet04(),
      ChainwebVersion::testnet06(),
      ChainwebVersion::recap_development(),
    ] {
      for chain in v.graph.chains() {
        assert_eq!(v.forks.height(Fork::Chainweb33, chain), ForkHeight::Never, "{}", v.name);
        for (height, number) in [(0, 0), (u64::MAX, 1), (u64::MAX, u32::MAX)] {
          assert!(!v.forks.active(Fork::Chainweb33, chain, height, number));
          assert_ne!(
            *v.initial_gas_model.at(height, number),
            InitialGasModel::Post33,
            "{}",
            v.name
          );
          assert!(v.signature_schemes_at(chain, height, number).len() <= 2, "{}", v.name);
        }
      }
    }
    let d = ChainwebVersion::development();
    assert_eq!(*d.initial_gas_model.at(0, 0), InitialGasModel::Post32);
    assert_eq!(d.signature_schemes_at(ChainId(0), 0, 0), CLASSIC_SCHEMES);
    let pq = ChainwebVersion::development().with_chainweb33(ForkHeight::Genesis);
    assert!(pq.forks.active(Fork::Chainweb33, ChainId(3), 0, 0));
    assert_eq!(*pq.initial_gas_model.at(0, 0), InitialGasModel::Post33);
    assert_eq!(pq.signature_schemes_at(ChainId(3), 0, 0), POST_QUANTUM_SCHEMES);
    let m = ChainwebVersion::mainnet01();
    assert_eq!(m.signature_schemes_at(ChainId(0), 4_177_888, 0), ED25519_SCHEMES);
    assert_eq!(m.signature_schemes_at(ChainId(0), 4_177_889, 1), CLASSIC_SCHEMES);
    let m = m.with_chainweb33(ForkHeight::Number(2));
    assert!(!m.forks.active(Fork::Chainweb33, ChainId(0), u64::MAX, 1));
    assert!(m.forks.active(Fork::Chainweb33, ChainId(0), 0, 2));
    assert_eq!(*m.initial_gas_model.at(7_000_000, 1), InitialGasModel::Post32);
    assert_eq!(*m.initial_gas_model.at(7_000_000, 2), InitialGasModel::Post33);
    assert_eq!(m.signature_schemes_at(ChainId(0), 7_000_000, 1), CLASSIC_SCHEMES);
    assert_eq!(m.signature_schemes_at(ChainId(0), 7_000_000, 2), POST_QUANTUM_SCHEMES);
  }

  #[test]
  fn real_networks_define_every_fork_on_every_chain() {
    for v in [
      ChainwebVersion::mainnet01(),
      ChainwebVersion::testnet04(),
      ChainwebVersion::testnet06(),
      ChainwebVersion::recap_development(),
      ChainwebVersion::evm_development(),
      ChainwebVersion::evm_testnet(),
    ] {
      for chain in v.graph.chains() {
        assert!(v.provider(chain).is_some(), "{} provider on {chain}", v.name);
        for fork in Fork::ALL {
          assert!(v.forks.defines(fork, chain), "{} {} on {chain}", v.name, fork.name());
        }
        assert!(v.genesis.time.get(chain).is_some());
        assert!(v.genesis.target.get(chain).is_some());
      }
    }
  }

  #[test]
  fn graphs_change_at_twenty_chains() {
    let v = ChainwebVersion::mainnet01();
    assert_eq!(v.graph_at(0).order(), 10);
    assert_eq!(v.graph_at(852_053).order(), 10);
    assert_eq!(v.graph_at(852_054).order(), 20);
    assert_eq!(v.genesis_height(ChainId(9)), Some(0));
    assert_eq!(v.genesis_height(ChainId(10)), Some(852_054));
    assert_eq!(v.genesis_height(ChainId(20)), None);
    assert_eq!(v.genesis_graph(ChainId(19)).map(ChainGraph::order), Some(20));
    let d = ChainwebVersion::development();
    assert_eq!(d.genesis_height(ChainId(19)), Some(0));
    let t = ChainwebVersion::testnet06();
    assert_eq!(t.graph_at(0).order(), 20);
    assert_eq!(t.genesis_height(ChainId(19)), Some(0));
  }

  #[test]
  fn upgrades_run_at_their_fork_heights() {
    let v = ChainwebVersion::mainnet01();
    let at = |c: u32, h: u64| v.upgrade_at(ChainId(c), h).map(|(u, s)| (u, s.precocious));
    assert_eq!(at(0, 140_808), Some((Upgrade::CoinV2(0), false)));
    assert_eq!(at(1, 140_808), None);
    assert_eq!(at(1, 140_809), Some((Upgrade::CoinV2(1), false)));
    assert_eq!(at(12, 140_808), None);
    assert_eq!(at(5, 1_722_500), Some((Upgrade::CoinV3, true)));
    assert_eq!(at(17, 2_605_663), Some((Upgrade::CoinV4, true)));
    assert_eq!(at(3, 2_766_630), Some((Upgrade::CoinV5, true)));
    assert_eq!(at(19, 4_577_530), Some((Upgrade::CoinV6, false)));
    assert_eq!(at(0, 852_054), Some((Upgrade::Kad20Chains, false)));
    assert_eq!(at(1, 852_054), None);
    let t = ChainwebVersion::testnet04();
    assert_eq!(t.upgrade_at(ChainId(4), 1).map(|(u, _)| u), Some(Upgrade::CoinV2(4)));
    assert_eq!(t.upgrade_at(ChainId(14), 337_000), None);
    let t = ChainwebVersion::testnet06();
    let at = |c: u32, h: u64| t.upgrade_at(ChainId(c), h).map(|(u, s)| (u, s.precocious));
    assert_eq!(at(0, 3), Some((Upgrade::OtherCoinV2, false)));
    assert_eq!(at(1, 3), None);
    assert_eq!(at(19, 4), Some((Upgrade::OtherCoinV2, false)));
    assert_eq!(at(7, 80), Some((Upgrade::CoinV3, true)));
    assert_eq!(at(7, 115), Some((Upgrade::CoinV4, true)));
    assert_eq!(at(7, 165), Some((Upgrade::CoinV5, true)));
    assert_eq!(at(7, 600), Some((Upgrade::CoinV6, false)));
    assert_eq!(at(0, 60), None);
    let r = ChainwebVersion::recap_development();
    assert_eq!(r.upgrade_at(ChainId(0), 3).map(|(u, _)| u), Some(Upgrade::RecapCoinV2));
    assert_eq!(r.upgrade_at(ChainId(0), 600), None);
  }

  #[test]
  fn spv_proofs_root_where_the_target_first_sees_the_source_within_the_window() {
    let v = spv_proofs("mainnet01").unwrap();
    let root = |s: u32, t: u32, h: u64| v.root_height(ChainId(s), ChainId(t), h);
    assert_eq!(root(3, 3, 7_000_000), Some(7_000_000));
    assert_eq!(root(0, 5, 7_000_000), Some(7_000_001));
    assert_eq!(root(0, 1, 7_000_000), Some(7_000_003));
    // Two blocks apart on the Petersen graph, the root lands on the twenty
    // chain graph, where they are three apart.
    assert_eq!(root(0, 1, MAINNET_TO_20_CHAINS - 3), Some(MAINNET_TO_20_CHAINS - 1));
    assert_eq!(root(0, 1, MAINNET_TO_20_CHAINS - 2), Some(MAINNET_TO_20_CHAINS + 3));
    assert_eq!(root(0, 12, 852_000), None);

    // 525,600 blocks under the 3.2 fork, which mainnet01 is at.
    assert_eq!(v.root_floor(7_465_411), 7_465_411 - 525_600);
    assert_eq!(v.root_floor(100), 0);
    let t = spv_proofs("testnet04").unwrap();
    assert_eq!(t.root_floor(6_000_000), 5_980_000);
    assert_eq!(t.root_floor(5_000_000), 0);
  }

  #[test]
  fn spv_proofs_are_the_networks_own() {
    for name in [
      "development",
      "mainnet01",
      "testnet04",
      "testnet06",
      "recap-development",
      "evm-development",
      "evm-testnet",
    ] {
      let v = ChainwebVersion::by_name(name).unwrap();
      match spv_proofs(name) {
        Some(p) => {
          assert_eq!(p.graph, v.graph, "{name}");
          assert_eq!(p.earlier_graphs, v.earlier_graphs, "{name}");
          assert_eq!(p.fork_number, v.fork_number, "{name}");
          assert_eq!(p.window, v.spv_proof_root_valid_window, "{name}");
        },
        None => assert_eq!(v.spv_proof_root_valid_window, Rule::always(None), "{name}"),
      }
    }
  }

  #[test]
  fn rules_follow_the_fork_table() {
    let v = ChainwebVersion::mainnet01();
    assert_eq!(*v.initial_gas_model.at(6_510_742, 0), InitialGasModel::Pre31);
    assert_eq!(*v.initial_gas_model.at(6_510_743, 0), InitialGasModel::Post31);
    assert_eq!(*v.initial_gas_model.at(6_510_743, 1), InitialGasModel::Post32);
    assert_eq!(*v.spv_proof_root_valid_window.at(6_269_345, 0), Some(20_000));
    assert_eq!(*v.spv_proof_root_valid_window.at(6_510_743, 0), None);
    assert_eq!(*v.max_block_gas_limit.at(2_988_324, 0), None);
    assert_eq!(*v.max_block_gas_limit.at(2_988_325, 0), Some(180_000));
    assert_eq!(*v.verifier_plugins.at(4_577_529, 0), &[] as &[&str]);
    assert_eq!(*v.verifier_plugins.at(4_577_530, 0), HYPERLANE);
    let t = ChainwebVersion::testnet06();
    assert_eq!(*t.initial_gas_model.at(0, 0), InitialGasModel::Post31);
    assert_eq!(*t.initial_gas_model.at(u64::MAX, 0), InitialGasModel::Post31);
    assert_eq!(*t.initial_gas_model.at(0, 1), InitialGasModel::Post32);
    assert_eq!(*t.max_block_gas_limit.at(0, 0), Some(180_000));
    assert_eq!(*t.spv_proof_root_valid_window.at(u64::MAX, 1), None);
    assert_eq!(*t.verifier_plugins.at(599, 0), &[] as &[&str]);
    assert_eq!(*t.verifier_plugins.at(600, 0), HYPERLANE);
    assert!(!t.forks.active(Fork::Chainweb32, ChainId(0), u64::MAX, 0));
    assert!(t.forks.active(Fork::Chainweb32, ChainId(0), 0, 1));
    assert!(
      !t.forks
        .active(Fork::MigratePlatformShare, ChainId(0), u64::MAX, u32::MAX)
    );
    assert_eq!(t.latest_behavior_height(), 701);
  }

  #[test]
  fn names_resolve() {
    for name in [
      "development",
      "mainnet01",
      "testnet04",
      "testnet06",
      "recap-development",
      "evm-development",
      "evm-testnet",
    ] {
      assert_eq!(ChainwebVersion::by_name(name).map(|v| v.name), Some(name.to_owned()));
    }
    assert_eq!(ChainwebVersion::by_name("devnet"), None);
    for code in [1, 2, 5, 7, 8, 10, 11] {
      assert_eq!(ChainwebVersion::by_code(code).map(|v| v.code), Some(code));
    }
    assert_eq!(ChainwebVersion::by_code(6), None);
  }

  #[test]
  fn evm_networks_run_pact_evm_and_minimal_chains() {
    for (v, first_evm) in [
      (ChainwebVersion::evm_development(), 1789),
      (ChainwebVersion::evm_testnet(), 5920),
    ] {
      assert_eq!(v.graph.order(), 98);
      assert_eq!(v.provider(ChainId(0)), Some(ProviderKind::Pact));
      assert_eq!(v.provider(ChainId(19)), Some(ProviderKind::Pact));
      assert_eq!(v.provider(ChainId(20)), Some(ProviderKind::Evm { chain_id: first_evm }));
      assert_eq!(
        v.provider(ChainId(24)),
        Some(ProviderKind::Evm {
          chain_id: first_evm + 4
        })
      );
      assert_eq!(v.provider(ChainId(25)), Some(ProviderKind::Minimal));
      assert_eq!(v.provider(ChainId(97)), Some(ProviderKind::Minimal));
      assert_eq!(v.provider(ChainId(98)), None);
      assert_eq!(v.genesis.time.get(ChainId(19)), Some(&REVOLUTION_GENESIS_TIME));
      assert_eq!(v.genesis.time.get(ChainId(20)), Some(&EVM_GENESIS_TIME));
      assert_eq!(v.genesis.time.get(ChainId(25)), Some(&REVOLUTION_GENESIS_TIME));
      for fork in Fork::ALL {
        let expected = if fork == Fork::Chainweb33 {
          ForkHeight::Never
        } else {
          ForkHeight::Genesis
        };
        assert_eq!(v.forks.height(fork, ChainId(50)), expected, "{}", fork.name());
      }
      assert_eq!(v.upgrade_at(ChainId(0), 0), None);
      assert_eq!(v.latest_behavior_height(), 1);
    }
    for v in [
      ChainwebVersion::development(),
      ChainwebVersion::mainnet01(),
      ChainwebVersion::testnet04(),
      ChainwebVersion::testnet06(),
      ChainwebVersion::recap_development(),
    ] {
      assert!(
        v.graph.chains().all(|c| v.provider(c) == Some(ProviderKind::Pact)),
        "{}",
        v.name
      );
    }
  }

  #[test]
  fn epochs_and_fork_epochs() {
    let v = ChainwebVersion::mainnet01();
    assert_eq!(v.effective_window(0), 12);
    assert_eq!(v.effective_window(120), 12);
    assert_eq!(v.effective_window(121), 120);
    assert!(v.is_last_in_epoch(11));
    assert!(v.is_last_in_epoch(119));
    assert!(!v.is_last_in_epoch(120));
    assert!(!v.is_last_in_epoch(131));
    assert!(v.is_last_in_epoch(239));
    assert_eq!(v.fork_epoch_length(), 14_400);
    assert!(v.is_fork_epoch_start(7_430_400));
    assert!(v.is_fork_vote_block(7_430_400 + 14_279));
    assert!(!v.is_fork_vote_block(7_430_400 + 14_280));
    // Two thirds of 14,280 casting blocks is 9,520 votes.
    assert!(v.votes_decide(9_520_000));
    assert!(v.votes_decide(9_519_500));
    assert!(!v.votes_decide(9_518_500));
    assert!(!v.votes_decide(9_519_499));
  }
}
