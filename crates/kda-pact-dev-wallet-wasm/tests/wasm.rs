#![cfg(target_arch = "wasm32")]
//! Smoke tests of the standalone dev-wallet wasm adapter in Node (`wasm-pack test --node`).

#[cfg(test)]
mod tests {
  use kda_pact_dev_wallet_wasm::DevWallet;
  use wasm_bindgen::JsValue;
  use wasm_bindgen_test::wasm_bindgen_test;

  #[wasm_bindgen_test]
  fn network_gate_refuses_mainnet_and_allows_testnet_opt_in() {
    let mut wallet = DevWallet::new(JsValue::from_str("development")).unwrap();
    assert!(
      wallet
        .allow_network(JsValue::from_str("mainnet01"), JsValue::TRUE)
        .is_err()
    );
    assert!(
      wallet
        .allow_network(JsValue::from_str("testnet06"), JsValue::TRUE)
        .is_ok()
    );
  }
}
