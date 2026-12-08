//! Engine API `PayloadAttributesV3` derivation from Chainweb's consensus
//! context, matching `Chainweb.PayloadProvider.EVM.mkPayloadAttributes`.

use alloy_eips::eip4895::Withdrawal;
use alloy_primitives::{Address, B256};
use alloy_rpc_types_engine::PayloadAttributes;
use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_provider::{NewBlockCtx, SyncState};

/// EVM block timestamp from the parent EVM block's timestamp (seconds) and
/// the parent Chainweb block's creation time (microseconds):
/// `max(parent_evm_timestamp + 1, ceil(parent_cw_creation_time / 1_000_000))`.
#[must_use]
pub fn evm_timestamp(parent_evm_timestamp: u64, parent_cw_creation_time_micros: i64) -> u64 {
  let cw_secs = if parent_cw_creation_time_micros <= 0 {
    0
  } else {
    parent_cw_creation_time_micros.unsigned_abs().div_ceil(1_000_000)
  };
  parent_evm_timestamp.saturating_add(1).max(cw_secs)
}

/// Converts a Chainweb parent block hash into the EVM `parentBeaconBlockRoot`:
/// the raw 32 bytes of the SHA-512/256 block hash, without byte reversal.
#[must_use]
pub fn beacon_block_root(parent_cw_hash: BlockHash) -> B256 {
  B256::from(parent_cw_hash.0)
}

/// Builds the single EIP-4895 withdrawal paying the block miner reward in
/// `GStu` (`1 GStu = 1 gwei = 10^9 wei`).
#[must_use]
pub fn reward_withdrawal(height: u64, miner_address: Address, miner_reward_gstu: u64) -> Withdrawal {
  Withdrawal {
    index: height,
    validator_index: 0,
    address: miner_address,
    amount: miner_reward_gstu,
  }
}

/// Builds `PayloadAttributesV3` for mining the next EVM block on `parent`
/// with parent EVM timestamp `parent_evm_timestamp`.
#[must_use]
pub fn payload_attributes(
  parent: &SyncState,
  parent_evm_timestamp: u64,
  next: NewBlockCtx,
  miner_address: Address,
) -> PayloadAttributes {
  let height = parent.height + 1;
  PayloadAttributes {
    timestamp: evm_timestamp(parent_evm_timestamp, next.parent_creation_time),
    prev_randao: B256::ZERO,
    suggested_fee_recipient: miner_address,
    withdrawals: Some(vec![reward_withdrawal(height, miner_address, next.miner_reward)]),
    parent_beacon_block_root: Some(beacon_block_root(parent.hash)),
    slot_number: None,
    target_gas_limit: None,
  }
}
