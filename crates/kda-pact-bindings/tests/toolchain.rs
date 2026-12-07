#![cfg(feature = "toolchain")]
//! The toolchain surface in `kda-pact-bindings`, tested directly in Rust
//! before either JS engine wraps it.

#[cfg(test)]
mod tests {
  use kda_pact_bindings::Js;
  use kda_pact_bindings::runtime::{quicksign_request, quicksign_response};
  use kda_pact_bindings::toolchain::{
    LanguageServer, Playground, format, keygen, list_tests, networks, outline, scaffold, sum_decimals,
  };
  use kda_pact_bindings::wallet::{DevWallet, key_record, seal_with};
  use serde_json::{Value, json};

  const MODULE: &str = r"
(module counter GOV
  (defcap GOV () true)
  (defschema row count:integer)
  (deftable counts:{row})
  (defun bump:integer (key:string)
    (with-default-read counts key { 'count: 0 } { 'count := c }
      (write counts key { 'count: (+ c 1) })
      (+ c 1)))
)
(create-table counts)
";

  const SCRIPT: &str = r#"
(begin-tx)
(load "counter.pact")
(commit-tx)
(begin-tx)
(expect "first bump" 1 (counter.bump "a"))
(expect "second bump" 2 (counter.bump "a"))
(expect-failure "a key must be a string" (counter.bump 1))
(commit-tx)
"#;

  fn js_to_json(value: &Js) -> Value {
    match value {
      Js::Undefined | Js::Null => Value::Null,
      Js::Bool(b) => Value::Bool(*b),
      Js::Number(n) => n.to_string().parse::<u64>().map_or_else(
        |_| serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        Value::from,
      ),
      Js::BigInt(i) => Value::String(i.to_string()),
      Js::String(s) => Value::String(s.clone()),
      Js::Array(items) => Value::Array(items.iter().map(js_to_json).collect()),
      Js::Object(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), js_to_json(v))).collect()),
    }
  }

  fn json_to_js(value: &Value) -> Js {
    match value {
      Value::Null => Js::Null,
      Value::Bool(b) => Js::Bool(*b),
      Value::Number(n) => n
        .as_u64()
        .map(Js::count)
        .or_else(|| n.as_f64().map(Js::Number))
        .unwrap_or(Js::Null),
      Value::String(s) => Js::String(s.clone()),
      Value::Array(items) => Js::Array(items.iter().map(json_to_js).collect()),
      Value::Object(fields) => Js::Object(fields.iter().map(|(k, v)| (k.clone(), json_to_js(v))).collect()),
    }
  }

  fn s(text: &str) -> Js {
    Js::string(text)
  }

  fn n(v: u64) -> Js {
    Js::count(v)
  }

  fn project() -> Playground {
    let mut p = Playground::new();
    let files = js_to_json(&scaffold(&s("todos")).unwrap());
    for file in files.as_array().into_iter().flatten() {
      p.set_file(
        &s(file["path"].as_str().unwrap_or_default()),
        &s(&file["contents"]
          .as_str()
          .unwrap_or_default()
          .replace("chains = \"petersen\"", "chains = 2")),
      )
      .unwrap();
    }
    p
  }

  fn dev_wallet(p: &mut Playground) -> DevWallet {
    let mut wallet = DevWallet::new(&s("development")).unwrap();
    let accounts = p.dev_accounts().unwrap().get("accounts").clone();
    assert!(matches!(wallet.hold_dev_accounts(&accounts).unwrap(), Js::Array(_)));
    wallet
  }

  /// The KIP-15 request a wallet answers for `commands`, as text.
  fn quicksign_of(commands: &Js) -> String {
    js_to_json(&quicksign_request(commands, &s("kip15")).unwrap()).to_string()
  }

  /// `commands` as `wallet` signs them, every one approved.
  fn signed_by(wallet: &mut DevWallet, commands: &Js) -> Js {
    let request = s(&quicksign_of(commands));
    let count = js_to_json(commands).as_array().unwrap().len();
    let response = wallet.sign(&request, &Js::Array(vec![Js::Bool(true); count])).unwrap();
    let outcomes = js_to_json(&quicksign_response(commands, &response).unwrap());
    Js::Array(
      outcomes
        .as_array()
        .unwrap()
        .iter()
        .map(|o| json_to_js(&o["command"]))
        .collect(),
    )
  }

  fn send_through_wallet(p: &mut Playground, request: &Value) -> Value {
    let built = p.call(&json_to_js(request)).unwrap();
    let command = built.get("command").clone();
    let mut wallet = dev_wallet(p);
    let Js::Array(signed) = signed_by(&mut wallet, &Js::Array(vec![command.clone()])) else {
      unreachable!()
    };
    js_to_json(&p.submit(&command, &signed[0]).unwrap())
  }

  #[test]
  fn runs_a_script_and_unit_and_evaluates() {
    let mut p = Playground::new();
    p.set_file(&s("counter.pact"), &s(MODULE)).unwrap();
    p.set_file(&s("main.repl"), &s(SCRIPT)).unwrap();
    let run = js_to_json(&p.run_script(&s("main.repl")).unwrap());
    assert_eq!(run["ok"], true, "{run}");
    assert_eq!(run["tests"].as_array().unwrap().len(), 3);
    assert_eq!(run["tests"][0]["name"], "first bump");

    let unit = js_to_json(&p.run_unit(&s("main.repl"), &n(6)).unwrap());
    assert_eq!(unit["ok"], true, "{unit}");
    assert_eq!(unit["tests"].as_array().unwrap().len(), 1);
    assert_eq!(unit["tests"][0]["name"], "second bump");

    let outside = js_to_json(&p.run_unit(&s("main.repl"), &n(0)).unwrap());
    assert_eq!(outside["ok"], false, "{outside}");

    let eval = js_to_json(&p.eval(&s("(counter.bump \"a\")")).unwrap());
    assert_eq!(eval["ok"], true, "{eval}");
    assert_eq!(eval["output"].as_array().unwrap().last().unwrap()["text"], "3");

    let math = js_to_json(
      &p.eval(&s("[(sqrt 2.0) (exp 1) (ln 10) (^ 2.0 0.5) (log 10 1000)]"))
        .unwrap(),
    );
    let out = math["output"][0]["text"].as_str().unwrap();
    assert!(out.starts_with("[1.4142135623730951454746218587388284504413604736328125 2.71828182845904509"));
    assert!(out.ends_with(" 3]"), "{out}");
  }

  #[test]
  fn checks_formats_lists_tests_and_generates_keys() {
    let mut p = Playground::new();
    let diags = js_to_json(
      &p.check(
        &s("bad.pact"),
        &s("(module m G (defcap G () true) (defun f:integer () \"doc\" \"s\"))"),
      )
      .unwrap(),
    );
    assert!(diags.as_array().unwrap().iter().any(|x| x["kind"] == "type"), "{diags}");

    let formatted = js_to_json(&format(&s("(defun f ()  (+ 1   2))"), &Js::Bool(true), &n(80)).unwrap());
    let text = formatted["text"].as_str().unwrap();
    assert_eq!(
      js_to_json(&format(&s(text), &Js::Bool(true), &n(80)).unwrap())["text"],
      text
    );
    let bad_fmt = js_to_json(&format(&s("(defun"), &Js::Bool(true), &n(80)).unwrap());
    assert!(bad_fmt["error"].is_string());

    let units = js_to_json(&list_tests(&s("main.repl"), &s(SCRIPT)).unwrap());
    assert_ne!(units.as_array().unwrap().len(), 0);

    let k = js_to_json(&keygen(&Js::Undefined).unwrap());
    assert_eq!(k["publicKey"].as_str().map(str::len), Some(64), "{k}");
    assert_eq!(k["secretKey"].as_str().map(str::len), Some(64), "{k}");
    assert_eq!(k["scheme"], "ED25519", "{k}");
    let pq = js_to_json(&keygen(&s("SLH-DSA-SHA2-128s")).unwrap());
    assert_eq!(pq["publicKey"].as_str().map(str::len), Some(64), "{pq}");
    assert_eq!(pq["secretKey"].as_str().map(str::len), Some(128), "{pq}");
    assert_eq!(pq["scheme"], "SLH-DSA-SHA2-128s", "{pq}");
    assert_eq!(
      pq["account"],
      format!("q:{}", pq["publicKey"].as_str().unwrap()),
      "{pq}"
    );

    let mods = js_to_json(
      &outline(&s(
        "(namespace \"free\")\n(module token GOV\n  (defcap GOV () true)\n)\n",
      ))
      .unwrap(),
    );
    assert_eq!(mods[0]["name"], "free.token", "{mods}");
    assert_eq!(mods[0]["defs"][0]["name"], "GOV", "{mods}");
  }

  #[test]
  fn serves_the_language_server_over_messages() {
    let mut server = LanguageServer::new();
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } });
    let out = js_to_json(&server.handle(&s(&init.to_string())));
    assert_eq!(out[0]["result"]["capabilities"]["hoverProvider"], true, "{out}");
    server.handle(&json_to_js(
      &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    ));
    let uri = "file:///playground/counter.pact";
    server.handle(&json_to_js(&json!({
      "jsonrpc": "2.0", "method": "textDocument/didOpen",
      "params": { "textDocument": { "uri": uri, "languageId": "pact", "version": 1, "text": MODULE } },
    })));
    let published = js_to_json(&server.idle());
    assert!(
      published
        .as_array()
        .is_some_and(|m| m.iter().any(|m| m["method"] == "textDocument/publishDiagnostics")),
      "{published}"
    );
    let hover = json!({
      "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
      "params": { "textDocument": { "uri": uri }, "position": { "line": 6, "character": 6 } },
    });
    let out = js_to_json(&server.handle(&json_to_js(&hover)));
    assert_eq!(out[0]["id"], 2, "{out}");
    assert!(out[0]["result"]["contents"].is_object(), "{out}");
  }

  #[test]
  fn deploy_plan_modules_surface_rows_and_codegen() {
    let mut p = project();
    assert!(scaffold(&s("1todos")).is_err());

    let setup = js_to_json(&p.deploy_setup().unwrap());
    let local = setup["networks"]
      .as_array()
      .unwrap()
      .iter()
      .find(|n| n["kind"] == "local")
      .unwrap();
    assert_eq!(local["usable"], true, "{setup}");

    let planned = js_to_json(&p.plan(&s("")).unwrap());
    assert!(
      planned["outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|o| { ["planned", "deferred", "skipped"].contains(&o["status"].as_str().unwrap()) })
    );
    assert_eq!(p.describe(&n(0), &s("todos.todos")).unwrap(), Js::Null);

    let deployed = js_to_json(&p.deploy(&s("")).unwrap());
    assert_eq!(deployed["ok"], true, "{deployed}");
    let desc = js_to_json(&p.describe(&n(0), &s("todos.todos")).unwrap());
    assert!(desc["hash"].is_string(), "{desc}");

    let mods = js_to_json(&p.modules(&n(0)).unwrap());
    let names: Vec<&str> = mods["modules"]
      .as_array()
      .unwrap()
      .iter()
      .filter_map(Value::as_str)
      .collect();
    assert!(names.contains(&"coin") && names.contains(&"todos.todos"), "{mods}");

    let surface = js_to_json(&p.surface(&n(0), &s("coin")).unwrap());
    assert_eq!(surface["checked"], true, "{surface}");
    assert_eq!(surface["governance"]["capability"], "coin.GOVERNANCE", "{surface}");

    let page = js_to_json(&p.rows(&n(0), &s("coin"), &s("coin-table"), &n(1), &n(2)).unwrap());
    assert!(page["total"].as_u64().unwrap() >= 10, "{page}");
    assert_eq!(page["rows"].as_array().unwrap().len(), 2, "{page}");

    let generated = js_to_json(&p.codegen(&Js::Undefined).unwrap());
    assert_eq!(generated["errors"], json!([]), "{generated}");
    assert!(
      generated["files"]["todos.ts"]
        .as_str()
        .unwrap()
        .contains("@pact-toolbox/wasm")
    );
    assert!(
      generated["files"]["index.ts"]
        .as_str()
        .unwrap()
        .contains("export { todos }")
    );

    let node_gen = js_to_json(&p.codegen(&json_to_js(&json!({ "runtime": "node" }))).unwrap());
    assert!(
      node_gen["files"]["todos.ts"]
        .as_str()
        .unwrap()
        .contains("@pact-toolbox/node")
    );

    p.reset_network();
    assert_eq!(p.describe(&n(0), &s("todos.todos")).unwrap(), Js::Null);
  }

  /// The browser's clock as a test lease reads it: 2026-12-01.
  const NOW_MS: u64 = 1_796_083_200_000;

  fn describe_on_test_network(p: &mut Playground, worker: &str, module: &str) -> Value {
    let tx = kda_pact_network::Tx::exec(format!("(describe-module \"{module}\")")).sender("sender00");
    let payload = tx.payload("development", kda_pact_network::ChainId(0), 0, "local");
    let answer = js_to_json(
      &p.test_request(
        &s(worker),
        &s("POST"),
        &s("/chainweb/0.0/development/chain/0/pact/api/v1/local?signatureVerification=false"),
        &s(&tx.command(&payload).to_json()),
        &n(NOW_MS),
      )
      .unwrap(),
    );
    assert_eq!(answer["status"], 200, "{answer}");
    serde_json::from_str(answer["body"].as_str().unwrap()).unwrap()
  }

  fn dev_route(p: &mut Playground, worker: &str, path: &str, body: &str) -> Value {
    js_to_json(
      &p.test_request(&s(worker), &s("POST"), &s(path), &s(body), &n(NOW_MS))
        .unwrap(),
    )
  }

  #[test]
  fn tests_lease_forks_of_the_deployed_project_apart_from_the_node() {
    let mut p = project();
    let lease = js_to_json(&p.test_lease(&s("1"), &n(NOW_MS)).unwrap());
    assert_eq!(lease["networkId"], "development");
    assert_eq!(lease["chains"], json!([0, 1]));
    assert_eq!(
      lease["capabilities"],
      json!({ "snapshot": true, "time": true, "mine": true })
    );
    assert_eq!(lease["generation"], 1);
    let time = dev_route(&mut p, "1", "/dev/time", r#"{"advance":60}"#);
    let time: Value = serde_json::from_str(time["body"].as_str().unwrap()).unwrap();
    assert!(
      time["time"].as_i64().unwrap() >= i64::try_from(NOW_MS).unwrap() * 1000 + 60_000_000,
      "a test network keeps the browser's time: {time}"
    );
    let deployed = describe_on_test_network(&mut p, "1", "todos.todos");
    assert_eq!(deployed["result"]["status"], "success", "{deployed}");
    assert_eq!(
      p.describe(&n(0), &s("todos.todos")).unwrap(),
      Js::Null,
      "the playground's own node never sees the tests' deploy"
    );

    let snap = dev_route(&mut p, "1", "/dev/snapshot", "{}");
    let id: Value = serde_json::from_str(snap["body"].as_str().unwrap()).unwrap();
    assert_eq!(dev_route(&mut p, "1", "/make-blocks", r#"{"0":2}"#)["status"], 200);
    let reverted = dev_route(&mut p, "1", "/dev/revert", &id.to_string());
    assert_eq!(reverted["status"], 200, "{reverted}");
    assert!(
      p.test_request(&s("2"), &s("POST"), &s("/dev/snapshot"), &s("{}"), &n(NOW_MS))
        .is_err(),
      "a worker leases before it sends"
    );

    let again = js_to_json(&p.test_lease(&s("1"), &n(NOW_MS)).unwrap());
    assert_eq!(again["baseSnapshot"], lease["baseSnapshot"]);
    assert_eq!(again["generation"], 1);

    let scaffolded = js_to_json(&scaffold(&s("todos")).unwrap());
    let contract = scaffolded
      .as_array()
      .unwrap()
      .iter()
      .find(|f| f["path"] == "pact/todos.pact")
      .unwrap();
    let edited = format!("{}\n;; edited\n", contract["contents"].as_str().unwrap());
    p.set_file(&s(contract["path"].as_str().unwrap()), &s(&edited)).unwrap();
    let rebased = js_to_json(&p.test_lease(&s("1"), &n(NOW_MS)).unwrap());
    assert_eq!(rebased["generation"], 2, "a contract change deploys a new base");
  }

  #[test]
  fn a_post_quantum_network_takes_a_dev_wallet_slh_dsa_signature() {
    let mut p = Playground::new();
    p.set_post_quantum(&Js::Bool(true)).unwrap();
    assert_eq!(p.post_quantum(), Js::Bool(true));
    let mut wallet = dev_wallet(&mut p);
    let cheap = kda_pact_crypto::KdfParams {
      memory_kib: 64,
      passes: 1,
      lanes: 1,
    };
    let scheme = Some(kda_pact_api::Scheme::SlhDsa(kda_pact_crypto::SlhDsa::Sha128s));
    let record = seal_with("pq", "", scheme, "pass", cheap).unwrap();
    let info = js_to_json(&wallet.unlock(&s(&record), &s("pass")).unwrap());
    assert_eq!(info["scheme"], "SLH-DSA-SHA2-128s", "{info}");
    let (account, key) = (
      info["account"].as_str().unwrap().to_owned(),
      info["keysetKey"].as_str().unwrap().to_owned(),
    );
    assert!(account.starts_with("q:"), "{account}");
    let funded = js_to_json(&p.fund(&n(0), &s(&account), &s(""), &s("20.0")).unwrap());
    assert_eq!(funded["result"]["result"]["status"], "success", "{funded}");

    let request = json!({
      "chain": 0, "module": "coin", "function": "transfer", "mode": "build",
      "args": [account, "sender00", "1"],
      "sender": account, "gasLimit": 3000,
      "signers": [{
        "public": key,
        "caps": [
          { "name": "coin.GAS", "args": [] },
          { "name": "coin.TRANSFER", "args": [account, "sender00", "1"] },
        ],
      }],
    });
    let built = p.call(&json_to_js(&request)).unwrap();
    let command = built.get("command").clone();
    let Js::Array(signed) = signed_by(&mut wallet, &Js::Array(vec![command.clone()])) else {
      unreachable!()
    };
    let sent = js_to_json(&p.submit(&command, &signed[0]).unwrap());
    assert_eq!(sent["result"]["result"]["status"], "success", "{sent}");

    // The chain state replays the SLH-DSA-signed transfer on a reload.
    let balance = |p: &mut Playground| {
      js_to_json(
        &p.call(&json_to_js(&json!({
          "chain": 0, "module": "coin", "function": "get-balance", "mode": "read", "args": [account],
        })))
        .unwrap(),
      )["shown"]["value"]
        .clone()
    };
    let before = balance(&mut p);
    let Js::String(exported) = p.export_chain_state() else {
      panic!("no chain state")
    };
    let mut reloaded = Playground::new();
    reloaded.set_post_quantum(&Js::Bool(true)).unwrap();
    let restored = js_to_json(&reloaded.import_chain_state(&s(&exported)).unwrap());
    assert_eq!(balance(&mut reloaded), before, "{restored}");

    // Without the fork a q: account is no principal, and coin refuses it.
    p.set_post_quantum(&Js::Bool(false)).unwrap();
    let refused = p.fund(&n(0), &s(&account), &s(""), &s("20.0"));
    let text = format!("{:?}", refused.map(|r| js_to_json(&r)));
    assert!(text.contains("Reserved protocol guard violation: q"), "{text}");
  }

  #[test]
  fn chain_state_export_and_import_round_trip() {
    let mut p = project();
    // Before anything is mined beyond genesis + prelude, export returns null.
    assert_eq!(p.export_chain_state(), Js::Null);

    let report = js_to_json(&p.deploy(&s("")).unwrap());
    assert_eq!(report["ok"], true, "{report}");

    // Fund a custom account on chain 0 (simulating a user funding their wallet or bob).
    let custom_key = "1111111111111111111111111111111111111111111111111111111111111111";
    let custom_acct = format!("k:{custom_key}");
    let funded = js_to_json(&p.fund(&n(0), &s(&custom_acct), &s(custom_key), &s("42.0")).unwrap());
    assert_eq!(funded["result"]["result"]["status"], "success", "{funded}");

    // Export chain state JSON.
    let exported = match p.export_chain_state() {
      Js::String(text) => text,
      other => panic!("expected exported chain state string, got {other:?}"),
    };
    assert!(exported.contains("\"version\":1"), "{exported}");

    // Create a brand new Playground (simulating a full browser page reload!).
    let mut reloaded = project();
    assert_eq!(reloaded.describe(&n(0), &s("todos.todos")).unwrap(), Js::Null);

    let restore = js_to_json(&reloaded.import_chain_state(&s(&exported)).unwrap());
    assert!(restore["restoredBlocks"].as_u64().unwrap() >= 1, "{restore}");
    assert!(restore["restoredTransactions"].as_u64().unwrap() >= 2, "{restore}");

    // Deployed module AND custom funded account balance survive reload!
    let described = js_to_json(&reloaded.describe(&n(0), &s("todos.todos")).unwrap());
    assert_eq!(described["name"], "todos.todos", "{described}");

    let bal = js_to_json(
      &reloaded
        .call(&json_to_js(&json!({
          "chain": 0, "module": "coin", "function": "get-balance", "mode": "read",
          "args": [custom_acct],
        })))
        .unwrap(),
    );
    assert_eq!(bal["shown"]["value"], "42.0", "{bal}");

    // Re-deploying after reload is idempotent because the deploy journal was also restored.
    let redeploy = js_to_json(&reloaded.deploy(&s("")).unwrap());
    assert_eq!(redeploy["ok"], true, "{redeploy}");
  }

  #[test]
  fn wallet_signed_deploy_calls_faucet_and_gate() {
    let mut p = project();
    let mut wallet = dev_wallet(&mut p);
    let mut halt = js_to_json(&p.deploy_begin(&s("")).unwrap());
    let mut signed = 0;
    let report = loop {
      if !halt["done"].is_null() {
        break halt["done"].clone();
      }
      let commands = json_to_js(&halt["sign"]["commands"]);
      let chains = halt["sign"]["chains"].as_array().unwrap();
      assert_eq!(chains.len(), 2, "{halt}");
      let review = js_to_json(&wallet.review(&s(&quicksign_of(&commands))).unwrap());
      let reviews = review.as_array().unwrap();
      assert_eq!(reviews.len(), 2, "{review}");
      assert!(reviews.iter().all(|r| r["verdict"] == "silent"), "{review}");
      signed += 1;
      let answer = Js::object([("ok", Js::Bool(true)), ("commands", signed_by(&mut wallet, &commands))]);
      halt = js_to_json(&p.deploy_answer(&answer).unwrap());
    };
    assert!(signed > 0);
    assert_eq!(report["ok"], true, "{report}");

    let sender00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
    let transfer = |mode: &str| {
      json!({
        "chain": 0, "module": "coin", "function": "transfer", "mode": mode,
        "args": ["sender00", "sender01", "1"],
        "sender": "sender00", "gasLimit": 2000,
        "signers": [{
          "public": sender00,
          "caps": [
            { "name": "coin.GAS", "args": [] },
            { "name": "coin.TRANSFER", "args": ["sender00", "sender01", "1"] },
          ],
        }],
      })
    };
    let sim = js_to_json(&p.call(&json_to_js(&transfer("simulate"))).unwrap());
    assert_eq!(sim["shown"]["value"], "\"Write succeeded\"", "{sim}");
    let sent = send_through_wallet(&mut p, &transfer("build"));
    assert_eq!(sent["result"]["result"]["status"], "success", "{sent}");
    assert_eq!(sent["shown"]["gas"], sim["shown"]["gas"], "{sent}");

    let funded = js_to_json(
      &p.fund(&n(1), &s(&format!("k:{sender00}")), &s(sender00), &s("20.0"))
        .unwrap(),
    );
    assert_eq!(funded["result"]["result"]["status"], "success", "{funded}");

    assert!(wallet.allow_network(&s("mainnet01"), &Js::Bool(true)).is_err());
    assert!(wallet.allow_network(&s("testnet06"), &Js::Bool(true)).is_ok());

    let record = seal_with(
      "tester",
      "",
      None,
      "correct horse",
      kda_pact_crypto::KdfParams {
        memory_kib: 64,
        passes: 1,
        lanes: 1,
      },
    )
    .unwrap();
    let info = js_to_json(&key_record(&s(&record)).unwrap());
    assert_eq!(info["name"], "tester");
    assert!(wallet.unlock(&s(&record), &s("wrong")).is_err());
    let opened = js_to_json(&wallet.unlock(&s(&record), &s("correct horse")).unwrap());
    assert_eq!(opened["public"], info["public"]);

    let nets = js_to_json(&networks());
    assert_eq!(nets[0]["id"], "testnet06");
    assert_eq!(nets[1]["id"], "mainnet01");
    assert_eq!(
      sum_decimals(&Js::Array(vec![
        s("99999999.99991524"),
        s("110000000.0"),
        s("0.00000001")
      ]))
      .unwrap(),
      s("209999999.99991525")
    );
    assert_eq!(sum_decimals(&Js::Array(vec![s("1.0"), s("x")])).unwrap(), Js::Null);
  }

  #[test]
  fn nft_marmalade_starter_runs_end_to_end_in_playground() {
    let mut p = Playground::default();
    let files = js_to_json(
      &kda_pact_bindings::toolchain::scaffold_with(
        &s("nft_studio"),
        &json_to_js(&json!({ "kind": "app", "template": "nft", "framework": "react", "bundler": "vite" })),
      )
      .unwrap(),
    );
    let mut pact_src = String::new();
    for file in files.as_array().unwrap() {
      let path = file["path"].as_str().unwrap();
      let contents = file["contents"].as_str().unwrap();
      if path == "pact/nft_studio.pact" {
        pact_src = contents.to_owned();
      }
      p.set_file(&s(path), &s(contents)).unwrap();
    }

    let meta = js_to_json(&p.project_meta());
    assert_eq!(meta["name"], "nft_studio");
    assert_eq!(meta["namespace"], "nft_studio");
    assert_eq!(meta["codegenOut"], "src/pact");
    assert_eq!(meta["hasDependencies"], true);

    let diags = js_to_json(&p.check(&s("pact/nft_studio.pact"), &s(&pact_src)).unwrap());
    assert_eq!(diags.as_array().unwrap().len(), 0, "unexpected diagnostics: {diags}");

    let generated = js_to_json(&p.codegen(&json_to_js(&json!({ "runtime": "wasm" }))).unwrap());
    assert_eq!(generated["errors"].as_array().unwrap().len(), 0, "{generated}");
    assert!(generated["files"]["nft_studio.ts"].is_string(), "{generated}");
    assert!(
      generated["files"]["deps/marmalade-v2/ledger.ts"].is_string(),
      "{generated}"
    );

    let run = js_to_json(&p.run_script(&s("pact/nft_studio.repl")).unwrap());
    assert_eq!(run["ok"], true, "repl failed: {run}");
    assert!(run["tests"].as_array().unwrap().len() >= 10);

    let deployed = js_to_json(&p.deploy(&s("local")).unwrap());
    assert_eq!(deployed["ok"], true, "deploy failed: {deployed}");

    let mods = js_to_json(&p.modules(&n(0)).unwrap());
    let list: Vec<&str> = mods["modules"]
      .as_array()
      .unwrap()
      .iter()
      .filter_map(|v| v.as_str())
      .collect();
    assert!(
      list.contains(&"marmalade-v2.ledger"),
      "missing marmalade-v2.ledger: {list:?}"
    );
    assert!(list.contains(&"nft_studio.nft_studio"), "missing nft_studio: {list:?}");
  }
}
