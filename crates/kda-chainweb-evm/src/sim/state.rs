//! Deterministic in-memory Ethereum state with `alloy-trie` MPT state roots
//! and Kadena's shared `0x420` SHA-512/256 precompile over `evm2`.

use std::collections::BTreeMap;
use std::convert::Infallible;

use alloy_genesis::Genesis;
use alloy_primitives::{Address, B256, Bytes, KECCAK256_EMPTY, U256, keccak256};
use alloy_rlp::RlpEncodable;
use alloy_trie::{EMPTY_ROOT_HASH, HashBuilder, Nibbles};
use evm2::{
  BaseEvmTypes, SpecId,
  block::BundleState,
  bytecode::Bytecode,
  evm::{AccountInfo, DatabaseRef, precompile::PrecompileOutput},
  precompiles::{Precompile, PrecompileId},
};

use crate::{SHA512_256_PRECOMPILE_ADDRESS, sha512_256_precompile_gas};

/// Builds `evm2`'s base precompile set for `spec` with Kadena's `0x0420`
/// SHA-512/256 precompile backed by `kda_pact_crypto::sha512_256`.
#[must_use]
pub fn kadena_precompiles(spec: SpecId) -> evm2::Precompiles<BaseEvmTypes> {
  let mut precompiles = evm2::Precompiles::base(spec);
  precompiles.as_map_mut().insert(Precompile::new(
    SHA512_256_PRECOMPILE_ADDRESS,
    PrecompileId::custom("kadena-sha512-256"),
    |evm, message, gas| {
      let input = evm.message_input(message);
      let cost = sha512_256_precompile_gas(input.len());
      gas.spend(cost)?;
      let digest = kda_pact_crypto::sha512_256(&[input]);
      Ok(PrecompileOutput::new(Bytes::copy_from_slice(&digest)))
    },
  ));
  precompiles
}

/// Persisted Ethereum account record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimAccount {
  pub nonce: u64,
  pub balance: U256,
  pub code_hash: B256,
}

#[derive(RlpEncodable)]
struct RlpAccount {
  nonce: u64,
  balance: U256,
  storage_root: B256,
  code_hash: B256,
}

/// Deterministic, cloneable in-memory Ethereum world state.
#[derive(Clone, Debug, Default)]
pub struct SimState {
  accounts: BTreeMap<Address, SimAccount>,
  storage: BTreeMap<Address, BTreeMap<U256, U256>>,
  codes: BTreeMap<B256, Bytes>,
  block_hashes: BTreeMap<u64, B256>,
}

impl SimState {
  /// Loads genesis accounts, bytecodes, and storage slots from `genesis`.
  #[must_use]
  pub fn from_genesis(genesis: &Genesis) -> Self {
    let mut state = Self::default();
    for (&address, account) in &genesis.alloc {
      let nonce = account.nonce.unwrap_or(0);
      let balance = account.balance;
      let code_hash = match &account.code {
        Some(code) if !code.is_empty() => {
          let hash = keccak256(code);
          state.codes.insert(hash, code.clone());
          hash
        },
        _ => KECCAK256_EMPTY,
      };
      let mut slots = BTreeMap::new();
      if let Some(storage) = &account.storage {
        for (&k, &v) in storage {
          let val = U256::from_be_bytes(v.0);
          if !val.is_zero() {
            slots.insert(U256::from_be_bytes(k.0), val);
          }
        }
      }
      if nonce == 0 && balance.is_zero() && code_hash == KECCAK256_EMPTY && slots.is_empty() {
        continue;
      }
      state.accounts.insert(
        address,
        SimAccount {
          nonce,
          balance,
          code_hash,
        },
      );
      if !slots.is_empty() {
        state.storage.insert(address, slots);
      }
    }
    state
  }

  /// Records the canonical block hash for `number` (for `BLOCKHASH` opcode).
  pub fn set_block_hash(&mut self, number: u64, hash: B256) {
    self.block_hashes.insert(number, hash);
  }

  /// Account record for `address`, if present.
  #[must_use]
  pub fn account(&self, address: &Address) -> Option<&SimAccount> {
    self.accounts.get(address)
  }

  /// Raw bytecode for `address` (empty if EOA or absent).
  #[must_use]
  pub fn code(&self, address: &Address) -> Bytes {
    self
      .accounts
      .get(address)
      .and_then(|a| self.codes.get(&a.code_hash))
      .cloned()
      .unwrap_or_default()
  }

  /// Storage slot value for `(address, slot)` (`U256::ZERO` if absent).
  #[must_use]
  pub fn storage_slot(&self, address: &Address, slot: U256) -> U256 {
    self
      .storage
      .get(address)
      .and_then(|m| m.get(&slot))
      .copied()
      .unwrap_or(U256::ZERO)
  }

  /// Applies an executed block's [`BundleState`] onto this world state.
  pub fn apply_bundle(&mut self, bundle: &BundleState) {
    for (&hash, code) in &bundle.contracts {
      if hash != KECCAK256_EMPTY {
        self.codes.insert(hash, code.original_bytes());
      }
    }
    for (&address, account) in &bundle.state {
      if account.status.was_destroyed() {
        self.storage.remove(&address);
      }
      match &account.info {
        None => {
          self.accounts.remove(&address);
          self.storage.remove(&address);
        },
        Some(info) => {
          let code_hash = info.code_hash;
          if let Some(code) = &info.code
            && code_hash != KECCAK256_EMPTY
          {
            self.codes.insert(code_hash, code.original_bytes());
          }
          if info.nonce == 0 && info.balance.is_zero() && code_hash == KECCAK256_EMPTY {
            self.accounts.remove(&address);
            self.storage.remove(&address);
            continue;
          }
          self.accounts.insert(
            address,
            SimAccount {
              nonce: info.nonce,
              balance: info.balance,
              code_hash,
            },
          );
          if !account.storage.is_empty() {
            let entry = self.storage.entry(address).or_default();
            for (&slot, slot_val) in &account.storage {
              if slot_val.present_value.is_zero() {
                entry.remove(&slot);
              } else {
                entry.insert(slot, slot_val.present_value);
              }
            }
            if entry.is_empty() {
              self.storage.remove(&address);
            }
          }
        },
      }
    }
  }

  /// Computes the exact Ethereum Merkle Patricia Trie `stateRoot` of this state.
  #[must_use]
  pub fn state_root(&self) -> B256 {
    if self.accounts.is_empty() {
      return EMPTY_ROOT_HASH;
    }
    let mut leaves: Vec<(B256, Vec<u8>)> = self
      .accounts
      .iter()
      .map(|(address, acct)| {
        let storage_root = self.storage_root(address);
        let encoded = alloy_rlp::encode(RlpAccount {
          nonce: acct.nonce,
          balance: acct.balance,
          storage_root,
          code_hash: acct.code_hash,
        });
        (keccak256(address.as_slice()), encoded)
      })
      .collect();
    leaves.sort_unstable_by_key(|a| a.0);
    let mut hb = HashBuilder::default();
    for (key, value) in leaves {
      hb.add_leaf(Nibbles::unpack(key), &value);
    }
    hb.root()
  }

  fn storage_root(&self, address: &Address) -> B256 {
    let Some(slots) = self.storage.get(address) else {
      return EMPTY_ROOT_HASH;
    };
    if slots.is_empty() {
      return EMPTY_ROOT_HASH;
    }
    let mut leaves: Vec<(B256, Vec<u8>)> = slots
      .iter()
      .filter(|(_, v)| !v.is_zero())
      .map(|(k, v)| (keccak256(k.to_be_bytes::<32>()), alloy_rlp::encode(v)))
      .collect();
    if leaves.is_empty() {
      return EMPTY_ROOT_HASH;
    }
    leaves.sort_unstable_by_key(|a| a.0);
    let mut hb = HashBuilder::default();
    for (key, value) in leaves {
      hb.add_leaf(Nibbles::unpack(key), &value);
    }
    hb.root()
  }
}

impl DatabaseRef for SimState {
  type Error = Infallible;

  fn get_account(&self, address: &Address) -> Result<Option<AccountInfo>, Self::Error> {
    Ok(self.accounts.get(address).map(|a| {
      let code = if a.code_hash == KECCAK256_EMPTY {
        None
      } else {
        self.codes.get(&a.code_hash).cloned().map(Bytecode::new_raw)
      };
      AccountInfo {
        balance: a.balance,
        nonce: a.nonce,
        code_hash: a.code_hash,
        code,
        ..AccountInfo::default()
      }
    }))
  }

  fn get_code_by_hash(&self, code_hash: &B256) -> Result<Bytecode, Self::Error> {
    if *code_hash == KECCAK256_EMPTY {
      return Ok(Bytecode::default());
    }
    Ok(
      self
        .codes
        .get(code_hash)
        .cloned()
        .map(Bytecode::new_raw)
        .unwrap_or_default(),
    )
  }

  fn get_storage(&self, address: &Address, key: &U256) -> Result<U256, Self::Error> {
    Ok(self.storage_slot(address, *key))
  }

  fn get_block_hash(&self, number: &U256) -> Result<B256, Self::Error> {
    let n = u64::try_from(*number).unwrap_or(u64::MAX);
    Ok(self.block_hashes.get(&n).copied().unwrap_or(B256::ZERO))
  }
}
