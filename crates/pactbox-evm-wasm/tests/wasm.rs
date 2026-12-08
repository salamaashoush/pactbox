#![cfg(target_arch = "wasm32")]
//! Smoke tests of the isolated browser EVM simulator in Node (`wasm-pack test --node`).

#[cfg(test)]
mod tests {
  use pactbox_chainweb_evm::{CHAIN_ID_CONTRACT, SHA512_256_PRECOMPILE_ADDRESS};
  use pactbox_evm_wasm::{EvmSimulator, evm_networks_json};
  use serde_json::{Value, json};
  use wasm_bindgen_test::wasm_bindgen_test;

  fn rpc_ok(sim: &mut EvmSimulator, method: &str, params: Value) -> Value {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let resp: Value = serde_json::from_str(&sim.rpc(&req.to_string())).expect("json-rpc response");
    assert!(resp.get("error").is_none(), "{method} failed: {resp}");
    resp["result"].clone()
  }

  #[wasm_bindgen_test]
  fn evm_simulator_runs_prague_rpc_precompile_and_mining_on_wasm32() {
    let meta: Value = serde_json::from_str(&evm_networks_json()).unwrap();
    assert_eq!(meta["networks"].as_array().unwrap().len(), 2);

    let mut sim = EvmSimulator::new("evm-development", 20).expect("init evm-development chain 20");
    assert_eq!(sim.chain_id(), 1789);
    assert_eq!(sim.chainweb_chain_id(), 20);
    assert_eq!(sim.block_number(), 0);

    assert_eq!(rpc_ok(&mut sim, "eth_chainId", json!([])), json!("0x6fd"));
    assert_eq!(rpc_ok(&mut sim, "eth_blockNumber", json!([])), json!("0x0"));

    // Pre-funded devnet account holds 1,000,000 KDA (`0xd3c21bcecceda1000000`).
    assert_eq!(
      rpc_ok(
        &mut sim,
        "eth_getBalance",
        json!(["0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6", "latest"])
      ),
      json!("0xd3c21bcecceda1000000")
    );

    // Chain-id system contract returns Chainweb chain 20 (`0x00000014`).
    assert_eq!(
      rpc_ok(
        &mut sim,
        "eth_call",
        json!([{ "to": format!("{CHAIN_ID_CONTRACT:#x}"), "data": "0x" }, "latest"])
      ),
      json!("0x00000014")
    );

    // Kadena SHA-512/256 precompile at 0x0420 executes on wasm32.
    let precompile_out = rpc_ok(
      &mut sim,
      "eth_call",
      json!([{ "to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"), "data": "0x616263" }, "latest"]),
    );
    assert_eq!(
      precompile_out,
      json!("0x53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23")
    );

    // Mining advances height and reset returns to genesis.
    let hash1 = sim.mine_block().expect("mine block 1");
    assert!(hash1.starts_with("0x") && hash1.len() == 66, "hash: {hash1}");
    assert_eq!(sim.block_number(), 1);
    assert_eq!(rpc_ok(&mut sim, "eth_blockNumber", json!([])), json!("0x1"));

    sim.reset().expect("reset");
    assert_eq!(sim.block_number(), 0);
  }
}
