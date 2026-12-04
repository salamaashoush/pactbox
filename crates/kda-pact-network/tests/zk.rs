//! The Groth16 BN254 verifier plugin end to end: a module whose capability
//! pins its verifying key, granted by a command's verifier on
//! `development-zk`, and refused on `development` as Chainweb's
//! development network refuses a plugin it does not have.

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_api::{CommandResult, PactResult, Verifier};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{ChainGraph, ChainId, ChainwebVersion, Network, NetworkConfig, Tx, cap};
  use kda_pact_num::Integer;
  use kda_pact_value::{Field, Object, PactValue};

  const VK: &str = "eOD_q4ZrOph2vQG47MZvy4aTYnf0JVOadY270y4rBxfTnP6R39IgC4PKadyZxvIH_6PYFU5hsvxgs_apVhG7EojOxe39HL_-hDGv6y1YBfzH-Hd0IHMIkomL8hdaUYui9wWpchUVzWQn--UduURiMSTR6_o1lgR13KnMp_NmrSPRl5BSrgqDqy5tuyfUNzzuTAnMilg5EfVWjIpp8NqegJiAH7TBmeIW_0mPjVW1AoC3y9ydcyl7ZxkxHbZno1EMLJxJrk4WpPG_M7lZMnodcLwVsrVLUIvtRzv_pbtxcCIDAAAAaAGFAENtNxu_89SzI6s-2UXErh57FsRSssFp2jkPMqXeS76JTwsM50hnZWZ7KWOMn4Vcdin8Z07ScjVPnjZ8i2W8Ht843-rqAGYQ7_OWmLfEEElcQ5cJ9nXVQfNJw3Ej";
  const PROOF: &str = "Hx5K6l9LY7tPtQyR1oni0DoephnebgKnirPN8aRTdwQ79AF5CbUS6VYMbamOGf07ezUnytQYjzmUSAUMjy_3HIyChSGH1ANlA8DaswRMpXsbsd01kd8LejB-LObHTDyBga3BBRMOUkXOVfW6mmMVxk-VwKpEN6B3yfINUa4kry4";
  const VK_HASH: &str = "8h4epCVx1KYmNg4AkVLkXyF-SHYdcSy4W01SFxSoZNU";

  const C0: ChainId = ChainId(0);

  fn network(id: &str) -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::local(id, ChainGraph::petersen()),
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  fn ok(r: &CommandResult) -> &PactValue {
    match &r.result {
      PactResult::Success(v) => v,
      PactResult::Failure(e) => panic!("command failed: {}", e.to_json()),
    }
  }

  fn err(r: &CommandResult) -> String {
    match &r.result {
      PactResult::Success(v) => panic!("command succeeded: {}", v.to_stable_json()),
      PactResult::Failure(e) => e.message.clone(),
    }
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn ints(values: &[i64]) -> PactValue {
    PactValue::List(values.iter().map(|&i| PactValue::Integer(Integer::from(i))).collect())
  }

  fn paid(code: impl Into<String>) -> Tx {
    let payer = ACCOUNTS[9];
    Tx::exec(code).sender(payer.name).signer(payer.public_key, Vec::new())
  }

  fn deploy(net: &mut Network) {
    let module = format!(
      r#"(namespace 'free)
        (module zk-gate GOVERNANCE
          (defcap GOVERNANCE () true)
          (defconst VK_HASH "{VK_HASH}")
          (defcap PROVEN (vk-hash:string inputs:[integer])
            (enforce (= vk-hash VK_HASH) "unknown verifying key")
            (enforce-verifier "zk_groth16_bn254_v1"))
          (defun claim (inputs:[integer])
            (with-capability (PROVEN VK_HASH inputs) inputs)))"#
    );
    ok(&net.send(C0, &paid(module)).expect("chain 0"));
  }

  fn claim(net: &mut Network, claimed: &[i64], proven: &[i64]) -> CommandResult {
    let proof = PactValue::Object(Arc::new(Object::from_fields([
      (Field("vk".into()), string(VK)),
      (Field("proof".into()), string(PROOF)),
    ])));
    let verifier = Verifier {
      name: "zk_groth16_bn254_v1".to_owned(),
      proof,
      clist: vec![cap("free.zk-gate.PROVEN", vec![string(VK_HASH), ints(proven)]).expect("qualified")],
    };
    let code = format!(
      "(free.zk-gate.claim [{}])",
      claimed.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
    );
    net
      .send(C0, &paid(code).gas_limit(20_000).verifiers(vec![verifier]))
      .expect("chain 0")
  }

  #[test]
  fn development_zk_grants_a_capability_on_a_valid_proof() {
    let mut net = network("development-zk");
    deploy(&mut net);
    assert_eq!(
      ok(&claim(&mut net, &[42, 1337], &[42, 1337])).to_stable_json(),
      r#"[{"int":42},{"int":1337}]"#
    );
    assert_eq!(
      err(&claim(&mut net, &[42, 1338], &[42, 1338])),
      "Groth16 BN254 proof verification failed"
    );
    assert_eq!(
      err(&claim(&mut net, &[7, 7], &[42, 1337])),
      "Verifier zk_groth16_bn254_v1 failed with the message: not in scope"
    );
  }

  #[test]
  fn development_refuses_the_groth16_verifier() {
    let mut net = network("development");
    deploy(&mut net);
    assert_eq!(
      err(&claim(&mut net, &[42, 1337], &[42, 1337])),
      "verifier does not exist: zk_groth16_bn254_v1"
    );
  }

  #[test]
  fn development_zk_is_its_own_network() {
    let dev = network("development");
    let zk = network("development-zk");
    let genesis = |net: &Network| {
      net
        .chain(C0)
        .expect("chain 0")
        .block(0)
        .expect("genesis")
        .header
        .clone()
    };
    let (d, z) = (genesis(&dev), genesis(&zk));
    assert_eq!(d.version(), 0x0000_0002);
    assert_eq!(z.version(), ChainwebVersion::development_zk().code);
    assert_eq!(d.payload_hash(), z.payload_hash());
    assert_ne!(d.hash(), z.hash());
  }
}
