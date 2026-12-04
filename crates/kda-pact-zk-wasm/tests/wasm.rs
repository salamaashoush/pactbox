#![cfg(target_arch = "wasm32")]
//! Smoke tests of the browser ZK module in Node (`wasm-pack test --node`).

#[cfg(test)]
mod tests {
  use kda_pact_crypto::decode_base64;
  use kda_pact_zk_wasm::{Groth16Prover, compile_kadena_zk};
  use serde_json::Value;
  use wasm_bindgen_test::wasm_bindgen_test;

  const COMMITMENT_SRC: &str = r#"
    (module poseidon-commit GOVERNANCE
      @model [(target "kadena-zk") (zk-system "groth16-bn254")]

      (defcap GOVERNANCE () true)

      (defun compute-commitment:integer (secret:integer amount:integer)
        @model [(zk) (public secret amount)]
        (hash-poseidon secret amount))
    )
  "#;

  #[wasm_bindgen_test]
  fn kadena_zk_compiles_proves_and_verifies_on_wasm32() {
    let compiled = compile_kadena_zk(COMMITMENT_SRC).unwrap();
    assert!(compiled.contains("compute-commitment"), "{compiled}");

    let prover = Groth16Prover::new(COMMITMENT_SRC, "compute-commitment").unwrap();
    let bundle: Value =
      serde_json::from_str(&prover.prove_json(r#"{"secret":"3","amount":"5"}"#, "{}").unwrap()).unwrap();
    let proof = decode_base64(bundle["proof_b64"].as_str().unwrap().as_bytes()).unwrap();
    let public = bundle["public_inputs"].to_string();
    assert_eq!(prover.verify_proof(&proof, &public), Ok(true));
  }
}
