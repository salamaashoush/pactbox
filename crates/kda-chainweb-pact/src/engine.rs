//! The evaluator behind a block: the one thing the fork table chooses.
//! The block executor (`block`) does the rest once for every height:
//! decoding the payload, the reward, the block gas limit, assembling and
//! hashing the outputs.

use std::collections::BTreeSet;

use kda_chainweb_version::{Fork, ForkHeight};
use kda_pact_api::{Command, PactResult, Payload};
use kda_pact_num::Decimal;
use kda_pact_value::{KeySet, KeySetName, KeySetPredicate, ModuleName, NamespaceName, QualifiedName, Text};
use kda_pact_vm::ChainData;

use crate::block::BlockError;
use crate::exec::{BlockEnv, ExecSettings, Submitted, apply_coinbase, apply_command, apply_genesis};
use crate::miner::Miner;
use crate::state::PactState;

/// A command's output as its block records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
  /// The command result's JSON, in the engine's encoding.
  pub output: Vec<u8>,
  pub gas: u64,
  /// The command failed (and still paid for its gas).
  pub failed: bool,
  /// The gas limit the command asked for, before the block lowered it.
  pub gas_limit: u64,
}

/// What runs a block's Pact on one evaluator. Every method runs on the
/// chain's state as the block left it so far.
pub trait Engine {
  /// Runs what the version schedules at this block before its coinbase:
  /// upgrade transactions, or a migration Chainweb runs in code.
  ///
  /// # Errors
  ///
  /// An upgrade that fails, or one this engine does not run.
  fn upgrade(&mut self, state: &mut PactState, block: &BlockEnv<'_>) -> Result<(), BlockError>;

  /// The coinbase paying `miner` `reward`: the output it records.
  ///
  /// # Errors
  ///
  /// A coinbase that fails, which no valid block has.
  fn coinbase(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    reward: &Decimal,
  ) -> Result<Vec<u8>, BlockError>;

  /// The command at `index` of the block, its gas limit lowered to
  /// `gas_cap` when that is less: what the block has left.
  ///
  /// # Errors
  ///
  /// A command that cannot be read or cannot pay for its gas, which no
  /// valid block has.
  fn command(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    command: &Command,
    index: usize,
    gas_cap: Option<u64>,
  ) -> Result<CommandOutput, BlockError>;

  /// A genesis transaction, run with Chainweb's genesis grants; the output
  /// it records.
  ///
  /// # Errors
  ///
  /// A transaction that fails, which no genesis block has.
  fn genesis(
    &mut self,
    state: &mut PactState,
    block: &GenesisEnv<'_>,
    command: &Command,
  ) -> Result<Vec<u8>, BlockError>;
}

/// The genesis block a genesis transaction runs in.
pub struct GenesisEnv<'a> {
  pub version: &'a kda_chainweb_version::ChainwebVersion,
  pub chain: kda_chainweb_version::ChainId,
  pub chain_data: ChainData,
}

/// Pact 5, over `kda-pact-vm`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pact5;

fn read(index: usize, command: &Command) -> Result<Payload, BlockError> {
  Payload::from_json(&command.cmd).map_err(|e| BlockError::Transaction {
    index,
    error: e.to_string(),
  })
}

impl Engine for Pact5 {
  fn upgrade(&mut self, state: &mut PactState, block: &BlockEnv<'_>) -> Result<(), BlockError> {
    let height = block.height();
    if let Some((upgrade, _)) = block.version.upgrade_at(block.chain, height) {
      return Err(BlockError::UnsupportedUpgrade {
        height,
        upgrade: upgrade.module(),
      });
    }
    if block.forks().height(Fork::MigratePlatformShare, block.chain) == ForkHeight::Height(height) {
      migrate_platform_share(state).map_err(|e| BlockError::Upgrade {
        height,
        error: format!("{e:?}"),
      })?;
    }
    Ok(())
  }

  fn coinbase(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    reward: &Decimal,
  ) -> Result<Vec<u8>, BlockError> {
    apply_coinbase(state.machine(), block, &ExecSettings::chainweb(), miner, reward)
      .map_err(BlockError::Coinbase)
      .map(Option::unwrap_or_default)
  }

  fn command(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    command: &Command,
    index: usize,
    gas_cap: Option<u64>,
  ) -> Result<CommandOutput, BlockError> {
    let mut sub = Submitted::new(command, read(index, command)?);
    let gas_limit = sub.payload.meta.gas_limit;
    if let Some(cap) = gas_cap {
      sub.payload.meta.gas_limit = sub.payload.meta.gas_limit.min(cap);
    }
    let result = apply_command(state.machine(), block, &ExecSettings::chainweb(), miner, &sub)
      .map_err(|failure| BlockError::GasPurchase { index, failure })?;
    Ok(CommandOutput {
      output: result.to_json().into_bytes(),
      gas: result.gas,
      failed: matches!(result.result, PactResult::Failure(_)),
      gas_limit,
    })
  }

  fn genesis(
    &mut self,
    state: &mut PactState,
    block: &GenesisEnv<'_>,
    command: &Command,
  ) -> Result<Vec<u8>, BlockError> {
    let payload = read(0, command)?;
    let result = apply_genesis(
      state.machine(),
      &block.version.forks,
      block.chain,
      command,
      &payload,
      block.chain_data.clone(),
    )
    .map_err(BlockError::Genesis)?;
    Ok(result.to_json().into_bytes())
  }
}

/// `doMigratePlatformShare`: the keysets that guarded the platform share
/// and the community namespaces become the platform share's own, written
/// outside any transaction and without gas, before the coinbase.
fn migrate_platform_share(state: &mut PactState) -> Result<(), kda_pact_db::DbError> {
  let keyset = KeySet {
    keys: [
      "be6918da77866bd20fc2f6581dc9cdacd98372b9c427ac6f9e4f731f7861bca8",
      "128ad09365148288f27c16ce4ee3aceb524e00717cb253cb9f233bdea59b227e",
      "b21b3614b1e36c9b15d74efb4f3acaa846e2d96e81aa1661ae5686c8cbc36e7c",
      "4a6a31a21c0561a05b0d608bd27e9042e2d6d66eca855c7b5a20d052398257a9",
      "09f3981dc8855bc5eea026d266c9f055eae79dc9bfb8a34a6af50dad062be55a",
    ]
    .into_iter()
    .map(Text::from)
    .collect::<BTreeSet<_>>(),
    predicate: KeySetPredicate::Custom(QualifiedName {
      name: "keys-3".into(),
      module: ModuleName::new("pred", Some(NamespaceName("user".into()))),
    }),
  };
  let names = (0..10).map(|i| format!("PS_C{i}")).chain(
    [
      "ns-admin-keyset",
      "ns-operate-keyset",
      "kip-ns-admin",
      "marmalade-admin",
      "util-ns-admin",
      "flux-ns-admin",
    ]
    .map(str::to_owned),
  );
  for name in names {
    let name = KeySetName {
      name: name.into(),
      namespace: None,
    };
    state.db().write_keyset(&name, keyset.clone())?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use kda_chainweb_header::{BlockHash, BlockHeader, HeaderFields};
  use kda_chainweb_payload::PayloadHash;
  use kda_chainweb_version::{ChainId, ChainwebVersion, InitialGasModel};
  use kda_pact_db::{MemoryDb, WriteSemantics};
  use kda_pact_ir::Locations;

  use super::*;

  fn parent(height: u64, fork_number: u64) -> BlockHeader {
    BlockHeader::new(HeaderFields {
      fork_state: fork_number,
      creation_time: 0,
      parent: BlockHash([0; 32]),
      adjacents: Vec::new(),
      target: [0xff; 32],
      payload_hash: PayloadHash([0; 32]),
      chain: ChainId(0),
      weight: [0; 32],
      height,
      version: 5,
      epoch_start: 0,
      nonce: 0,
    })
  }

  /// The initial gas model, the verifier plugins and whether
  /// `chainweb230Pact` is in force for mainnet's block after `height` on
  /// chain 0, its parent at `fork_number`.
  fn mainnet_rules(height: u64, fork_number: u64) -> (InitialGasModel, &'static [&'static str], bool) {
    let version = ChainwebVersion::mainnet01();
    let parent = parent(height, fork_number);
    let block = BlockEnv {
      version: &version,
      chain: ChainId(0),
      parent: &parent,
    };
    (
      block.initial_gas_model(),
      block.verifier_plugins(),
      block.active(Fork::Chainweb230Pact),
    )
  }

  #[test]
  fn mainnet_rules_follow_the_parent_and_the_block() {
    // The initial gas model is the parent's: post31 from the block after
    // Chainweb31's successor.
    let model = |h, n| mainnet_rules(h, n).0;
    assert_eq!(model(6_510_742, 0), InitialGasModel::Pre31);
    assert_eq!(model(6_510_743, 0), InitialGasModel::Post31);
    assert_eq!(model(6_510_743, 1), InitialGasModel::Post32);
    assert_eq!(mainnet_rules(4_577_528, 0).1, &[] as &[&str]);
    assert_eq!(mainnet_rules(4_577_529, 0).1, &["hyperlane_v3_message"]);
    assert!(mainnet_rules(6_027_615, 0).2);
    assert!(!mainnet_rules(6_027_614, 0).2);
  }

  #[test]
  fn the_platform_share_migration_rewrites_keysets_at_its_height() {
    let v = ChainwebVersion::mainnet01();
    let mut state = PactState::new(Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)));
    let name = KeySetName {
      name: "ns-admin-keyset".into(),
      namespace: None,
    };
    for h in [6_335_856, 6_335_858] {
      let p = parent(h, 0);
      let block = BlockEnv {
        version: &v,
        chain: ChainId(3),
        parent: &p,
      };
      Pact5.upgrade(&mut state, &block).expect("no upgrade fails");
      assert_eq!(state.db().read_keyset(&name).expect("read"), None);
    }
    let p = parent(6_335_857, 0);
    let block = BlockEnv {
      version: &v,
      chain: ChainId(3),
      parent: &p,
    };
    Pact5.upgrade(&mut state, &block).expect("the migration");
    let ks = state.db().read_keyset(&name).expect("read").expect("written");
    assert_eq!(ks.keys.len(), 5);
    assert!(matches!(&ks.predicate, KeySetPredicate::Custom(q) if q.to_string() == "user.pred.keys-3"));
    let ps = KeySetName {
      name: "PS_C9".into(),
      namespace: None,
    };
    assert!(state.db().read_keyset(&ps).expect("read").is_some());
  }

  #[test]
  fn a_pact4_upgrade_has_no_place_in_a_pact5_block() {
    let v = ChainwebVersion::recap_development();
    let mut state = PactState::new(Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)));
    let p = parent(59, 0);
    let block = BlockEnv {
      version: &v,
      chain: ChainId(0),
      parent: &p,
    };
    assert!(matches!(
      Pact5.upgrade(&mut state, &block),
      Err(BlockError::UnsupportedUpgrade { height: 60, .. })
    ));
  }
}
