//! The playground API, natively under `cargo test` and in a JavaScript
//! engine under `wasm-pack test --node`.

use kda_pact_wasm::{LanguageServer, Playground, format, keygen, list_tests};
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
  let first: Value = serde_json::from_str(&p.deploy()).unwrap();
  assert_eq!(first["ok"], json!(true), "{first}");
  let install = first["outcomes"]
    .as_array()
    .unwrap()
    .iter()
    .filter(|o| o["step"] == "pact/todos.pact")
    .map(|o| (o["status"].clone(), o["action"].clone()))
    .collect::<Vec<_>>();
  assert_eq!(install, vec![(json!("done"), json!("install")); 2]);
  let again: Value = serde_json::from_str(&p.deploy()).unwrap();
  assert!(
    again["outcomes"]
      .as_array()
      .unwrap()
      .iter()
      .all(|o| o["status"] == "skipped"),
    "{again}"
  );
}
