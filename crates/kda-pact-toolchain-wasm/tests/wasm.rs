#![cfg(target_arch = "wasm32")]
//! Smoke tests of the toolchain wasm adapter in Node (`wasm-pack test --node`).

#[cfg(test)]
mod tests {
  use js_sys::{Array, JSON, Reflect};
  use kda_pact_toolchain_wasm::{DevWallet, LanguageServer, Playground, format, keygen, scaffold};
  use wasm_bindgen::JsValue;
  use wasm_bindgen_test::wasm_bindgen_test;

  fn get(obj: &JsValue, key: &str) -> JsValue {
    Reflect::get(obj, &JsValue::from_str(key)).unwrap()
  }

  #[wasm_bindgen_test]
  fn repl_transcendentals_and_codegen_run_on_wasm32() {
    let mut p = Playground::new().unwrap();
    let math = p
      .eval(JsValue::from_str(
        "[(sqrt 2.0) (exp 1) (ln 10) (^ 2.0 0.5) (log 10 1000)]",
      ))
      .unwrap();
    assert_eq!(get(&math, "ok"), JsValue::TRUE);
    let output = Array::from(&get(&math, "output"));
    let text = get(&output.get(0), "text").as_string().unwrap();
    assert!(text.starts_with("[1.4142135623730951454746218587388284504413604736328125 2.71828182845904509"));
    assert!(text.ends_with(" 3]"));

    let files = Array::from(&scaffold(JsValue::from_str("todos")).unwrap());
    for i in 0..files.length() {
      let f = files.get(i);
      let path = get(&f, "path").as_string().unwrap();
      let contents = get(&f, "contents")
        .as_string()
        .unwrap()
        .replace("chains = \"petersen\"", "chains = 2");
      p.set_file(JsValue::from_str(&path), JsValue::from_str(&contents))
        .unwrap();
    }
    let report = p.deploy(JsValue::from_str("")).unwrap();
    assert_eq!(get(&report, "ok"), JsValue::TRUE);
    let generated = p.codegen(JsValue::UNDEFINED).unwrap();
    assert_eq!(Array::from(&get(&generated, "errors")).length(), 0);
    assert!(
      get(&get(&generated, "files"), "todos.ts")
        .as_string()
        .unwrap()
        .contains("defineModule")
    );
  }

  #[wasm_bindgen_test]
  fn lsp_formatter_keygen_and_wallet_gate_run_on_wasm32() {
    let mut lsp = LanguageServer::new().unwrap();
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#;
    let replies = Array::from(&lsp.handle(JsValue::from_str(init)).unwrap());
    assert_eq!(replies.length(), 1);
    assert!(
      JSON::stringify(&replies.get(0))
        .unwrap()
        .as_string()
        .unwrap()
        .contains("hoverProvider")
    );

    let fmt = format(
      JsValue::from_str("(defun f ()  (+ 1   2))"),
      JsValue::TRUE,
      JsValue::from_f64(80.0),
    )
    .unwrap();
    assert!(get(&fmt, "text").as_string().is_some());

    let keys = keygen().unwrap();
    assert_eq!(get(&keys, "publicKey").as_string().unwrap().len(), 64);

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
