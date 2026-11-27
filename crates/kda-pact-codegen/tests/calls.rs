//! A generated call's arguments reach the function as the values they
//! were: the code a descriptor writes reads each argument from message
//! data, the data is decoded as a chain decodes a command's payload, and
//! the call runs on an in-process network. Each type's encoding is pinned
//! by the value the function returns.

#[cfg(test)]
mod calls {
  use std::collections::BTreeMap;

  use std::sync::Arc;

  use kda_pact_api::{Call, DescribedNamespace, ExecMsg, PactResult, PactRpc, Payload, PublicMeta};
  use kda_pact_codegen::{Options, module};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{ChainId, Network, NetworkConfig, Tx};
  use kda_pact_repl::check::{Disk, analyze};
  use kda_pact_value::{Field, Object, PactValue};

  const ECHO: &str = r"
  (namespace 'free)
  (interface sized
    (defun size:integer ()))
  (module ruler G
    (defcap G () true)
    (implements sized)
    (defun size:integer () 1))
  (module echo G
    (defcap G () true)
    (defschema pair-row a:decimal b:integer)
    (defun e-integer:integer (x:integer) x)
    (defun e-decimal:decimal (x:decimal) x)
    (defun e-string:string (x:string) x)
    (defun e-bool:bool (x:bool) x)
    (defun e-time:time (x:time) x)
    (defun e-guard:guard (x:guard) x)
    (defun e-integers:[integer] (x:[integer]) x)
    (defun e-pair:object{pair-row} (x:object{pair-row}) x)
    (defun e-any-object:object (x:object) x)
    (defun e-sized:module{sized} (x:module{sized}) x)
    (defun e-two:[decimal] (x:decimal y:decimal) [x y]))
  ";

  fn value(json: &str) -> PactValue {
    PactValue::from_stable_json(json).unwrap_or_else(|| panic!("not a value: {json}"))
  }

  /// The message data as a chain reads it from the payload a JavaScript
  /// client writes.
  fn decoded(call: &Call) -> PactValue {
    let data = PactValue::Object(Arc::new(Object::from_fields(
      call
        .data
        .iter()
        .map(|(k, v)| (Field(k.clone()), v.clone()))
        .collect::<Vec<_>>(),
    )));
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: call.code.clone(),
        data,
      }),
      nonce: "n".to_owned(),
      meta: PublicMeta::default(),
      signers: Vec::new(),
      verifiers: None,
      network_id: None,
    };
    match Payload::from_json(payload.to_client_json().unwrap()).unwrap().rpc {
      PactRpc::Exec(e) => e.data,
      PactRpc::Continuation(_) => unreachable!("an exec payload"),
    }
  }

  #[test]
  fn every_type_arrives_as_sent() {
    let mut net = Network::new(NetworkConfig::development()).unwrap();
    let chain = ChainId(0);
    let payer = ACCOUNTS[0];
    let paid = |tx: Tx| tx.sender(payer.name).signer(payer.public_key, Vec::new());
    let deployed = net.send(chain, &paid(Tx::exec(ECHO))).unwrap();
    assert!(
      matches!(deployed.result, PactResult::Success(_)),
      "{:?}",
      deployed.result
    );

    let analysis = analyze("echo.repl", ECHO, &Disk);
    assert!(analysis.diagnostics.is_empty(), "{:?}", analysis.diagnostics);
    let echo = &analysis.modules[2].interface;
    let descriptor = module(echo, DescribedNamespace::Fixed("free".into()), Options::default())
      .unwrap()
      .descriptor;

    let cases: Vec<(&str, Vec<PactValue>, PactValue)> = vec![
      (
        "e-integer",
        vec![value(r#"{"int":"170141183460469231731687303715884105727"}"#)],
        value(r#"{"int":"170141183460469231731687303715884105727"}"#),
      ),
      (
        "e-integer",
        vec![value(r#"{"int":-9223372036854775809}"#)],
        value(r#"{"int":"-9223372036854775809"}"#),
      ),
      ("e-decimal", vec![value("1.0")], value("1.0")),
      (
        "e-decimal",
        vec![value(r#"{"decimal":"0.123456789012345678901234567890"}"#)],
        value(r#"{"decimal":"0.123456789012345678901234567890"}"#),
      ),
      (
        "e-decimal",
        vec![value(r#"{"decimal":"12345678901234567890.5"}"#)],
        value(r#"{"decimal":"12345678901234567890.5"}"#),
      ),
      (
        "e-string",
        vec![PactValue::String("\") (enforce false \"x".into())],
        PactValue::String("\") (enforce false \"x".into()),
      ),
      ("e-bool", vec![PactValue::Bool(false)], PactValue::Bool(false)),
      (
        "e-time",
        vec![value(r#"{"timep":"2024-01-01T00:00:00.123456Z"}"#)],
        value(r#"{"timep":"2024-01-01T00:00:00.123456Z"}"#),
      ),
      (
        "e-guard",
        vec![value(r#"{"keys":["a1"],"pred":"keys-any"}"#)],
        value(r#"{"keys":["a1"],"pred":"keys-any"}"#),
      ),
      (
        "e-guard",
        vec![value(r#"{"keysetref":{"ns":"free","ksn":"admin"}}"#)],
        value(r#"{"keysetref":{"ns":"free","ksn":"admin"}}"#),
      ),
      (
        "e-integers",
        vec![value(r#"[{"int":1},{"int":"1180591620717411303424"}]"#)],
        value(r#"[{"int":1},{"int":"1180591620717411303424"}]"#),
      ),
      (
        "e-pair",
        vec![value(r#"{"a":2.0,"b":{"int":2}}"#)],
        value(r#"{"a":2.0,"b":{"int":2}}"#),
      ),
      (
        "e-any-object",
        vec![value(r#"{"n":{"int":1},"s":"x"}"#)],
        value(r#"{"n":{"int":1},"s":"x"}"#),
      ),
      (
        "e-sized",
        vec![value(
          r#"{"refSpec":[{"namespace":"free","name":"sized"}],"refName":{"namespace":"free","name":"ruler"}}"#,
        )],
        value(r#"{"refSpec":[{"namespace":"free","name":"sized"}],"refName":{"namespace":"free","name":"ruler"}}"#),
      ),
      ("e-two", vec![value("1.5"), value("2.0")], value("[1.5,2.0]")),
    ];
    for (function, args, expected) in cases {
      let call = descriptor.call(function, &args, &BTreeMap::new(), None).unwrap();
      let reads: Vec<String> = (0..args.len()).map(|i| format!("(read-msg \"a{i}\")")).collect();
      assert_eq!(call.code, format!("(free.echo.{function} {})", reads.join(" ")));
      let data = decoded(&call);
      let sent = data.to_stable_json();
      let result = net.send(chain, &paid(Tx::exec(call.code.clone()).data(data))).unwrap();
      match &result.result {
        PactResult::Success(v) => assert_eq!(
          v.to_stable_json(),
          expected.to_stable_json(),
          "{function}: {} with {sent}",
          call.code,
        ),
        PactResult::Failure(e) => panic!("{function}: {} with {sent}: {}", call.code, e.message),
      }
    }
  }
}
