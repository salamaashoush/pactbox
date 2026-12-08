//! Isolated lazy-loaded browser WASM module for Kadena Chainweb Revolution
//! EVM simulation (`evm-development` / `evm-testnet`, chains 20..=24).
//!
//! Keeps `evm2` and `alloy` completely outside `pactbox-runtime-wasm`,
//! `pactbox-toolchain-wasm`, and `pactbox-dev-wallet-wasm` so Pact-only
//! browser hosts pay zero bundle overhead (Decision D7 / D10).

use pactbox_chainweb_evm::{Address, SimEvmChain, XEventId};
use pactbox_chainweb_genesis::genesis_payload_hash;
use pactbox_chainweb_header::{BlockHash, genesis_header};
use pactbox_chainweb_pact::miner_reward;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use serde_json::json;
use wasm_bindgen::prelude::wasm_bindgen;

/// Synthetic Chainweb block interval used when advancing EVM blocks in the
/// standalone browser simulator (1.5 seconds, matching `evm-development`).
const SIM_BLOCK_INTERVAL_MICROS: i64 = 1_500_000;

fn parse_version(network: &str) -> Result<ChainwebVersion, String> {
  match network {
    "evm-development" => Ok(ChainwebVersion::evm_development()),
    "evm-testnet" => Ok(ChainwebVersion::evm_testnet()),
    other => Err(format!(
      "unknown EVM network `{other}` (expected `evm-development` or `evm-testnet`)"
    )),
  }
}

/// In-browser Chainweb EVM chain simulator speaking Ethereum JSON-RPC 2.0 and
/// Chainweb SPV `FakeEventProof`.
#[wasm_bindgen]
pub struct EvmSimulator {
  version: ChainwebVersion,
  chain: ChainId,
  sim: SimEvmChain,
  cw_parent_hash: BlockHash,
  cw_parent_time: i64,
  auto_mine: bool,
}

#[wasm_bindgen]
impl EvmSimulator {
  /// Creates a new EVM simulator at genesis for `network` (`"evm-development"`
  /// or `"evm-testnet"`) and Chainweb `chain_id` (`20..=24`).
  ///
  /// # Errors
  ///
  /// Unknown network name or non-EVM chain ID.
  #[wasm_bindgen(constructor)]
  pub fn new(network: &str, chain_id: u32) -> Result<Self, String> {
    let version = parse_version(network)?;
    let chain = ChainId(chain_id);
    if !matches!(version.provider(chain), Some(ProviderKind::Evm { .. })) {
      return Err(format!("chain {chain_id} is not an EVM chain on `{network}`"));
    }
    let sim = SimEvmChain::new(version.clone(), chain, Address::ZERO)?;
    let pin = genesis_payload_hash(&version, chain).unwrap_or(sim.head().payload_hash);
    let cw_gen = genesis_header(&version, chain, pin)
      .ok_or_else(|| format!("missing Chainweb genesis header for `{network}` chain {chain_id}"))?;
    Ok(Self {
      version,
      chain,
      sim,
      cw_parent_hash: cw_gen.hash(),
      cw_parent_time: cw_gen.creation_time(),
      auto_mine: true,
    })
  }

  /// Dispatches a JSON-RPC 2.0 request (single object or batch array) and
  /// returns the JSON-RPC 2.0 response string. When `auto_mine` is enabled
  /// (the default), queued transactions are sealed into a new block right away.
  pub fn rpc(&mut self, request_json: &str) -> String {
    let resp = self.sim.rpc(request_json);
    if self.auto_mine && self.sim.pending_count() > 0 {
      let _ = self.mine_block();
    }
    resp
  }

  /// Enables or disables automatic block sealing after `eth_sendRawTransaction`.
  #[wasm_bindgen(js_name = setAutoMine)]
  pub fn set_auto_mine(&mut self, enabled: bool) {
    self.auto_mine = enabled;
  }

  /// Seals the next EVM block, draining queued transactions and crediting
  /// Chainweb's block reward via EIP-4895 withdrawal. Returns the new EVM
  /// block hash (`0x...`).
  ///
  /// # Errors
  ///
  /// Block execution failure.
  #[wasm_bindgen(js_name = mineBlock)]
  pub fn mine_block(&mut self) -> Result<String, String> {
    let next_height = self.sim.head().header.number + 1;
    let reward = miner_reward(next_height, self.version.graph.order()).0;
    let block = self.sim.seal_block(self.cw_parent_hash, self.cw_parent_time, reward)?;
    let hash = format!("{:#x}", block.block_hash);
    self.cw_parent_hash = BlockHash(block.block_hash.0);
    self.cw_parent_time = self.cw_parent_time.saturating_add(SIM_BLOCK_INTERVAL_MICROS);
    Ok(hash)
  }

  /// Current EVM block height.
  #[wasm_bindgen(js_name = blockNumber)]
  #[must_use]
  pub fn block_number(&self) -> u64 {
    self.sim.head().header.number
  }

  /// Ethereum chain ID (e.g. `1789` for `evm-development` chain 20).
  #[wasm_bindgen(js_name = chainId)]
  #[must_use]
  pub fn chain_id(&self) -> u64 {
    self.sim.eth_chain_id()
  }

  /// Chainweb chain ID (`20..=24`).
  #[wasm_bindgen(js_name = chainwebChainId)]
  #[must_use]
  pub fn chainweb_chain_id(&self) -> u32 {
    self.chain.0
  }

  /// Generates Chainweb's `FakeEventProof` JSON for a `CrosschainInitialized`
  /// log at `(height, tx_index, event_index)` targeting `target_chain`.
  ///
  /// # Errors
  ///
  /// Missing block/transaction/log or invalid `CrosschainInitialized` event.
  #[wasm_bindgen(js_name = eventProof)]
  pub fn event_proof(&self, target_chain: u32, height: u64, tx_index: u64, event_index: u64) -> Result<String, String> {
    self
      .sim
      .event_proof(
        ChainId(target_chain),
        XEventId {
          height,
          transaction_index: tx_index,
          event_index,
        },
      )
      .map_err(|e| e.to_string())
  }

  /// Resets the simulator back to genesis state.
  ///
  /// # Errors
  ///
  /// Genesis re-initialization failure.
  pub fn reset(&mut self) -> Result<(), String> {
    let fresh = Self::new(&self.version.name, self.chain.0)?;
    let auto_mine = self.auto_mine;
    *self = fresh;
    self.auto_mine = auto_mine;
    Ok(())
  }
}

/// Returns JSON metadata describing the built-in Revolution EVM networks,
/// their chain ID mappings, and the primary pre-funded `evm-development` account.
#[wasm_bindgen(js_name = evmNetworksJson)]
#[must_use]
pub fn evm_networks_json() -> String {
  let build = |v: ChainwebVersion| {
    let chains: Vec<_> = v
      .graph
      .chains()
      .filter_map(|c| match v.provider(c) {
        Some(ProviderKind::Evm { chain_id }) => Some(json!({
          "chainwebChainId": c.0,
          "ethChainId": chain_id,
          "ethChainIdHex": format!("0x{chain_id:x}"),
        })),
        _ => None,
      })
      .collect();
    json!({
      "name": v.name,
      "chains": chains,
    })
  };
  json!({
    "networks": [
      build(ChainwebVersion::evm_development()),
      build(ChainwebVersion::evm_testnet()),
    ],
    "devnetFundedAccount": "0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6",
  })
  .to_string()
}
