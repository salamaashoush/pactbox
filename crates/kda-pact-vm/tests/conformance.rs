//! Programs run through `Machine::exec` and compared with what the
//! reference's chain evaluator returned for them: each `*.expected.jsonl`
//! was recorded from pact 5.4.1's server (`pact -s`, `/api/v1/local`), one
//! line per program with its command hash, message data and result.

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;
  use std::path::PathBuf;
  use std::sync::Arc;

  use kda_pact_db::{ExecutionMode, MemoryDb, WriteSemantics};
  use kda_pact_ir::Locations;
  use kda_pact_num::{Decimal, Integer};
  use kda_pact_value::DefPactId;
  use kda_pact_value::{Field, Hash, Object, PactValue, QualifiedName};
  use kda_pact_vm::state::{DefPactStep, QualCap};
  use kda_pact_vm::{CodeSizes, Machine, TxEnv};
  use serde_json::{Value as Json, json};

  /// Message data as the reference decodes it: numbers become decimals.
  fn data(j: &Json) -> PactValue {
    match j {
      Json::Null => PactValue::Unit,
      Json::Bool(b) => PactValue::Bool(*b),
      Json::Number(n) => PactValue::Decimal(Decimal::parse(&n.to_string()).expect("number")),
      Json::String(s) => PactValue::String(s.as_str().into()),
      Json::Array(a) => PactValue::List(a.iter().map(data).collect()),
      Json::Object(o) if o.len() == 1 && o.contains_key("int") => {
        PactValue::Integer(Integer::parse(&o["int"].to_string()).expect("int"))
      },
      Json::Object(o) => PactValue::Object(Arc::new(Object::from_fields(
        o.iter().map(|(k, v)| (Field(k.as_str().into()), data(v))),
      ))),
    }
  }

  fn event_json(e: &kda_pact_vm::state::PactEvent) -> Json {
    let params: Vec<Json> = e
      .args
      .iter()
      .map(|a| serde_json::from_str(&a.to_stable_json()).expect("json"))
      .collect();
    json!({
      "params": params,
      "name": &*e.name,
      "module": {"namespace": e.module.namespace.as_ref().map(|n| n.0.to_string()), "name": &*e.module.name},
      "moduleHash": kda_pact_crypto::encode_base64url(&e.module_hash.0.0),
    })
  }

  fn run_case(line: &str) -> (String, Json, Json) {
    let mut m = Machine::new(
      Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
      TxEnv::new(Hash(Vec::new().into())),
    );
    run_on(&mut m, line, ExecutionMode::Local)
  }

  /// Runs a recorded case as the reference ran it: its command hash,
  /// message data, signers, and code or continuation.
  fn execute(m: &mut Machine, case: &Json, mode: ExecutionMode) -> kda_pact_vm::TxResult {
    let hash = kda_pact_crypto::decode_base64url(case["hash"].as_str().expect("hash").as_bytes()).expect("hash");
    let mut env = TxEnv::new(Hash(hash.into()));
    env.data = data(&case["data"]);
    for s in case["signers"].as_array().into_iter().flatten() {
      let caps = s["caps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| QualCap {
          name: QualifiedName::parse(c["name"].as_str().expect("name")).expect("cap name"),
          args: c["args"].as_array().into_iter().flatten().map(data).collect(),
        })
        .collect();
      env.signers.insert(s["pubKey"].as_str().expect("key").into(), caps);
    }
    env.mode = mode;
    m.set_tx_env(env);
    match case.get("cont") {
      Some(c) => {
        let step = DefPactStep {
          step: c["step"].as_i64().expect("step"),
          rollback: c["rollback"].as_bool().expect("rollback"),
          id: DefPactId(c["pactId"].as_str().expect("id").into()),
          resume: None,
        };
        m.continue_pact(step, None)
      },
      None => m.exec(case["code"].as_str().unwrap_or_default()),
    }
  }

  fn run_on(m: &mut Machine, line: &str, mode: ExecutionMode) -> (String, Json, Json) {
    let case: Json = serde_json::from_str(line).expect("case");
    let code = case["code"].as_str().unwrap_or_default().to_owned();
    let got = outcome(&execute(m, &case, mode));
    let expected = json!({"result": case["result"], "events": case["events"]});
    (code, expected, got)
  }

  /// The result and events a command result reports.
  fn outcome(r: &kda_pact_vm::TxResult) -> Json {
    let result = match &r.result {
      Ok(vs) => {
        let v = vs
          .last()
          .map_or(PactValue::Unit, kda_pact_vm::CompileValue::to_pact_value);
        json!({"status": "success", "data": serde_json::from_str::<Json>(&v.to_stable_json()).expect("json")})
      },
      Err(e) => json!({"status": "failure", "error": {
        "callStack": [], "type": e.on_chain_type(), "message": e.on_chain_message(), "info": e.on_chain_info()}}),
    };
    let events = if r.events.is_empty() || r.result.is_err() {
      Json::Null
    } else {
      Json::Array(r.events.iter().map(event_json).collect())
    };
    json!({"result": result, "events": events})
  }

  fn check(file: &str, known: &BTreeSet<&str>) {
    let text = std::fs::read_to_string(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"))).expect("data");
    let mut failures = Vec::new();
    for line in text.lines() {
      let (code, expected, got) = run_case(line);
      if std::env::var("SHOW").is_ok() {
        println!("{code}\n  exp {expected}\n  got {got}");
      }
      if expected != got && !known.contains(code.as_str()) {
        failures.push(format!("{code}\n  expected {expected}\n  got      {got}"));
      }
    }
    assert!(
      failures.is_empty(),
      "{} mismatches:\n{}",
      failures.len(),
      failures.join("\n")
    );
  }

  #[test]
  fn basics() {
    check("basics.expected.jsonl", &BTreeSet::new());
  }

  #[test]
  fn modules() {
    check("modules.expected.jsonl", &BTreeSet::new());
  }

  #[test]
  fn signatures() {
    check("sigs.expected.jsonl", &BTreeSet::new());
  }

  /// Multi-transaction scenarios recorded through `/send`: each scenario's
  /// transactions share one database.
  #[test]
  fn defpacts() {
    let text = std::fs::read_to_string(format!(
      "{}/tests/data/defpacts.expected.jsonl",
      env!("CARGO_MANIFEST_DIR")
    ))
    .expect("data");
    let mut failures = Vec::new();
    let mut current = None;
    let mut m = Machine::new(
      Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
      TxEnv::new(Hash(Vec::new().into())),
    );
    for line in text.lines() {
      let case: Json = serde_json::from_str(line).expect("case");
      if current != Some(case["scenario"].as_u64()) {
        current = Some(case["scenario"].as_u64());
        m = Machine::new(
          Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
          TxEnv::new(Hash(Vec::new().into())),
        );
      }
      let (code, expected, got) = run_on(&mut m, line, ExecutionMode::Transactional);
      if expected != got {
        failures.push(format!(
          "{code} {}\n  expected {expected}\n  got      {got}",
          case["cont"]
        ));
      }
    }
    assert!(
      failures.is_empty(),
      "{} mismatches:\n{}",
      failures.len(),
      failures.join("\n")
    );
  }

  /// Transactions through `/local` or `/send` against one database, as
  /// recorded with their `mode`: the result, events, log hash and
  /// transaction id.
  fn check_against(file: &str, db: Box<dyn kda_pact_db::PactDb>) -> Vec<String> {
    let text = std::fs::read_to_string(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"))).expect("data");
    let mut m = Machine::new(db, TxEnv::new(Hash(Vec::new().into())));
    let mut failures = Vec::new();
    for line in text.lines() {
      let case: Json = serde_json::from_str(line).expect("case");
      let mode = if case["mode"] == "local" {
        ExecutionMode::Local
      } else {
        ExecutionMode::Transactional
      };
      let r = execute(&mut m, &case, mode);
      let mut got = outcome(&r);
      got["logs"] = json!(r.logs_hash().map(kda_pact_crypto::PactHash::to_text));
      got["txId"] = json!(r.tx_id.map(|t| t.0));
      let expected =
        json!({"result": case["result"], "events": case["events"], "logs": case["logs"], "txId": case["txId"]});
      if got != expected {
        failures.push(format!(
          "{} {}\n  expected {expected}\n  got      {got}",
          case["mode"], case["code"]
        ));
      }
    }
    failures
  }

  /// Each transaction of a scenario through `/local`, then again through
  /// `/send`, on the in-memory and the SQLite backend.
  #[test]
  fn logs() {
    let mut failures = check_against(
      "logs.expected.jsonl",
      Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
    );
    failures.extend(check_against(
      "logs.expected.jsonl",
      Box::new(kda_pact_db_sqlite::SqliteDb::open_in_memory(Locations::Line).expect("sqlite")),
    ));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
  }

  /// Modules Pact 4 stored, in `legacy.sqlite`: pact 5's legacy
  /// serialisation fixtures (coin and its interfaces, a keccak hasher,
  /// marmalade's ledger and policy manager), and an interface and two
  /// modules pact 4.13.1's server stored (`iface`, `impl`, `legacy4`, the
  /// last covering Pact 4's special forms, bindings, eta-expanded operators
  /// and entity steps), with a row of each user table in Pact 4's format.
  /// The cases were recorded from pact 5.4.1's server over that database;
  /// the `all*` deploys reference every member, so their log hashes pin
  /// each translated definition's stored bytes.
  #[test]
  fn legacy_modules() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("kda-pact-vm-legacy.sqlite");
    std::fs::copy(
      format!("{}/tests/data/legacy.sqlite", env!("CARGO_MANIFEST_DIR")),
      &path,
    )
    .expect("fixture");
    let db = kda_pact_db_sqlite::SqliteDb::open(&path, kda_pact_db_sqlite::Pragmas::Unchanged, Locations::Line)
      .expect("sqlite");
    let failures = check_against("legacy.expected.jsonl", Box::new(db));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
  }

  /// Table-model gas, recorded in milligas from pact 5.4.1's REPL with
  /// `(env-gasmodel "table")`: the REPL meters with the same model and charge
  /// points as the chain evaluator.
  #[test]
  fn gas() {
    check_gas("gas.expected.jsonl", CodeSizes::Chain);
  }

  /// Module installation, priced with the REPL's sizes for locations and
  /// natives.
  #[test]
  fn deploy_gas() {
    check_gas("gas_deploy.expected.jsonl", CodeSizes::Repl);
  }

  fn check_gas(file: &str, sizes: CodeSizes) {
    let text = std::fs::read_to_string(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"))).expect("data");
    let mut failures = Vec::new();
    for line in text.lines() {
      let case: Json = serde_json::from_str(line).expect("case");
      let mut env = TxEnv::new(Hash(kda_pact_crypto::blake2b_256(b"").to_vec().into()));
      env.data = data(&json!({"a": 1, "ks": ["k1"]}));
      let mut m = Machine::new(
        Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
        env.clone(),
      );
      let setup = case["setup"].as_str().expect("setup");
      if !setup.is_empty() {
        m.run_program(setup).expect("setup");
      }
      env.gas_model = kda_pact_vm::GasModel::Table;
      env.code_sizes = sizes;
      env.gas_limit = Some(100_000_000_000_000);
      m.set_tx_env(env);
      m.set_gas_used(0);
      let code = case["code"].as_str().expect("code");
      let got = match m.run_program(code) {
        Ok(_) => json!(m.gas_used()),
        Err(e) => json!(e.on_chain_message()),
      };
      // The REPL's evaluator charges each `enforce-one` condition; the chain's
      // charges once.
      let known = ["(enforce-one \"m\" [false true])"];
      if got != case["milligas"] && !known.contains(&code) {
        failures.push(format!("{code}\n  expected {}\n  got      {got}", case["milligas"]));
      }
    }
    assert!(
      failures.is_empty(),
      "{} mismatches:\n{}",
      failures.len(),
      failures.join("\n")
    );
  }

  /// The REPL's gas log, recorded from pact 5.4.1 with `env-gaslog` under
  /// the table model: each charge's `GasArgs`, location and milligas. The
  /// REPL-only lines of the recorded script are blanked, so positions agree.
  #[test]
  fn gas_log() {
    const DATA: &str = r#"(env-data {"a": 1, "ks": ["k1"]})"#;
    const GAS: &str = r#"(env-gasmodel "table")(env-gaslimit 100000000000)(env-gaslog)"#;
    const TRAILER: &str = "(map (print) (env-gaslog))";
    let blank = |t: &str| t.chars().map(|c| if c == '\n' { c } else { ' ' }).collect::<String>();
    let text = std::fs::read_to_string(format!(
      "{}/tests/data/gas_log.expected.jsonl",
      env!("CARGO_MANIFEST_DIR")
    ))
    .expect("data");
    let mut failures = Vec::new();
    for line in text.lines() {
      let case: Json = serde_json::from_str(line).expect("case");
      let (setup, code) = (
        case["setup"].as_str().expect("setup"),
        case["code"].as_str().expect("code"),
      );
      let setup_only = [blank(DATA), setup.to_owned(), blank(GAS), blank(code), blank(TRAILER)].join("\n");
      let code_only = [blank(DATA), blank(setup), blank(GAS), code.to_owned(), blank(TRAILER)].join("\n");
      let mut env = TxEnv::new(Hash(kda_pact_crypto::blake2b_256(b"").to_vec().into()));
      env.data = data(&json!({"a": 1, "ks": ["k1"]}));
      env.code_sizes = CodeSizes::Repl;
      let mut m = Machine::new(
        Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
        env.clone(),
      );
      m.run_program(&setup_only).expect("setup");
      env.gas_model = kda_pact_vm::GasModel::Table;
      env.gas_limit = Some(100_000_000_000_000);
      m.set_tx_env(env);
      m.set_gas_used(0);
      m.enable_gas_log();
      let expected_error = case["error"]
        .as_str()
        .and_then(|e| e.split_once(": "))
        .map(|(_, msg)| msg);
      match (m.run_program(&code_only), expected_error) {
        (Ok(_), None) => {},
        (Err(e), Some(msg)) if e.to_string() == msg => continue,
        (r, _) => {
          failures.push(format!(
            "{code}\n  got {:?}, expected error {expected_error:?}",
            r.map(|_| ()).map_err(|e| e.to_string())
          ));
          continue;
        },
      }
      let got: Vec<Json> = m
        .take_gas_log()
        .expect("log")
        .into_iter()
        .map(|e| {
          let (start, end) = (e.span.start, e.span.end);
          json!([e.args, start.line, start.col, end.line, end.col, e.milligas])
        })
        .collect();
      let expected = case["log"].as_array().expect("log");
      // The REPL's evaluator charges each `enforce-one` condition after
      // evaluating it; the chain's charges once, up front.
      if got != *expected && code != r#"(enforce-one "m" [(= 1 2) true])"# {
        let diff: Vec<String> = expected
          .iter()
          .zip(got.iter().chain(std::iter::repeat(&Json::Null)))
          .filter(|(x, y)| x != y)
          .take(3)
          .map(|(x, y)| format!("    expected {x}\n    got      {y}"))
          .collect();
        failures.push(format!(
          "{code}\n  {} vs {} entries\n{}",
          expected.len(),
          got.len(),
          diff.join("\n")
        ));
      }
    }
    assert!(
      failures.is_empty(),
      "{} mismatches:\n{}",
      failures.len(),
      failures.join("\n")
    );
  }

  #[test]
  fn more() {
    // The server's SQLite backend reads module sources with the modules
    // query and so reports empty code; Chainweb and the in-memory database
    // return the stored source, as this evaluator does.
    let known = BTreeSet::from(["(module m g (defcap g () true))\n(describe-module \"m\")"]);
    check("more.expected.jsonl", &known);
  }

  #[test]
  fn hyperlane() {
    check("hyperlane.expected.jsonl", &BTreeSet::new());
  }

  #[test]
  fn crypto() {
    check("crypto.expected.jsonl", &BTreeSet::new());
  }

  /// Error text as the REPL prints it, recorded from pact 5.4.1's REPL.
  #[test]
  fn repl_error_text() {
    let text = std::fs::read_to_string(format!(
      "{}/tests/data/repl_errors.expected.jsonl",
      env!("CARGO_MANIFEST_DIR")
    ))
    .expect("data");
    let mut failures = Vec::new();
    for line in text.lines() {
      let case: Json = serde_json::from_str(line).expect("case");
      let mut env = TxEnv::new(Hash(kda_pact_crypto::blake2b_256(b"").to_vec().into()));
      env.data = data(&json!({"ks": ["k1"], "a": 1}));
      let mut m = Machine::new(Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)), env);
      let code = case["code"].as_str().expect("code");
      let got = match m.run_program(code) {
        Ok(_) => "no error".to_owned(),
        Err(e) => e.to_string(),
      };
      if got != case["repl"].as_str().expect("repl") {
        failures.push(format!("{code}\n  expected {}\n  got      {got}", case["repl"]));
      }
    }
    assert!(
      failures.is_empty(),
      "{} mismatches:\n{}",
      failures.len(),
      failures.join("\n")
    );
  }
}
