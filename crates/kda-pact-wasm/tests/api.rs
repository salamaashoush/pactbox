//! The playground API, natively under `cargo test` and in a JavaScript
//! engine under `wasm-pack test --node`.

use kda_pact_wasm::{
  DevWallet, LanguageServer, Playground, format, keygen, list_tests, networks, outline, scaffold, sum_decimals,
};
use serde_json::{Value, json};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test;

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

fn parse(text: &str) -> Value {
  serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn runs_a_script_that_loads_another_file() {
  let mut p = Playground::new();
  p.set_file("counter.pact", MODULE);
  p.set_file("main.repl", SCRIPT);
  let run = parse(&p.run_script("main.repl"));
  assert_eq!(run["ok"], true, "{run}");
  let tests = run["tests"].as_array().expect("tests");
  assert_eq!(tests.len(), 3);
  assert!(tests.iter().all(|t| t["passed"] == true), "{run}");
  assert_eq!(tests[0]["name"], "first bump");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn runs_the_unit_at_a_line_after_its_setup() {
  let mut p = Playground::new();
  p.set_file("counter.pact", MODULE);
  p.set_file("main.repl", SCRIPT);
  // Line 6 is the second bump, which passes only if the first ran before it.
  let run = parse(&p.run_unit("main.repl", 6));
  assert_eq!(run["ok"], true, "{run}");
  let names: Vec<&str> = run["tests"]
    .as_array()
    .expect("tests")
    .iter()
    .map(|t| t["name"].as_str().expect("name"))
    .collect();
  assert_eq!(names, ["second bump"], "{run}");
  assert_eq!(run["tests"][0]["passed"], true, "{run}");
  let outside = parse(&p.run_unit("main.repl", 0));
  assert_eq!(outside["ok"], false, "{outside}");
  assert!(
    outside["error"].as_str().is_some_and(|e| e.contains("line 1")),
    "{outside}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn evaluates_against_what_the_script_left() {
  let mut p = Playground::new();
  p.set_file("counter.pact", MODULE);
  p.set_file("main.repl", SCRIPT);
  parse(&p.run_script("main.repl"));
  let r = parse(&p.eval("(counter.bump \"a\")"));
  assert_eq!(r["ok"], true, "{r}");
  let last = r["output"].as_array().and_then(|o| o.last()).expect("output");
  assert_eq!(last["text"], "3");
  let e = parse(&p.eval("(+ 1 \"x\")"));
  assert_eq!(e["ok"], false);
  assert!(e["error"].as_str().is_some_and(|m| !m.is_empty()), "{e}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn computes_transcendentals_without_mpfr() {
  let mut p = Playground::new();
  let r = parse(&p.eval("[(sqrt 2.0) (exp 1) (ln 10) (^ 2.0 0.5) (log 10 1000)]"));
  let out = r["output"][0]["text"].as_str().expect("text");
  assert!(out.starts_with("[1.4142135623730951454746218587388284504413604736328125 2.71828182845904509"));
  assert!(out.ends_with(" 3]"), "{out}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn reports_a_missing_file_as_the_reference_does() {
  let mut p = Playground::new();
  p.set_file("main.repl", "(load \"absent.pact\")");
  let r = parse(&p.run_script("main.repl"));
  assert_eq!(r["ok"], false);
  assert!(
    r["error"].as_str().is_some_and(|m| m.starts_with("absent.pact: ")),
    "{r}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn checks_types_and_names() {
  let p = Playground::new();
  let d = parse(&p.check(
    "bad.pact",
    "(module m G (defcap G () true) (defun f:integer () \"doc\" \"s\"))",
  ));
  let d = d.as_array().expect("diagnostics");
  assert!(d.iter().any(|x| x["kind"] == "type"), "{d:?}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn formats_and_lists_tests() {
  let f = parse(&format("(defun f ()  (+ 1   2))", true, 80));
  let text = f["text"].as_str().expect("formatted");
  assert_eq!(parse(&format(text, true, 80))["text"], text);
  assert!(!text.contains("  (+ 1   2)"), "{text}");
  let e = parse(&format("(defun", true, 80));
  assert!(e["error"].is_string());
  let units = parse(&list_tests("main.repl", SCRIPT));
  assert_ne!(units.as_array().map(Vec::len), Some(0));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn generates_keys() {
  let k = parse(&keygen());
  assert_eq!(k["public"].as_str().map(str::len), Some(64), "{k}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn serves_the_language_server_over_messages() {
  let mut s = LanguageServer::new();
  let init = json!({
    "jsonrpc": "2.0", "id": 1, "method": "initialize",
    "params": { "capabilities": {} },
  });
  let out = parse(&s.handle(&init.to_string()));
  assert!(
    out[0]["result"]["capabilities"]["hoverProvider"]
      .as_bool()
      .unwrap_or(false),
    "{out}"
  );
  s.handle(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }).to_string());
  let uri = "file:///playground/counter.pact";
  let open = json!({
    "jsonrpc": "2.0", "method": "textDocument/didOpen",
    "params": { "textDocument": { "uri": uri, "languageId": "pact", "version": 1, "text": MODULE } },
  });
  s.handle(&open.to_string());
  let published = parse(&s.idle());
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
  let out = parse(&s.handle(&hover.to_string()));
  assert_eq!(out[0]["id"], 2, "{out}");
  assert!(out[0]["result"]["contents"].is_object(), "{out}");
  let tokens = json!({
    "jsonrpc": "2.0", "id": 3, "method": "textDocument/semanticTokens/full",
    "params": { "textDocument": { "uri": uri } },
  });
  let out = parse(&s.handle(&tokens.to_string()));
  assert!(
    out[0]["result"]["data"].as_array().is_some_and(|d| !d.is_empty()),
    "{out}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn deploy_sends_a_project_to_an_in_browser_network_once() {
  let p = Playground::new();
  for file in kda_pact_project::scaffold("todos").unwrap() {
    p.set_file(
      &file.path,
      &file.contents.replace("chains = \"petersen\"", "chains = 2"),
    );
  }
  let mut p = p;
  let first: Value = serde_json::from_str(&p.deploy("")).unwrap();
  assert_eq!(first["ok"], json!(true), "{first}");
  let install = first["outcomes"]
    .as_array()
    .unwrap()
    .iter()
    .filter(|o| o["step"] == "pact/todos.pact")
    .map(|o| (o["status"].clone(), o["action"].clone()))
    .collect::<Vec<_>>();
  assert_eq!(install, vec![(json!("done"), json!("install")); 2]);
  let again: Value = serde_json::from_str(&p.deploy("")).unwrap();
  assert!(
    again["outcomes"]
      .as_array()
      .unwrap()
      .iter()
      .all(|o| o["status"] == "skipped"),
    "{again}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_scaffolded_project_lists_its_development_accounts() {
  let mut p = project();
  let dev: Value = serde_json::from_str(&p.dev_accounts()).unwrap();
  assert_eq!(dev["chains"], json!([0, 1]), "{dev}");
  let names: Vec<&str> = dev["accounts"]
    .as_array()
    .unwrap()
    .iter()
    .filter_map(|a| a["name"].as_str())
    .collect();
  assert_eq!(names.first(), Some(&"sender00"), "{dev}");
  assert_eq!(names[names.len() - 2..], ["alice", "bob"], "{dev}");
  let alice = &dev["accounts"][names.len() - 2];
  assert_eq!(
    alice["account"],
    json!(format!("k:{}", alice["public"].as_str().unwrap()))
  );

  let invalid: Value = serde_json::from_str(&scaffold("1todos")).unwrap();
  assert!(invalid["error"].is_string(), "{invalid}");
  assert_eq!(dev["project"], "todos", "{dev}");
  p.remove_file("pact.toml");
  p.reset_network();
  let none: Value = serde_json::from_str(&p.dev_accounts()).unwrap();
  assert_eq!(none["project"], Value::Null, "{none}");
  assert_eq!(none["chains"].as_array().map(Vec::len), Some(10), "{none}");
  assert_eq!(none["accounts"][0]["name"], "sender00", "{none}");
}

/// A playground holding the scaffolded project, on two chains.
fn project() -> Playground {
  let p = Playground::new();
  let files = parsed(&scaffold("todos"));
  for file in files.as_array().into_iter().flatten() {
    p.set_file(
      file["path"].as_str().unwrap_or_default(),
      &file["contents"]
        .as_str()
        .unwrap_or_default()
        .replace("chains = \"petersen\"", "chains = 2"),
    );
  }
  p
}

/// The JSON a call answers, `null` where it is not JSON.
fn parsed(text: &str) -> Value {
  serde_json::from_str(text).unwrap_or_default()
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_network_reads_and_describes_its_modules() {
  let mut p = project();
  let modules = parsed(&p.modules(0));
  let names: Vec<&str> = modules["modules"]
    .as_array()
    .unwrap()
    .iter()
    .filter_map(Value::as_str)
    .collect();
  assert!(names.contains(&"coin") && names.contains(&"ns"), "{modules}");

  let coin = parsed(&p.describe(0, "coin"));
  assert!(coin["hash"].is_string(), "{coin}");
  assert!(coin["code"].as_str().unwrap().contains("(module coin"), "{coin}");
  assert_eq!(parsed(&p.describe(0, "nothing-here")), json!({ "absent": true }));

  let read = parsed(
    &p.local(
      &json!({
        "code": "(coin.get-balance \"sender00\")",
        "publicMeta": { "chainId": "1", "gasLimit": 1000 },
      })
      .to_string(),
      false,
    ),
  );
  assert_eq!(read["result"]["status"], "success", "{read}");
  assert!(parsed(&p.modules(7))["error"].is_string());
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_module_surface_is_its_outline_with_inferred_types() {
  let mut p = project();
  let coin = parsed(&p.surface(0, "coin"));
  assert_eq!(coin["name"], "coin", "{coin}");
  assert_eq!(coin["checked"], true, "{coin}");
  assert_eq!(coin["governance"]["capability"], "coin.GOVERNANCE", "{coin}");
  assert!(
    coin["implements"].as_array().unwrap().contains(&json!("fungible-v2")),
    "{coin}"
  );
  let def = |name: &str| {
    coin["defs"]
      .as_array()
      .unwrap()
      .iter()
      .find(|d| d["name"] == name)
      .cloned()
      .unwrap()
  };
  let transfer = def("transfer");
  assert_eq!(transfer["kind"], "defun");
  assert!(
    transfer["head"]
      .as_str()
      .unwrap()
      .starts_with("(defun transfer:string ("),
    "{transfer}"
  );
  assert!(transfer["inferred"].is_string(), "{transfer}");
  assert!(def("coinbase")["docs"].is_string(), "{coin}");
  assert!(def("TRANSFER")["meta"].as_str().unwrap().starts_with("@managed"));
  assert_eq!(def("coin-table")["type"], "coin-schema");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_plan_sends_nothing_and_a_reset_forgets_the_deploy() {
  let mut p = project();
  let planned = parsed(&p.plan(""));
  let statuses: Vec<&str> = planned["outcomes"]
    .as_array()
    .unwrap()
    .iter()
    .filter_map(|o| o["status"].as_str())
    .collect();
  assert!(
    statuses.iter().all(|s| ["planned", "deferred", "skipped"].contains(s)),
    "{planned}"
  );
  assert_eq!(parsed(&p.describe(0, "todos.todos")), json!({ "absent": true }));

  assert_eq!(parsed(&p.deploy(""))["ok"], true);
  assert!(parsed(&p.describe(0, "todos.todos"))["hash"].is_string());
  let again = parsed(&p.plan(""));
  assert!(
    again["outcomes"]
      .as_array()
      .unwrap()
      .iter()
      .all(|o| o["status"] == "skipped"),
    "{again}"
  );

  p.reset_network();
  assert_eq!(parsed(&p.describe(0, "todos.todos")), json!({ "absent": true }));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_surface_is_checked_against_the_modules_its_chain_holds() {
  let mut p = project();
  p.set_file(
    "pact/helper.pact",
    "(namespace \"todos\")\n(module helper \"todos.admin\"\n  (defun read-it (id:string) (todos.get-message id))\n)\n",
  );
  assert_eq!(parsed(&p.deploy(""))["ok"], true);
  let helper = parsed(&p.surface(0, "todos.helper"));
  assert_eq!(helper["checked"], true, "{helper}");
  let read_it = helper["defs"]
    .as_array()
    .into_iter()
    .flatten()
    .find(|d| d["name"] == "read-it")
    .cloned()
    .unwrap_or_default();
  assert_eq!(read_it["inferred"], "string -> string", "{helper}");
  assert_eq!(helper["uses"], json!([]), "{helper}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_outline_names_a_files_modules_in_their_namespace() {
  let modules = parsed(&outline(
    "(namespace \"free\")\n(module token GOV\n  (defcap GOV () true)\n)\n",
  ));
  assert_eq!(modules[0]["name"], "free.token", "{modules}");
  assert_eq!(modules[0]["defs"][0]["name"], "GOV", "{modules}");
  assert_eq!(modules[0]["defs"][0]["line"], 2, "{modules}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_tables_rows_are_read_from_the_chain_a_page_at_a_time() {
  let mut p = project();
  let page = parsed(&p.rows(0, "coin", "coin-table", 1, 2));
  assert!(page["total"].as_u64().unwrap_or_default() >= 10, "{page}");
  let rows = page["rows"].as_array().cloned().unwrap_or_default();
  assert_eq!(rows.len(), 2, "{page}");
  assert!(rows[0]["key"].is_string(), "{page}");
  assert!(rows[0]["fields"]["balance"].is_string(), "{page}");
  assert_eq!(rows[0]["fields"]["guard"], "'allocation-test01", "{page}");
  let empty = parsed(&p.rows(0, "coin", "nothing", 0, 10));
  assert!(empty["error"].is_string() || empty["total"] == 0, "{empty}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_call_reads_its_arguments_by_the_functions_types() {
  let mut p = project();
  let sender00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  let read = parsed(
    &p.call(
      &json!({ "chain": 0, "module": "coin", "function": "get-balance", "args": ["sender00"], "mode": "read" })
        .to_string(),
    ),
  );
  assert_eq!(read["result"]["result"]["status"], "success", "{read}");
  assert_eq!(read["code"], "(coin.get-balance (read-msg \"arg0\"))", "{read}");
  assert_eq!(read["call"], "(coin.get-balance \"sender00\")", "{read}");
  assert!(read["shown"]["value"].as_str().unwrap().contains('.'), "{read}");

  let transfer_capped = |mode: &str, amount: &str, capped: &str| {
    json!({
      "chain": 0, "module": "coin", "function": "transfer", "mode": mode,
      "args": ["sender00", "sender01", amount],
      "sender": "sender00", "gasLimit": 2000,
      "signers": [{
        "public": sender00,
        "caps": [
          { "name": "coin.GAS", "args": [] },
          { "name": "coin.TRANSFER", "args": ["sender00", "sender01", capped] },
        ],
      }],
    })
    .to_string()
  };
  let transfer = |mode: &str, amount: &str| transfer_capped(mode, amount, amount);
  // An amount typed as `1` is a decimal because `transfer` declares one.
  let simulated = parsed(&p.call(&transfer("simulate", "1")));
  assert_eq!(simulated["shown"]["value"], "\"Write succeeded\"", "{simulated}");
  assert!(simulated["shown"]["gas"].as_u64().unwrap() > 0, "{simulated}");

  let sent = send_through_wallet(&mut p, &transfer("build", "1"));
  assert_eq!(sent["result"]["result"]["status"], "success", "{sent}");
  // A simulation is charged what the send is, signatures included, so its
  // gas is a limit the send fits in.
  assert_eq!(sent["shown"]["gas"], simulated["shown"]["gas"], "{sent}");
  assert!(sent["result"]["reqKey"].is_string(), "{sent}");
  let events = sent["shown"]["events"].as_array().unwrap();
  let shown = events.iter().find(|e| e["name"] == "coin.TRANSFER").unwrap();
  assert_eq!(
    shown["params"],
    json!(["\"sender00\"", "\"sender01\"", "1.0"]),
    "{sent}"
  );

  let bad = parsed(&p.call(&transfer("simulate", "one")));
  assert!(bad["error"].as_str().unwrap().starts_with("args.2: "), "{bad}");
  let bad_cap = parsed(&p.call(&transfer_capped("simulate", "1", "x")));
  assert!(
    bad_cap["error"]
      .as_str()
      .unwrap()
      .starts_with("signers.0.caps.1.args.2: "),
    "{bad_cap}"
  );

  let guard = parsed(
    &p.call(
      &json!({
        "chain": 0, "module": "coin", "function": "create-account", "mode": "simulate",
        "args": [format!("k:{sender00}"), format!("{{\"keys\":[\"{sender00}\"],\"pred\":\"keys-all\"}}")],
        "sender": "sender00", "gasLimit": 2000,
        "signers": [{ "public": sender00, "caps": [{ "name": "coin.GAS", "args": [] }] }],
      })
      .to_string(),
    ),
  );
  assert_eq!(
    guard["code"], "(coin.create-account (read-msg \"arg0\") (read-keyset \"arg1\"))",
    "{guard}"
  );
  assert_eq!(guard["shown"]["value"], "\"Write succeeded\"", "{guard}");

  let interface = parsed(&p.call(
    &json!({ "chain": 0, "module": "fungible-v2", "function": "transfer", "args": [], "mode": "read" }).to_string(),
  ));
  assert!(
    interface["error"].as_str().unwrap().contains("interface"),
    "{interface}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_call_argument_written_as_pact_goes_into_the_code() {
  let mut p = project();
  let read = parsed(&p.call(
    &json!({ "chain": 0, "module": "coin", "function": "get-balance", "args": [{ "pact": "(+ \"sender\" \"00\")" }] })
      .to_string(),
  ));
  assert_eq!(read["code"], "(coin.get-balance (+ \"sender\" \"00\"))", "{read}");
  assert_eq!(read["result"]["result"]["status"], "success", "{read}");
  let surface = parsed(&p.surface(0, "coin"));
  let transfer = surface["defs"]
    .as_array()
    .unwrap()
    .iter()
    .find(|d| d["name"] == "transfer")
    .unwrap();
  assert_eq!(
    transfer["params"][2],
    json!({ "name": "amount", "type": "decimal", "inferred": null, "schema": { "type": "number" } }),
    "{transfer}"
  );
  assert_eq!(transfer["acquires"], json!(["TRANSFER"]), "{transfer}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_call_builds_structured_arguments_from_the_surfaces_schemas() {
  let mut p = project();
  let sender00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  let surface = parsed(&p.surface(0, "coin"));
  let create = surface["defs"]
    .as_array()
    .unwrap()
    .iter()
    .find(|d| d["name"] == "create-account")
    .unwrap();
  assert_eq!(create["params"][1]["schema"]["x-guard"], true, "{create}");
  assert_eq!(
    create["params"][1]["schema"]["properties"]["pred"]["enum"],
    json!(["keys-all", "keys-any", "keys-2"]),
    "{create}"
  );
  let details = surface["defs"]
    .as_array()
    .unwrap()
    .iter()
    .find(|d| d["name"] == "details")
    .unwrap();
  assert_eq!(details["params"][0]["schema"], json!({ "type": "string" }), "{details}");

  let call = |guard: Value| {
    json!({
      "chain": 0, "module": "coin", "function": "create-account", "mode": "simulate",
      "args": [format!("k:{sender00}"), { "value": guard }],
      "sender": "sender00", "gasLimit": 2000,
      "signers": [{ "public": sender00, "caps": [{ "name": "coin.GAS", "args": [] }] }],
    })
    .to_string()
  };
  let made = parsed(&p.call(&call(json!({ "keys": [sender00], "pred": "keys-all" }))));
  assert_eq!(made["shown"]["value"], "\"Write succeeded\"", "{made}");

  let refused = parsed(&p.call(&call(json!({ "keys": "none", "pred": "keys-all" }))));
  assert!(refused["error"].as_str().unwrap().starts_with("args.1: "), "{refused}");

  let details = parsed(&p.call(
    &json!({ "chain": 0, "module": "coin", "function": "details", "args": ["sender00"], "mode": "read" }).to_string(),
  ));
  let shown = &details["shown"]["inspected"];
  assert_eq!(shown["kind"], "object", "{details}");
  let entries = shown["entries"].as_array().unwrap();
  let balance = entries.iter().find(|e| e["key"] == "balance").unwrap();
  assert_eq!(balance["value"]["kind"], "decimal", "{details}");
  let guard = entries.iter().find(|e| e["key"] == "guard").unwrap();
  assert_eq!(guard["value"]["tag"], "KeySet", "{details}");
  assert_eq!(guard["value"]["entries"][0]["key"], "keys", "{details}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_object_and_a_list_argument_are_built_by_their_schema() {
  let p = Playground::new();
  for file in kda_pact_project::scaffold("todos").unwrap() {
    let contents = file
      .contents
      .replace("chains = \"petersen\"", "chains = 2")
      .replace(
        "  (defun get-message:string",
        "  (defun hello (who) (concat [\"hello \" who]))\n  (defun total:decimal (items:[object{message-count}])\n    (fold (+) 0.0 (map (lambda (i) (* (at 'weight i) (dec (at 'count i)))) items)))\n  (defschema message-count count:integer weight:decimal)\n  (defun get-message:string",
      );
    p.set_file(&file.path, &contents);
  }
  let mut p = p;
  let deployed: Value = serde_json::from_str(&p.deploy("")).unwrap();
  assert_eq!(deployed["ok"], json!(true), "{deployed}");

  let surface = parsed(&p.surface(0, "todos.todos"));
  let total = surface["defs"]
    .as_array()
    .unwrap()
    .iter()
    .find(|d| d["name"] == "total")
    .unwrap();
  assert_eq!(
    total["params"][0]["schema"],
    json!({
      "type": "array",
      "items": {
        "type": "object",
        "title": "message-count",
        "properties": { "count": { "type": "integer" }, "weight": { "type": "number" } },
        "required": ["count", "weight"],
      },
    }),
    "{total}"
  );

  let hello = surface["defs"]
    .as_array()
    .unwrap()
    .iter()
    .find(|d| d["name"] == "hello")
    .unwrap();
  // An undeclared parameter's type comes from inference, and its form from that.
  assert_eq!(
    hello["params"][0],
    json!({ "name": "who", "type": null, "inferred": "string", "schema": { "type": "string" } }),
    "{hello}"
  );
  assert_eq!(hello["inferred"], "string -> string", "{hello}");
  let mut call = |items: Value| {
    parsed(&p.call(
      &json!({ "chain": 0, "module": "todos.todos", "function": "total", "args": [{ "value": items }] }).to_string(),
    ))
  };
  let read = call(json!([{ "count": "2", "weight": "0.1" }, { "count": "3", "weight": "1" }]));
  assert_eq!(read["shown"]["value"], "3.2", "{read}");
  assert_eq!(
    read["shown"]["inspected"],
    json!({ "kind": "decimal", "value": "3.2" }),
    "{read}"
  );
  assert_eq!(
    read["call"], "(todos.todos.total [{\"count\": 2,\"weight\": 0.1}, {\"count\": 3,\"weight\": 1.0}])",
    "{read}"
  );

  let bad = call(json!([{ "count": "2", "weight": "0.1" }, { "count": "two", "weight": "1" }]));
  assert!(bad["error"].as_str().unwrap().starts_with("args.0.1.count: "), "{bad}");
  let missing = call(json!([{ "count": "2" }]));
  assert!(
    missing["error"].as_str().unwrap().starts_with("args.0.0.weight: "),
    "{missing}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_deploy_reports_each_step_as_it_lands_on_the_network_it_names() {
  let mut p = project();
  let setup = parsed(&p.deploy_setup());
  let local = setup["networks"]
    .as_array()
    .unwrap()
    .iter()
    .find(|n| n["kind"] == "local")
    .unwrap();
  assert_eq!(local["usable"], true, "{setup}");
  let name = local["name"].as_str().unwrap().to_owned();
  let signers = setup["signers"][&name].as_array().unwrap();
  assert!(
    signers.iter().all(|s| s["public"].is_string() && s["error"].is_null()),
    "{setup}"
  );

  let wallet = dev_wallet(&mut p);
  let mut steps: Vec<Value> = Vec::new();
  let mut halt = parsed(&p.deploy_begin(&name));
  let mut signed = 0;
  let report = loop {
    steps.extend(halt["progress"].as_array().unwrap().iter().cloned());
    if !halt["done"].is_null() {
      break halt["done"].clone();
    }
    let request = halt["sign"]["request"].as_str().unwrap().to_owned();
    // A development account on the local network signs with no prompt.
    let review = parsed(&wallet.review(&request));
    assert_eq!(review[0]["verdict"], "silent", "{review}");
    signed += 1;
    halt = parsed(&p.deploy_answer(&wallet.sign(&request, "[true]")));
  };
  assert!(signed > 0);
  assert_eq!(report["ok"], true, "{report}");
  let done: Vec<&Value> = steps.iter().filter(|s| s["status"] == "done").collect();
  let sent = report["outcomes"]
    .as_array()
    .unwrap()
    .iter()
    .filter(|o| o["status"] == "done")
    .count();
  assert_eq!(done.len(), sent, "{steps:?}");
  // A step is sent before it lands, and its request key is the report's.
  let first = done[0];
  let sending = steps
    .iter()
    .position(|s| s["status"] == "sending" && s["step"] == first["step"] && s["chain"] == first["chain"]);
  let landed = steps.iter().position(|s| s == first);
  assert!(sending < landed, "{steps:?}");
  assert!(
    report["outcomes"]
      .as_array()
      .unwrap()
      .iter()
      .any(|o| o["request-key"] == first["request-key"])
  );

  assert!(
    parsed(&p.deploy("nowhere"))["error"]
      .as_str()
      .unwrap()
      .contains("no network nowhere")
  );
}

/// The development wallet holding the playground network's development
/// accounts, as the page's wallet worker does.
fn dev_wallet(p: &mut Playground) -> DevWallet {
  let mut wallet = DevWallet::new("development");
  let accounts = parsed(&p.dev_accounts())["accounts"].to_string();
  assert!(parsed(&wallet.hold_dev_accounts(&accounts)).is_array());
  wallet
}

/// A call `build` sends after the development wallet signs it.
fn send_through_wallet(p: &mut Playground, request: &str) -> Value {
  let built = parsed(&p.call(request));
  let quicksign = built["request"]
    .as_str()
    .unwrap_or_else(|| panic!("{built}"))
    .to_owned();
  let wallet = dev_wallet(p);
  parsed(&p.submit(&quicksign, &wallet.sign(&quicksign, "[true]")))
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn nothing_a_wallet_answers_is_sent_unverified() {
  let mut p = project();
  let sender00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  let transfer = json!({
    "chain": 0, "module": "coin", "function": "transfer", "mode": "build",
    "args": ["sender00", "sender01", "1"], "sender": "sender00", "gasLimit": 2000,
    "signers": [{ "public": sender00, "caps": [{ "name": "coin.GAS", "args": [] }, { "name": "coin.TRANSFER", "args": ["sender00", "sender01", "1"] }] }],
  })
  .to_string();
  let built = parsed(&p.call(&transfer));
  let request = built["request"].as_str().unwrap().to_owned();
  let wallet = dev_wallet(&mut p);
  let answer = wallet.sign(&request, "[true]");

  // Another key's signature in the answer does not verify.
  let other = DevWallet::new("development");
  let mut forged: Value = serde_json::from_str(&answer).unwrap();
  let sig = forged["responses"][0]["commandSigData"]["sigs"][0]["sig"]
    .as_str()
    .unwrap()
    .to_owned();
  let flipped = format!("{}{}", if sig.starts_with('0') { "1" } else { "0" }, &sig[1..]);
  forged["responses"][0]["commandSigData"]["sigs"][0]["sig"] = Value::from(flipped);
  let refused = parsed(&p.submit(&request, &forged.to_string()));
  assert!(
    refused["error"].as_str().unwrap().contains("does not verify"),
    "{refused}"
  );
  // A declined command, and a wallet that holds none of its keys.
  let declined = parsed(&p.submit(&request, &wallet.sign(&request, "[false]")));
  assert!(declined["error"].as_str().unwrap().contains("declined"), "{declined}");
  let none = parsed(&p.submit(&request, &other.sign(&request, "[true]")));
  assert!(
    none["error"].as_str().unwrap().contains("none of the command's keys"),
    "{none}"
  );
  // The genuine answer sends.
  let sent = parsed(&p.submit(&request, &answer));
  assert_eq!(sent["result"]["result"]["status"], "success", "{sent}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_wallet_gate_is_on_the_payload_it_signs() {
  let sender00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  let secret = "251a920c403ae8c8f65f59142316af3c82b631fba46ddea92ee8c95035bd2898";
  let request = |network: &str| {
    let cmd = json!({
      "networkId": network,
      "payload": { "exec": { "code": "(+ 1 2)", "data": {} } },
      "signers": [{ "pubKey": sender00, "clist": [] }],
      "meta": { "chainId": "0", "sender": "sender00", "gasLimit": 1000, "gasPrice": 0.000_000_01, "ttl": 600, "creationTime": 0 },
      "nonce": "n",
    })
    .to_string();
    json!({ "commandSigDatas": [{ "cmd": cmd, "sigs": [{ "pubKey": sender00, "sig": null }] }] }).to_string()
  };
  let outcome = |wallet: &DevWallet, network: &str| {
    let answer = parsed(&wallet.sign(&request(network), "[true]"));
    answer["responses"][0]["outcome"].clone()
  };

  let mut wallet = DevWallet::new("development");
  wallet.hold_dev_accounts(&json!([{ "name": "sender00", "public": sender00, "secret": secret }]).to_string());
  assert_eq!(outcome(&wallet, "development")["result"], "success");
  let review = parsed(&wallet.review(&request("development")));
  assert_eq!(review[0]["verdict"], "silent", "{review}");
  assert_eq!(review[0]["signers"][0]["unrestricted"], true, "{review}");
  assert_eq!(review[0]["maxFee"], "0.00001", "{review}");

  // Mainnet is refused, and cannot be turned on.
  assert!(
    outcome(&wallet, "mainnet01")["msg"]
      .as_str()
      .unwrap()
      .contains("never signs for mainnet01")
  );
  assert!(parsed(&wallet.allow_network("mainnet01", true))["error"].is_string());
  // Testnet is off until turned on, and even then a development key stays local.
  assert!(
    outcome(&wallet, "testnet06")["msg"]
      .as_str()
      .unwrap()
      .contains("turn it on")
  );
  assert_eq!(wallet.allow_network("testnet06", true), "null");
  assert!(
    outcome(&wallet, "testnet06")["msg"]
      .as_str()
      .unwrap()
      .contains("local network only")
  );

  // A sealed key of its own signs on testnet once allowed, after asking.
  let record = kda_pact_wasm::seal_with(
    "tester",
    "",
    "correct horse",
    kda_pact_crypto::KdfParams {
      memory_kib: 64,
      passes: 1,
      lanes: 1,
    },
  )
  .unwrap();
  let info = parsed(&kda_pact_wasm::key_record(&record));
  assert_eq!(info["name"], "tester");
  assert!(parsed(&wallet.unlock(&record, "wrong"))["error"].is_string());
  let opened = parsed(&wallet.unlock(&record, "correct horse"));
  assert_eq!(opened["public"], info["public"]);
  let public = info["public"].as_str().unwrap();
  let cmd = json!({
    "networkId": "testnet06",
    "payload": { "exec": { "code": "(+ 1 2)", "data": {} } },
    "signers": [{ "pubKey": public, "clist": [] }],
    "meta": { "chainId": "0", "sender": "k:x", "gasLimit": 1000, "gasPrice": 0.000_000_01, "ttl": 600, "creationTime": 0 },
    "nonce": "n",
  })
  .to_string();
  let own = json!({ "commandSigDatas": [{ "cmd": cmd, "sigs": [{ "pubKey": public, "sig": null }] }] }).to_string();
  assert_eq!(parsed(&wallet.review(&own))[0]["verdict"], "ask");
  let signed = parsed(&wallet.sign(&own, "[true]"));
  assert_eq!(signed["responses"][0]["outcome"]["result"], "success", "{signed}");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_public_networks_come_from_their_definitions() {
  let list = parsed(&networks());
  assert_eq!(
    list[0],
    json!({ "id": "testnet06", "count": 20, "signable": true }),
    "{list}"
  );
  assert_eq!(
    list[1],
    json!({ "id": "mainnet01", "count": 20, "signable": false }),
    "{list}"
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_faucet_funds_an_account_as_testnet06s_does() {
  let mut p = project();
  let public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  let account = format!("k:{public}");
  let balance = |p: &mut Playground| {
    let code = format!("(coin.get-balance \"{account}\")");
    parsed(&p.local(
      &json!({ "code": code, "publicMeta": { "chainId": "1", "gasLimit": 1000 } }).to_string(),
      false,
    ))
  };

  let created = parsed(&p.fund(1, &account, public, "20.0"));
  assert_eq!(created["result"]["result"]["status"], "success", "{created}");
  // The whole amount: the gas station paid for gas.
  assert_eq!(balance(&mut p)["result"]["data"], 20.0, "{created}");
  // Within the half hour testnet06's faucet waits between requests.
  let again = parsed(&p.fund(1, &account, public, "20.0"));
  assert!(again.to_string().contains("every 30 minutes"), "{again}");
  assert_eq!(balance(&mut p)["result"]["data"], 20.0);
  assert!(
    parsed(&p.fund(1, &account, public, "101.0"))["error"]
      .as_str()
      .unwrap()
      .contains("at most 100.0")
  );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn balances_add_up_as_decimals() {
  let values = json!(["99999999.99991524", "110000000.0", "0.00000001"]).to_string();
  assert_eq!(sum_decimals(&values).as_deref(), Some("209999999.99991525"));
  assert_eq!(sum_decimals(r#"["1.0", "x"]"#), None);
  assert_eq!(sum_decimals("[]").as_deref(), Some("0.0"));
}
