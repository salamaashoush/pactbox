//! `pact.toml` into [`Manifest`]: every key checked for its type, range and
//! references, every problem reported with its line, column and key path,
//! and all of them reported at once.

use std::collections::{BTreeMap, BTreeSet};

use pactbox_api::{Scheme, signing_scheme};
use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
use pactbox_crypto::{decode_base16, is_slh_dsa_key_format};
use pactbox_num::Decimal;
use pactbox_target::{TargetId, ZkSystem};
use pactbox_value::json::Json;
use toml_edit::{Item, Table, TableLike, Value};

use crate::error::{ManifestError, ManifestErrors};
use crate::manifest::{
  CODEGEN_OUT, Chains, Code, Codegen, CodegenRuntime, Data, DataSource, Dependency, DeployStep, Deployed, GasPayer,
  Genesis, GitPin, JsRunner, KeysetDecl, LOCAL_PORT, LanguageConfig, LocalAccount, LocalNetwork, Manifest, Mining,
  NamespaceTarget, Network, NetworkKind, Package, Predicate, Project, RemoteNetwork, SignerSource, StepSigner,
  TestConfig, TestJs, Toolchain, UPGRADE_KEY, When, ZkConfig,
};

pub(crate) fn parse(file: &str, text: &str) -> Result<Manifest, ManifestErrors> {
  let mut cx = Cx {
    file,
    text,
    errors: Vec::new(),
  };
  let doc = match toml_edit::Document::parse(text) {
    Ok(doc) => doc,
    Err(e) => {
      cx.error(e.span().map_or(0, |r| r.start), "", e.message().trim_end());
      return cx.finish(None);
    },
  };
  let root = Node {
    r: Ref::Table(doc.as_table()),
    path: String::new(),
    at: 0,
  };
  let manifest = manifest(&mut cx, &root);
  cx.finish(manifest)
}

struct Cx<'t> {
  file: &'t str,
  text: &'t str,
  errors: Vec<ManifestError>,
}

impl Cx<'_> {
  fn error(&mut self, at: usize, key: &str, message: impl Into<String>) {
    let (line, column) = line_col(self.text, at);
    self.errors.push(ManifestError {
      file: self.file.to_owned(),
      line,
      column,
      key: key.to_owned(),
      message: message.into(),
    });
  }

  fn finish<T>(mut self, value: Option<T>) -> Result<T, ManifestErrors> {
    match value {
      Some(v) if self.errors.is_empty() => Ok(v),
      _ => {
        self.errors.sort_by_key(|e| (e.line, e.column));
        Err(ManifestErrors(self.errors))
      },
    }
  }
}

fn line_col(text: &str, at: usize) -> (usize, usize) {
  let before = text.get(..at).unwrap_or(text);
  let line = before.matches('\n').count() + 1;
  let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
  (line, column)
}

#[derive(Clone, Copy)]
enum Ref<'a> {
  Item(&'a Item),
  Value(&'a Value),
  Table(&'a Table),
}

/// A value in the document, with its key path and where it starts.
#[derive(Clone)]
struct Node<'a> {
  r: Ref<'a>,
  path: String,
  at: usize,
}

impl<'a> Node<'a> {
  fn value(&self) -> Option<&'a Value> {
    match self.r {
      Ref::Item(i) => i.as_value(),
      Ref::Value(v) => Some(v),
      Ref::Table(_) => None,
    }
  }

  fn type_name(&self) -> &'static str {
    match self.r {
      Ref::Item(i) => i.type_name(),
      Ref::Value(v) => v.type_name(),
      Ref::Table(_) => "table",
    }
  }

  fn expected(&self, cx: &mut Cx<'_>, what: &str) {
    let found = self.type_name();
    let article = if found.starts_with(['a', 'e', 'i', 'o', 'u']) {
      "an"
    } else {
      "a"
    };
    cx.error(self.at, &self.path, format!("expected {what}, found {article} {found}"));
  }

  fn invalid(&self, cx: &mut Cx<'_>, message: impl Into<String>) {
    cx.error(self.at, &self.path, message);
  }

  fn str(&self, cx: &mut Cx<'_>) -> Option<&'a str> {
    let s = self.value().and_then(Value::as_str);
    if s.is_none() {
      self.expected(cx, "a string");
    }
    s
  }

  fn string(&self, cx: &mut Cx<'_>) -> Option<String> {
    self.str(cx).map(str::to_owned)
  }

  fn integer(&self, cx: &mut Cx<'_>) -> Option<i64> {
    let i = self.value().and_then(Value::as_integer);
    if i.is_none() {
      self.expected(cx, "an integer");
    }
    i
  }

  fn table(&self, cx: &mut Cx<'_>) -> Option<Fields<'a>> {
    let table: Option<&'a dyn TableLike> = match self.r {
      Ref::Item(i) => i.as_table_like(),
      Ref::Value(v) => v.as_inline_table().map(|t| t as &dyn TableLike),
      Ref::Table(t) => Some(t),
    };
    if let Some(table) = table {
      Some(Fields {
        table,
        path: self.path.clone(),
        at: self.at,
        seen: Vec::new(),
      })
    } else {
      self.expected(cx, "a table");
      None
    }
  }

  fn array(&self, cx: &mut Cx<'_>) -> Option<Vec<Node<'a>>> {
    let element = |i: usize, r: Ref<'a>, at: Option<std::ops::Range<usize>>| Node {
      r,
      path: format!("{}[{i}]", self.path),
      at: at.map_or(self.at, |s| s.start),
    };
    if let Ref::Item(Item::ArrayOfTables(tables)) = self.r {
      return Some(
        tables
          .iter()
          .enumerate()
          .map(|(i, t)| element(i, Ref::Table(t), t.span()))
          .collect(),
      );
    }
    if let Some(a) = self.value().and_then(Value::as_array) {
      Some(
        a.iter()
          .enumerate()
          .map(|(i, v)| element(i, Ref::Value(v), v.span()))
          .collect(),
      )
    } else {
      self.expected(cx, "an array");
      None
    }
  }

  fn each<T>(&self, cx: &mut Cx<'_>, mut decode: impl FnMut(&mut Cx<'_>, &Node<'a>) -> Option<T>) -> Option<Vec<T>> {
    let items = self.array(cx)?;
    let decoded: Vec<Option<T>> = items.iter().map(|n| decode(cx, n)).collect();
    decoded.into_iter().collect()
  }

  /// A table read as a map from its keys.
  fn entries<T>(
    &self,
    cx: &mut Cx<'_>,
    mut decode: impl FnMut(&mut Cx<'_>, &str, &Node<'a>) -> Option<T>,
  ) -> Option<BTreeMap<String, T>> {
    let fields = self.table(cx)?;
    let mut out = BTreeMap::new();
    let mut ok = true;
    for (key, item) in fields.table.iter() {
      let node = fields.child(key, item);
      match decode(cx, key, &node) {
        Some(v) => {
          out.insert(key.to_owned(), v);
        },
        None => ok = false,
      }
    }
    ok.then_some(out)
  }
}

/// A table's keys as they are read, so that whatever was not read is
/// reported as unknown.
struct Fields<'a> {
  table: &'a dyn TableLike,
  path: String,
  at: usize,
  seen: Vec<&'static str>,
}

impl<'a> Fields<'a> {
  fn child(&self, key: &str, item: &'a Item) -> Node<'a> {
    let at = item
      .span()
      .or_else(|| self.table.key(key).and_then(toml_edit::Key::span))
      .map_or(self.at, |s| s.start);
    Node {
      r: Ref::Item(item),
      path: join(&self.path, key),
      at,
    }
  }

  fn get(&mut self, key: &'static str) -> Option<Node<'a>> {
    self.seen.push(key);
    let item = self.table.get(key).filter(|i| !i.is_none())?;
    Some(self.child(key, item))
  }

  fn require(&mut self, cx: &mut Cx<'_>, key: &'static str) -> Option<Node<'a>> {
    let node = self.get(key);
    if node.is_none() {
      cx.error(self.at, &self.path, format!("missing `{key}`"));
    }
    node
  }

  fn finish(self, cx: &mut Cx<'_>) {
    for (key, _) in self.table.iter() {
      if self.seen.contains(&key) {
        continue;
      }
      let at = self
        .table
        .key(key)
        .and_then(toml_edit::Key::span)
        .map_or(self.at, |s| s.start);
      let message = if names_a_secret(key) {
        "pact.toml holds no secrets: give a signer `{ env = \"VAR\" }` or `{ keystore = \"NAME\" }`".to_owned()
      } else {
        let expected: Vec<String> = self.seen.iter().map(|k| format!("`{k}`")).collect();
        format!("unknown key; expected {}", expected.join(", "))
      };
      cx.error(at, &join(&self.path, key), message);
    }
  }
}

fn names_a_secret(key: &str) -> bool {
  let key = key.to_ascii_lowercase();
  ["secret", "private", "password", "passphrase", "mnemonic"]
    .iter()
    .any(|w| key.contains(w))
}

fn join(path: &str, key: &str) -> String {
  let bare = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
  let key = if bare {
    key.to_owned()
  } else {
    format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
  };
  if path.is_empty() { key } else { format!("{path}.{key}") }
}

/// A key that may be missing: `default` when it is, `None` when it is
/// there but wrong (the error is recorded).
fn absent_or<'a, T>(
  cx: &mut Cx<'_>,
  node: Option<Node<'a>>,
  default: T,
  decode: impl FnOnce(&mut Cx<'_>, &Node<'a>) -> Option<T>,
) -> Option<T> {
  match node {
    None => Some(default),
    Some(n) => decode(cx, &n),
  }
}

fn refuse(cx: &mut Cx<'_>, node: Option<Node<'_>>, message: &str) -> Option<()> {
  match node {
    None => Some(()),
    Some(n) => {
      n.invalid(cx, message);
      None
    },
  }
}

fn name(cx: &mut Cx<'_>, n: &Node<'_>, what: &str) -> Option<String> {
  let s = n.str(cx)?;
  checked_name(cx, n, s, what)
}

/// A name the manifest gives something: a table key or a string.
fn checked_name(cx: &mut Cx<'_>, n: &Node<'_>, s: &str, what: &str) -> Option<String> {
  let mut chars = s.chars();
  let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
  if valid {
    Some(s.to_owned())
  } else {
    n.invalid(
      cx,
      format!("expected {what}: a letter, then letters, digits, `-` or `_`"),
    );
    None
  }
}

fn namespace_name(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<String> {
  let s = n.str(cx)?;
  if s.is_empty() || s.contains('.') || s.chars().any(char::is_whitespace) {
    n.invalid(cx, "expected a namespace name, without `.` or spaces");
    return None;
  }
  Some(s.to_owned())
}

/// A path inside the project: package files cannot leave its root.
fn relative_path(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<String> {
  let s = n.str(cx)?;
  let leaves = s.is_empty()
    || s.starts_with('/')
    || s.contains('\\')
    || s.split('/').any(|part| part == "..")
    || s.get(1..2) == Some(":");
  if leaves {
    n.invalid(
      cx,
      "expected a path relative to pact.toml that stays inside its directory",
    );
    return None;
  }
  Some(s.to_owned())
}

fn paths(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Vec<String>> {
  n.each(cx, relative_path)
}

fn names(cx: &mut Cx<'_>, n: &Node<'_>, what: &str) -> Option<Vec<String>> {
  let items = n.array(cx)?;
  let mut out: Vec<String> = Vec::new();
  let mut ok = true;
  for item in &items {
    match name(cx, item, what) {
      Some(s) if out.contains(&s) => {
        item.invalid(cx, format!("`{s}` is listed twice"));
        ok = false;
      },
      Some(s) => out.push(s),
      None => ok = false,
    }
  }
  ok.then_some(out)
}

fn public_key(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<String> {
  let s = n.str(cx)?;
  if is_public_key(s) {
    Some(s.to_owned())
  } else {
    n.invalid(
      cx,
      "expected a public key as a keyset holds it: 64 hex digits for Ed25519, `q` and hex for SLH-DSA",
    );
    None
  }
}

/// An Ed25519 key (64 hex), Ed448 key (114 hex), or SLH-DSA key (`q` and hex).
fn is_public_key(s: &str) -> bool {
  is_slh_dsa_key_format(s)
    || pactbox_crypto::is_ed448_public_key_format(s)
    || decode_base16(s.as_bytes()).is_ok_and(|b| b.len() == 32)
}

/// A local network's account: its name, or `{ name, scheme }` for a key of
/// another scheme than Ed25519.
fn local_account(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<LocalAccount> {
  if n.value().and_then(Value::as_str).is_some() {
    return name(cx, n, "an account name").map(|name| LocalAccount {
      name,
      scheme: Scheme::Ed25519,
    });
  }
  if n.value().and_then(Value::as_inline_table).is_none() {
    n.expected(
      cx,
      "an account name or { name = \"<name>\", scheme = \"SLH-DSA-SHA2-128s\" }",
    );
    return None;
  }
  let mut f = n.table(cx)?;
  let account = f.require(cx, "name").and_then(|n| name(cx, &n, "an account name"));
  let scheme = f.require(cx, "scheme").and_then(|n| {
    let text = n.str(cx)?;
    signing_scheme(text).map_err(|e| n.invalid(cx, e)).ok()
  });
  f.finish(cx);
  Some(LocalAccount {
    name: account?,
    scheme: scheme?,
  })
}

fn manifest(cx: &mut Cx<'_>, root: &Node<'_>) -> Option<Manifest> {
  let mut f = root.table(cx)?;
  let project = absent_or(cx, f.get("project"), None, |cx, n| project(cx, n).map(Some));
  let package_node = f.get("package");
  let package = absent_or(cx, package_node, None, |cx, n| package(cx, n).map(Some));
  let toolchain = absent_or(cx, f.get("toolchain"), None, |cx, n| toolchain(cx, n).map(Some));
  let codegen = absent_or(cx, f.get("codegen"), Codegen::default(), codegen);
  let test_node = f.get("test");
  let language = absent_or(cx, f.get("language"), LanguageConfig::default(), language_config);
  let zk = absent_or(cx, f.get("zk"), None, |cx, n| zk_config(cx, n).map(Some));
  let target_config = absent_or(cx, f.get("target"), BTreeMap::new(), target_configs);
  let dependencies = absent_or(cx, f.get("dependencies"), BTreeMap::new(), dependencies);
  let keysets = absent_or(cx, f.get("keysets"), BTreeMap::new(), |cx, n| n.entries(cx, keyset));
  let deploy = absent_or(cx, f.get("deploy"), Vec::new(), deploy_steps);
  let networks_node = f.get("networks");
  f.finish(cx);
  let refs = References {
    keysets: keysets.as_ref(),
    dependencies: dependencies.as_ref(),
    deploy: deploy.as_ref(),
  };
  let networks = absent_or(cx, networks_node, BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, key, n| {
      let named = checked_name(cx, n, key, "a network name");
      network(cx, n, &refs).filter(|_| named.is_some())
    })
  });
  let test = absent_or(cx, test_node, TestConfig::default(), |cx, n| {
    test_config(cx, n, networks.as_ref())
  });
  if matches!((&project, &package), (Some(None), Some(None))) {
    cx.error(0, "", "expected a [project] table, a [package] table, or both");
    return None;
  }
  Some(Manifest {
    project: project?,
    package: package?,
    toolchain: toolchain?,
    codegen: codegen?,
    test: test?,
    language: language?,
    zk: zk?,
    target_config: target_config?,
    dependencies: dependencies?,
    keysets: keysets?,
    networks: networks?,
    deploy: deploy?,
  })
}

fn project(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Project> {
  let mut f = n.table(cx)?;
  let project_name = f.require(cx, "name").and_then(|n| name(cx, &n, "a project name"));
  let namespace_node = f.get("namespace");
  let contracts = f.require(cx, "contracts").and_then(|n| paths(cx, &n));
  let tests = absent_or(cx, f.get("tests"), Vec::new(), paths);
  let upgrade_key = absent_or(cx, f.get("upgrade-key"), UPGRADE_KEY.to_owned(), |cx, n| n.string(cx));
  let target = absent_or(cx, f.get("target"), TargetId::kadena(), target_id);
  let targets = absent_or(cx, f.get("targets"), Vec::new(), |cx, n| {
    names(cx, n, "a target name").map(|v| v.into_iter().map(TargetId::new).collect())
  });
  let is_kadena = |t: &TargetId| matches!(t.as_str(), TargetId::KADENA | TargetId::KADENA_ZK);
  let requires_namespace =
    target.as_ref().is_none_or(is_kadena) || targets.as_ref().is_some_and(|ts| ts.iter().any(is_kadena));
  let namespace = match namespace_node {
    Some(ns) => namespace_name(cx, &ns),
    None if requires_namespace => {
      cx.error(n.at, &n.path, "missing `namespace`");
      None
    },
    None => Some(String::new()),
  };
  f.finish(cx);
  Some(Project {
    name: project_name?,
    namespace: namespace?,
    contracts: contracts?,
    tests: tests?,
    upgrade_key: upgrade_key?,
    target: target?,
    targets: targets?,
  })
}

fn target_id(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<TargetId> {
  name(cx, n, "a target name").map(TargetId::new)
}

fn language_config(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<LanguageConfig> {
  let mut f = n.table(cx)?;
  let bool_opt = |cx: &mut Cx<'_>, node: &Node<'_>| {
    let b = node.value().and_then(Value::as_bool);
    if b.is_none() {
      node.expected(cx, "true or false");
    }
    b.map(Some)
  };
  let extended_types = absent_or(cx, f.get("extended-types"), None, bool_opt);
  let syntax_sugars = absent_or(cx, f.get("syntax-sugars"), None, bool_opt);
  f.finish(cx);
  Some(LanguageConfig {
    extended_types: extended_types?,
    syntax_sugars: syntax_sugars?,
  })
}

fn zk_config(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<ZkConfig> {
  let mut f = n.table(cx)?;
  let system = absent_or(cx, f.get("system"), None, |cx, n| {
    let s = n.str(cx)?;
    if ZkSystem::parse(s).is_none() {
      n.invalid(
        cx,
        "unknown zk system; expected \"groth16-bn254\", \"ultrahonk-bn254\", or \"midnight-plonk\"",
      );
      return None;
    }
    Some(Some(s.to_owned()))
  });
  let verifier_mode = absent_or(cx, f.get("verifier-mode"), None, |cx, n| {
    let s = n.str(cx)?;
    if !matches!(s, "pure-pact" | "chainweb-plugin") {
      n.invalid(cx, "expected \"pure-pact\" or \"chainweb-plugin\"");
      return None;
    }
    Some(Some(s.to_owned()))
  });
  let merkle_depth = absent_or(cx, f.get("merkle-depth"), None, |cx, n| {
    let d = n.integer(cx)?;
    if !(1..=64).contains(&d) {
      n.invalid(cx, "expected a merkle depth, 1 to 64");
      return None;
    }
    u8::try_from(d).ok().map(Some)
  });
  f.finish(cx);
  Some(ZkConfig {
    system: system?,
    verifier_mode: verifier_mode?,
    merkle_depth: merkle_depth?,
  })
}

fn target_configs(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<BTreeMap<TargetId, serde_json::Value>> {
  let fields = n.table(cx)?;
  let mut out = BTreeMap::new();
  let mut ok = true;
  for (key, item) in fields.table.iter() {
    let node = fields.child(key, item);
    let named = checked_name(cx, &node, key, "a target name");
    let value = toml_table_to_json(cx, &node);
    match (named, value) {
      (Some(id), Some(v)) => {
        out.insert(TargetId::new(id), v);
      },
      _ => ok = false,
    }
  }
  ok.then_some(out)
}

fn toml_table_to_json(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<serde_json::Value> {
  let fields = n.table(cx)?;
  let mut map = serde_json::Map::new();
  let mut ok = true;
  for (key, item) in fields.table.iter() {
    if names_a_secret(key) {
      let at = fields
        .table
        .key(key)
        .and_then(toml_edit::Key::span)
        .map_or(fields.at, |s| s.start);
      cx.error(
        at,
        &join(&fields.path, key),
        "pact.toml holds no secrets: give a signer `{ env = \"VAR\" }` or `{ keystore = \"NAME\" }`",
      );
      ok = false;
      continue;
    }
    let child = fields.child(key, item);
    match toml_value_to_json(cx, &child) {
      Some(v) => {
        map.insert(key.to_owned(), v);
      },
      None => ok = false,
    }
  }
  ok.then_some(serde_json::Value::Object(map))
}

fn toml_value_to_json(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<serde_json::Value> {
  match n.r {
    Ref::Item(Item::Table(_)) | Ref::Table(_) => return toml_table_to_json(cx, n),
    Ref::Item(Item::ArrayOfTables(_)) => return n.each(cx, toml_value_to_json).map(serde_json::Value::Array),
    _ => {},
  }
  let Some(v) = n.value() else {
    n.expected(cx, "a value");
    return None;
  };
  match v {
    Value::String(s) => Some(serde_json::Value::String(s.value().clone())),
    Value::Integer(i) => Some(serde_json::Value::Number(serde_json::Number::from(*i.value()))),
    Value::Boolean(b) => Some(serde_json::Value::Bool(*b.value())),
    Value::Float(f) => {
      let num = serde_json::Number::from_f64(*f.value());
      if num.is_none() {
        n.invalid(cx, "expected a finite number");
      }
      num.map(serde_json::Value::Number)
    },
    Value::Datetime(dt) => Some(serde_json::Value::String(dt.value().to_string())),
    Value::Array(_) => n.each(cx, toml_value_to_json).map(serde_json::Value::Array),
    Value::InlineTable(_) => toml_table_to_json(cx, n),
  }
}

fn toolchain(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Toolchain> {
  let mut f = n.table(cx)?;
  let pact = absent_or(cx, f.get("pact"), None, |cx, n| n.string(cx).map(Some));
  f.finish(cx);
  Some(Toolchain { pact: pact? })
}

fn codegen(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Codegen> {
  let mut f = n.table(cx)?;
  let out = absent_or(cx, f.get("out"), CODEGEN_OUT.to_owned(), relative_path);
  let modules = absent_or(cx, f.get("modules"), Vec::new(), |cx, n| n.each(cx, module_name));
  let runtime = absent_or(cx, f.get("runtime"), CodegenRuntime::Wasm, |cx, n| match n.str(cx)? {
    "wasm" => Some(CodegenRuntime::Wasm),
    "node" => Some(CodegenRuntime::Node),
    _ => {
      n.invalid(cx, "expected wasm or node");
      None
    },
  });
  f.finish(cx);
  Some(Codegen {
    out: out?,
    modules: modules?,
    runtime: runtime?,
  })
}

fn test_config(cx: &mut Cx<'_>, n: &Node<'_>, networks: Option<&BTreeMap<String, Network>>) -> Option<TestConfig> {
  let mut f = n.table(cx)?;
  let js = absent_or(cx, f.get("js"), TestJs::Auto, |cx, n| match n.value() {
    Some(Value::Boolean(b)) if !*b.value() => Some(TestJs::Disabled),
    Some(Value::String(s)) => match s.value().as_str() {
      "vitest" => Some(TestJs::Runner(JsRunner::Vitest)),
      "rstest" => Some(TestJs::Runner(JsRunner::Rstest)),
      _ => {
        n.invalid(cx, "expected \"vitest\", \"rstest\" or false");
        None
      },
    },
    _ => {
      n.invalid(cx, "expected \"vitest\", \"rstest\" or false");
      None
    },
  });
  let network = absent_or(cx, f.get("network"), None, |cx, n| {
    let wanted = n.string(cx)?;
    if networks.is_some_and(|all| !all.contains_key(&wanted)) {
      n.invalid(cx, format!("no network `{wanted}` in [networks]"));
      return None;
    }
    Some(Some(wanted))
  });
  let node = absent_or(cx, f.get("node"), None, |cx, n| {
    let url = n.string(cx)?;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
      n.invalid(cx, "expected the URL of a running devnet: http://127.0.0.1:1848");
      return None;
    }
    Some(Some(url))
  });
  f.finish(cx);
  Some(TestConfig {
    js: js?,
    network: network?,
    node: node?,
  })
}

fn package(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Package> {
  let mut f = n.table(cx)?;
  let package_name = f.require(cx, "name").and_then(|n| name(cx, &n, "a package name"));
  let version = f.require(cx, "version").and_then(|n| n.string(cx));
  let namespace = f.require(cx, "namespace").and_then(|n| namespace_name(cx, &n));
  let contracts = f.require(cx, "contracts").and_then(|n| paths(cx, &n));
  let tests = absent_or(cx, f.get("tests"), Vec::new(), paths);
  let keysets = absent_or(cx, f.get("keysets"), BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, _, n| name(cx, n, "a keyset role"))
  });
  let data_node = f.get("data");
  let deploy = absent_or(cx, f.get("deploy"), Vec::new(), deploy_steps);
  let deployed = absent_or(cx, f.get("deployed"), BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, _, n| deployed(cx, n))
  });
  let dependencies = absent_or(cx, f.get("dependencies"), BTreeMap::new(), dependencies);
  f.finish(cx);
  let declared = keysets.as_ref();
  let data = absent_or(cx, data_node, BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, _, n| data_source(cx, n, declared))
  });
  Some(Package {
    name: package_name?,
    version: version?,
    namespace: namespace?,
    contracts: contracts?,
    tests: tests?,
    keysets: keysets?,
    data: data?,
    deploy: deploy?,
    deployed: deployed?,
    dependencies: dependencies?,
  })
}

fn data_source(cx: &mut Cx<'_>, n: &Node<'_>, keysets: Option<&BTreeMap<String, String>>) -> Option<DataSource> {
  if let Some(s) = n.value().and_then(Value::as_str) {
    if s == "namespace" {
      return Some(DataSource::Namespace);
    }
    if let Some(keyset) = s.strip_prefix("keyset:") {
      if keysets.is_some_and(|k| !k.contains_key(keyset)) {
        n.invalid(cx, format!("`{keyset}` is not in [package.keysets]"));
        return None;
      }
      return Some(DataSource::Keyset(keyset.to_owned()));
    }
  }
  if n.value().and_then(Value::as_inline_table).is_some() {
    let mut f = n.table(cx)?;
    let value = f.require(cx, "value").and_then(|v| json(cx, &v));
    f.finish(cx);
    return value.map(DataSource::Value);
  }
  n.invalid(cx, "expected \"namespace\", \"keyset:<name>\", or { value = ... }");
  None
}

fn deployed(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Deployed> {
  let mut f = n.table(cx)?;
  let namespace = f.require(cx, "namespace").and_then(|n| namespace_name(cx, &n));
  let chains = absent_or(cx, f.get("chains"), Chains::All, |cx, n| chains(cx, n, None));
  f.finish(cx);
  Some(Deployed {
    namespace: namespace?,
    chains: chains?,
  })
}

/// Message data written as TOML. A float cannot carry a Pact decimal
/// exactly, so decimals are written as Pact's JSON writes them.
fn json(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Json> {
  match n.r {
    Ref::Item(Item::Table(_)) | Ref::Table(_) => return object(cx, n),
    Ref::Item(Item::ArrayOfTables(_)) => return n.each(cx, json).map(Json::Array),
    _ => {},
  }
  let Some(v) = n.value() else {
    n.expected(cx, "a value");
    return None;
  };
  match v {
    Value::String(s) => Some(Json::String(s.value().clone())),
    Value::Integer(i) => Some(Json::Number(i.value().to_string())),
    Value::Boolean(b) => Some(Json::Bool(*b.value())),
    Value::Float(_) => {
      n.invalid(
        cx,
        "a TOML float loses digits; write a decimal as { decimal = \"1.5\" }",
      );
      None
    },
    Value::Datetime(_) => {
      n.invalid(cx, "write a time as a string, as Pact's data does");
      None
    },
    Value::Array(_) => n.each(cx, json).map(Json::Array),
    Value::InlineTable(_) => object(cx, n),
  }
}

fn object(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Json> {
  n.entries(cx, |cx, _, n| json(cx, n)).map(Json::Object)
}

fn dependencies(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<BTreeMap<String, Dependency>> {
  let entries = n.table(cx)?;
  let mut out = BTreeMap::new();
  let mut ok = true;
  for (key, item) in entries.table.iter() {
    let node = entries.child(key, item);
    let named = checked_name(cx, &node, key, "a dependency name");
    match (named, dependency(cx, &node)) {
      (Some(_), Some(d)) => {
        out.insert(key.to_owned(), d);
      },
      _ => ok = false,
    }
  }
  ok.then_some(out)
}

fn dependency(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Dependency> {
  let mut f = n.table(cx)?;
  let path = f.get("path");
  let git = f.get("git");
  let rev = f.get("rev");
  let tag = f.get("tag");
  let chain = f.get("chain");
  let modules = f.get("modules");
  f.finish(cx);
  match (git, chain) {
    (Some(git), None) => {
      let url = git.string(cx);
      refuse(cx, modules, "only an on-chain dependency has `modules`")?;
      let pin = match (rev, tag) {
        (Some(r), None) => r.string(cx).map(GitPin::Rev),
        (None, Some(t)) => t.string(cx).map(GitPin::Tag),
        (Some(r), Some(_)) => {
          r.invalid(cx, "give `rev` or `tag`, not both");
          None
        },
        (None, None) => {
          n.invalid(
            cx,
            "a git dependency is pinned: add `rev = \"<commit>\"` or `tag = \"<tag>\"`",
          );
          None
        },
      };
      let member = absent_or(cx, path, None, |cx, n| relative_path(cx, n).map(Some));
      Some(Dependency::Git {
        url: url?,
        pin: pin?,
        path: member?,
      })
    },
    (None, Some(chain)) => {
      let network = chain.string(cx);
      refuse(cx, path, "an on-chain dependency has no `path`")?;
      refuse(
        cx,
        rev,
        "an on-chain dependency is pinned by module hash in pact.lock, not by `rev`",
      )?;
      refuse(cx, tag, "an on-chain dependency has no `tag`")?;
      let modules = if let Some(m) = modules {
        m.each(cx, module_name)
      } else {
        n.invalid(cx, "missing `modules`, the modules this dependency uses");
        None
      };
      Some(Dependency::Chain {
        network: network?,
        modules: modules?,
      })
    },
    (None, None) => {
      refuse(cx, rev, "`rev` belongs to a git dependency")?;
      refuse(cx, tag, "`tag` belongs to a git dependency")?;
      refuse(cx, modules, "`modules` belongs to an on-chain dependency")?;
      if let Some(p) = path {
        p.string(cx).map(Dependency::Path)
      } else {
        n.invalid(cx, "expected `path`, `git` or `chain`");
        None
      }
    },
    (Some(_), Some(chain)) => {
      chain.invalid(cx, "a dependency has one source: `path`, `git` or `chain`");
      None
    },
  }
}

fn module_name(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<String> {
  let s = n.str(cx)?;
  let parts: Vec<&str> = s.split('.').collect();
  if parts.len() <= 2
    && parts
      .iter()
      .all(|p| !p.is_empty() && !p.chars().any(char::is_whitespace))
  {
    Some(s.to_owned())
  } else {
    n.invalid(cx, "expected a module name, `module` or `namespace.module`");
    None
  }
}

fn keyset(cx: &mut Cx<'_>, key: &str, n: &Node<'_>) -> Option<KeysetDecl> {
  let named = checked_name(cx, n, key, "a keyset name");
  let mut f = n.table(cx)?;
  let keys = f.require(cx, "keys").and_then(|n| {
    let items = n.array(cx)?;
    let mut out = Vec::new();
    let mut ok = true;
    for item in &items {
      if item.value().and_then(Value::as_str).is_some_and(is_public_key) {
        item.invalid(cx, "name a signer; each network's `signers` gives its key");
        ok = false;
        continue;
      }
      match name(cx, item, "a signer name") {
        Some(s) => out.push(s),
        None => ok = false,
      }
    }
    if ok && out.is_empty() {
      n.invalid(cx, "a keyset needs at least one key");
      return None;
    }
    ok.then_some(out)
  });
  let pred = absent_or(cx, f.get("pred"), Predicate::KeysAll, predicate);
  f.finish(cx);
  named?;
  Some(KeysetDecl {
    keys: keys?,
    pred: pred?,
  })
}

fn predicate(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Predicate> {
  let s = n.str(cx)?;
  Some(match s {
    "keys-all" => Predicate::KeysAll,
    "keys-any" => Predicate::KeysAny,
    "keys-2" => Predicate::Keys2,
    _ if s.contains('.') => Predicate::Custom(s.to_owned()),
    _ => {
      n.invalid(
        cx,
        "expected keys-all, keys-any, keys-2, or a qualified predicate function",
      );
      return None;
    },
  })
}

fn deploy_steps(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Vec<DeployStep>> {
  let items = n.array(cx)?;
  let mut seen = BTreeSet::new();
  let mut ok = true;
  for item in &items {
    let named = item
      .value()
      .and_then(Value::as_inline_table)
      .map(|t| t as &dyn TableLike);
    let table = match item.r {
      Ref::Table(t) => Some(t as &dyn TableLike),
      _ => named,
    };
    if let Some(name) = table.and_then(|t| t.get("name")).and_then(Item::as_str)
      && !seen.insert(name)
    {
      item.invalid(cx, format!("another deploy step is named `{name}`"));
      ok = false;
    }
  }
  let steps: Option<Vec<DeployStep>> = items
    .iter()
    .map(|item| deploy_step(cx, item))
    .collect::<Vec<_>>()
    .into_iter()
    .collect();
  steps.filter(|_| ok)
}

fn deploy_step(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<DeployStep> {
  let mut f = n.table(cx)?;
  let step = f.require(cx, "name").and_then(|n| name(cx, &n, "a step name"));
  let code = one_of(cx, n, f.get("code"), f.get("code-file"), "code").and_then(|(inline, node)| {
    if inline {
      node.string(cx).map(Code::Inline)
    } else {
      relative_path(cx, &node).map(Code::File)
    }
  });
  let data = match (f.get("data"), f.get("data-file")) {
    (None, None) => Some(None),
    (Some(d), None) => json(cx, &d).map(|j| Some(Data::Inline(j))),
    (None, Some(d)) => relative_path(cx, &d).map(|p| Some(Data::File(p))),
    (Some(_), Some(d)) => {
      d.invalid(cx, "give `data` or `data-file`, not both");
      None
    },
  };
  let after = absent_or(cx, f.get("after"), Vec::new(), |cx, n| n.each(cx, |cx, n| n.string(cx)));
  let when = absent_or(cx, f.get("when"), When::Once, when);
  let chains = absent_or(cx, f.get("chains"), Chains::All, |cx, n| chains(cx, n, None));
  let check = absent_or(cx, f.get("check"), None, |cx, n| n.string(cx).map(Some));
  let signers = absent_or(cx, f.get("signers"), Vec::new(), |cx, n| n.each(cx, step_signer));
  f.finish(cx);
  Some(DeployStep {
    name: step?,
    code: code?,
    data: data?,
    after: after?,
    when: when?,
    chains: chains?,
    check: check?,
    signers: signers?,
  })
}

/// Exactly one of `<key>` and `<key>-file`; `true` for the inline one.
fn one_of<'a>(
  cx: &mut Cx<'_>,
  table: &Node<'_>,
  inline: Option<Node<'a>>,
  file: Option<Node<'a>>,
  key: &str,
) -> Option<(bool, Node<'a>)> {
  match (inline, file) {
    (Some(n), None) => Some((true, n)),
    (None, Some(n)) => Some((false, n)),
    (None, None) => {
      table.invalid(cx, format!("missing `{key}` or `{key}-file`"));
      None
    },
    (Some(_), Some(n)) => {
      n.invalid(cx, format!("give `{key}` or `{key}-file`, not both"));
      None
    },
  }
}

fn when(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<When> {
  match n.str(cx)? {
    "install" => Some(When::Install),
    "upgrade" => Some(When::Upgrade),
    "once" => Some(When::Once),
    "always" => Some(When::Always),
    _ => {
      n.invalid(cx, "expected install, upgrade, once or always");
      None
    },
  }
}

fn step_signer(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<StepSigner> {
  let mut f = n.table(cx)?;
  let signer = f.require(cx, "name").and_then(|n| name(cx, &n, "a signer name"));
  let caps = absent_or(cx, f.get("caps"), Vec::new(), |cx, n| {
    n.each(cx, |cx, n| {
      let text = n.string(cx)?;
      match pactbox_api::SigCapability::parse(&text) {
        Ok(_) => Some(text),
        Err(e) => {
          n.invalid(cx, e);
          None
        },
      }
    })
  });
  f.finish(cx);
  Some(StepSigner {
    name: signer?,
    caps: caps?,
  })
}

/// `"all"` or a list of chain ids, checked against the network's chains
/// when the network is one Chainweb defines.
fn chains(cx: &mut Cx<'_>, n: &Node<'_>, version: Option<&ChainwebVersion>) -> Option<Chains> {
  if n.value().and_then(Value::as_str) == Some("all") {
    return Some(Chains::All);
  }
  if n.value().and_then(Value::as_array).is_none() {
    n.expected(cx, "\"all\" or a list of chain ids");
    return None;
  }
  let ids = n.each(cx, |cx, item| {
    let id = item.integer(cx)?;
    let chain = u32::try_from(id).ok().map(ChainId);
    match (chain, version) {
      (Some(c), Some(v)) if v.graph.contains(c) => Some(c),
      (Some(c), None) => Some(c),
      _ => {
        let range = version.map_or_else(
          || "a chain id, 0 or more".to_owned(),
          |v| format!("a chain id of {}, 0 to {}", v.name, v.graph.order().saturating_sub(1)),
        );
        item.invalid(cx, format!("expected {range}"));
        None
      },
    }
  })?;
  let mut unique = ids.clone();
  unique.sort_unstable();
  unique.dedup();
  if unique.len() != ids.len() {
    n.invalid(cx, "a chain is listed twice");
    return None;
  }
  Some(Chains::Only(ids))
}

/// What a network's entries refer to elsewhere in the manifest, for the
/// checks that need both; `None` where that part failed to decode.
struct References<'r> {
  keysets: Option<&'r BTreeMap<String, KeysetDecl>>,
  dependencies: Option<&'r BTreeMap<String, Dependency>>,
  deploy: Option<&'r Vec<DeployStep>>,
}

const DEV_ACCOUNTS: [&str; 10] = [
  "sender00", "sender01", "sender02", "sender03", "sender04", "sender05", "sender06", "sender07", "sender08",
  "sender09",
];

fn network(cx: &mut Cx<'_>, n: &Node<'_>, refs: &References<'_>) -> Option<Network> {
  let mut f = n.table(cx)?;
  let url = f.get("url");
  let network_id = f.get("network-id");
  let chains_node = f.get("chains");
  let genesis = f.get("genesis");
  let port = f.get("port");
  let mining = f.get("mining");
  let accounts = f.get("accounts");
  let packages = f.get("packages");
  let prelude = f.get("prelude");
  let indexer = f.get("indexer");
  let post_quantum = f.get("post-quantum");
  let namespace = f.require(cx, "namespace").and_then(|n| namespace_target(cx, &n, refs));
  let gas_payer_node = f.get("gas-payer");
  let gas_price = absent_or(cx, f.get("gas-price"), None, |cx, n| gas_price(cx, n).map(Some));
  let signers_node = f.get("signers");
  let bind = absent_or(cx, f.get("bind"), BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, _, n| namespace_target(cx, n, refs))
  });
  f.finish(cx);

  let local = url.is_none();
  let kind = if let Some(url) = url {
    let mut only_local = true;
    for (node, key) in [
      (genesis, "genesis"),
      (port, "port"),
      (mining, "mining"),
      (accounts, "accounts"),
      (packages, "packages"),
      (prelude, "prelude"),
      (indexer, "indexer"),
      (post_quantum, "post-quantum"),
    ] {
      only_local &= refuse(cx, node, &format!("only a local network has `{key}`")).is_some();
    }
    let remote = remote(cx, n, &url, network_id, chains_node, gas_payer_node.is_some());
    remote.filter(|_| only_local).map(NetworkKind::Remote)
  } else {
    let id = refuse(
      cx,
      network_id,
      "only a remote network, one with a `url`, has `network-id`",
    );
    let keys = LocalNodes {
      chains: chains_node,
      genesis,
      port,
      mining,
      accounts,
      packages,
      prelude,
      indexer,
      post_quantum,
    };
    local_network(cx, n, keys, refs)
      .filter(|_| id.is_some())
      .map(NetworkKind::Local)
  };

  let local_accounts: Option<&[LocalAccount]> = match &kind {
    Some(NetworkKind::Local(l)) => Some(&l.accounts),
    Some(NetworkKind::Remote(_)) => Some(&[]),
    None => None,
  };
  let signers = absent_or(cx, signers_node, BTreeMap::new(), |cx, n| {
    n.entries(cx, |cx, key, n| {
      checked_name(cx, n, key, "a signer name")?;
      signer(cx, n, local, local_accounts)
    })
  })?;
  let gas_payer = absent_or(cx, gas_payer_node, None, |cx, n| gas_payer(cx, n, &signers).map(Some))?;
  check_signers(cx, n, &signers, refs);
  Some(Network {
    kind: kind?,
    namespace: namespace?,
    gas_payer,
    gas_price: gas_price?,
    signers,
    bind: bind?,
  })
}

fn remote(
  cx: &mut Cx<'_>,
  n: &Node<'_>,
  url: &Node<'_>,
  network_id: Option<Node<'_>>,
  chains_node: Option<Node<'_>>,
  has_gas_payer: bool,
) -> Option<RemoteNetwork> {
  let url_text = url.str(cx).and_then(|u| {
    if u.starts_with("https://") || u.starts_with("http://") {
      Some(u.to_owned())
    } else {
      url.invalid(cx, "expected an http:// or https:// URL");
      None
    }
  });
  let network_id = if let Some(id) = network_id {
    id.str(cx).and_then(|s| {
      if s.is_empty() {
        id.invalid(cx, "expected the network's id, such as testnet06");
        None
      } else {
        Some(s.to_owned())
      }
    })
  } else {
    n.invalid(cx, "missing `network-id`, which the network's commands carry");
    None
  };
  let version = network_id.as_deref().and_then(ChainwebVersion::by_name);
  let chains = absent_or(cx, chains_node, Chains::All, |cx, c| chains(cx, c, version.as_ref()));
  if !has_gas_payer {
    n.invalid(cx, "missing `gas-payer`: deploys to a remote network pay for gas");
    return None;
  }
  Some(RemoteNetwork {
    url: url_text?,
    network_id: network_id?,
    chains: chains?,
  })
}

/// The keys only a local network has, read from its table.
struct LocalNodes<'a> {
  chains: Option<Node<'a>>,
  genesis: Option<Node<'a>>,
  port: Option<Node<'a>>,
  mining: Option<Node<'a>>,
  accounts: Option<Node<'a>>,
  packages: Option<Node<'a>>,
  prelude: Option<Node<'a>>,
  indexer: Option<Node<'a>>,
  post_quantum: Option<Node<'a>>,
}

fn local_network(cx: &mut Cx<'_>, n: &Node<'_>, keys: LocalNodes<'_>, refs: &References<'_>) -> Option<LocalNetwork> {
  let LocalNodes {
    chains,
    genesis,
    port,
    mining,
    accounts,
    packages,
    prelude,
    indexer,
    post_quantum,
  } = keys;
  let graph = if let Some(c) = chains {
    graph(cx, &c)
  } else {
    n.invalid(
      cx,
      "missing `chains`, the local network's chain graph, or `url` for a remote network",
    );
    None
  };
  let genesis = absent_or(cx, genesis, Genesis::Development, |cx, n| {
    if n.str(cx)? == "development" {
      Some(Genesis::Development)
    } else {
      n.invalid(cx, "expected development, Chainweb's development genesis");
      None
    }
  });
  let port = absent_or(cx, port, LOCAL_PORT, |cx, n| {
    let p = n.integer(cx)?;
    let port = u16::try_from(p).ok();
    if port.is_none() {
      n.invalid(cx, "expected a TCP port, 0 to 65535");
    }
    port
  });
  let mining = absent_or(cx, mining, Mining::OnDemand, |cx, n| match n.str(cx)? {
    "on-demand" => Some(Mining::OnDemand),
    "manual" => Some(Mining::Manual),
    _ => {
      n.invalid(cx, "expected on-demand or manual");
      None
    },
  });
  let post_quantum = absent_or(cx, post_quantum, false, boolean);
  let accounts = absent_or(cx, accounts, Vec::new(), |cx, n| local_accounts(cx, n, post_quantum));
  let packages = absent_or(cx, packages, Vec::new(), |cx, n| {
    let items = n.array(cx)?;
    let mut out = Vec::new();
    let mut ok = true;
    for item in &items {
      let Some(p) = item.string(cx) else {
        ok = false;
        continue;
      };
      if refs.dependencies.is_some_and(|d| !d.contains_key(&p)) {
        item.invalid(cx, format!("`{p}` is not in [dependencies]"));
        ok = false;
      }
      out.push(p);
    }
    ok.then_some(out)
  });
  let prelude = absent_or(cx, prelude, true, boolean);
  let indexer = absent_or(cx, indexer, true, boolean);
  Some(LocalNetwork {
    chains: graph?,
    genesis: genesis?,
    port: port?,
    mining: mining?,
    accounts: accounts?,
    packages: packages?,
    prelude: prelude?,
    indexer: indexer?,
    post_quantum: post_quantum?,
  })
}

fn boolean(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<bool> {
  let b = n.value().and_then(Value::as_bool);
  if b.is_none() {
    n.expected(cx, "true or false");
  }
  b
}

/// A local network's own accounts; an SLH-DSA one only where
/// `post_quantum` (`None` where that did not decode, so it is not held
/// against them).
fn local_accounts(cx: &mut Cx<'_>, n: &Node<'_>, post_quantum: Option<bool>) -> Option<Vec<LocalAccount>> {
  let items = n.array(cx)?;
  let mut out: Vec<LocalAccount> = Vec::new();
  let mut ok = true;
  for item in &items {
    let Some(account) = local_account(cx, item) else {
      ok = false;
      continue;
    };
    if out.iter().any(|a| a.name == account.name) {
      item.invalid(cx, format!("`{}` is listed twice", account.name));
      ok = false;
    } else if DEV_ACCOUNTS.contains(&account.name.as_str()) {
      n.invalid(cx, format!("`{}` is a genesis account already", account.name));
      ok = false;
    } else if account.scheme != Scheme::Ed25519 && post_quantum == Some(false) {
      item.invalid(
        cx,
        format!(
          "`{}` is an {} account, which needs `post-quantum = true`",
          account.name,
          account.scheme.name()
        ),
      );
      ok = false;
    } else {
      out.push(account);
    }
  }
  ok.then_some(out)
}

fn graph(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<ChainGraph> {
  let spec = match n.value() {
    Some(Value::Integer(i)) => i.value().to_string(),
    Some(Value::String(s)) => s.value().clone(),
    _ => {
      n.expected(cx, "a number of chains or a graph name");
      return None;
    },
  };
  let graph = ChainGraph::parse(&spec);
  if graph.is_none() {
    n.invalid(
      cx,
      "expected 1, 2, 3, 10 or 20, or singleton, pair, triangle, petersen or twenty",
    );
  }
  graph
}

fn namespace_target(cx: &mut Cx<'_>, n: &Node<'_>, refs: &References<'_>) -> Option<NamespaceTarget> {
  if n.value().and_then(Value::as_str).is_some() {
    return namespace_name(cx, n).map(NamespaceTarget::Name);
  }
  if n.value().and_then(Value::as_inline_table).is_none() {
    n.expected(cx, "a namespace name or { principal = \"<keyset>\" }");
    return None;
  }
  let mut f = n.table(cx)?;
  let principal = f.require(cx, "principal");
  f.finish(cx);
  let principal = principal?;
  let keyset = principal.string(cx)?;
  if refs.keysets.is_some_and(|k| !k.contains_key(&keyset)) {
    principal.invalid(cx, format!("`{keyset}` is not in [keysets]"));
    return None;
  }
  Some(NamespaceTarget::Principal { keyset })
}

fn gas_price(cx: &mut Cx<'_>, n: &Node<'_>) -> Option<Decimal> {
  if matches!(n.value(), Some(Value::Float(_))) {
    n.invalid(
      cx,
      "a TOML float loses digits; write the price as a string, \"0.00000001\"",
    );
    return None;
  }
  let s = n.str(cx)?;
  match Decimal::parse(s) {
    Some(d) if !s.starts_with('-') && !d.is_zero() => Some(d),
    _ => {
      n.invalid(cx, "expected a positive decimal, \"0.00000001\"");
      None
    },
  }
}

/// `accounts` are the local network's own, `None` where they did not
/// decode, so a development account cannot be checked against them.
fn signer(cx: &mut Cx<'_>, n: &Node<'_>, local: bool, accounts: Option<&[LocalAccount]>) -> Option<SignerSource> {
  let mut f = n.table(cx)?;
  let keystore = f.get("keystore");
  let env = f.get("env");
  let external = f.get("external");
  let dev = f.get("dev");
  let public = f.get("public");
  f.finish(cx);
  let sources = [keystore.is_some(), env.is_some(), external.is_some(), dev.is_some()];
  if sources.iter().filter(|s| **s).count() != 1 {
    n.invalid(cx, "a signer has one of `keystore`, `env`, `external` or `dev`");
    return None;
  }
  if let Some(k) = keystore {
    refuse(cx, public, "a keystore key carries its own public key")?;
    return name(cx, &k, "a keystore key name").map(SignerSource::Keystore);
  }
  if let Some(e) = env {
    let var = e.str(cx)?;
    if var.is_empty() || !var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
      e.invalid(cx, "expected an environment variable name");
      return None;
    }
    let public = absent_or(cx, public, None, |cx, n| public_key(cx, n).map(Some))?;
    return Some(SignerSource::Env {
      var: var.to_owned(),
      public,
    });
  }
  if let Some(x) = external {
    let program = x.string(cx);
    let public = if let Some(p) = public {
      public_key(cx, &p)
    } else {
      n.invalid(cx, "missing `public`, the key the external signer signs with");
      None
    };
    return Some(SignerSource::External {
      program: program?,
      public: public?,
    });
  }
  let dev = dev?;
  refuse(cx, public, "a development account's key is known")?;
  let account = dev.string(cx)?;
  if !local {
    dev.invalid(cx, "a development account signs only on a local network");
    return None;
  }
  if !DEV_ACCOUNTS.contains(&account.as_str()) && accounts.is_some_and(|a| !a.iter().any(|a| a.name == account)) {
    dev.invalid(
      cx,
      format!("`{account}` is neither sender00 to sender09 nor one of this network's `accounts`"),
    );
    return None;
  }
  Some(SignerSource::Dev(account))
}

fn gas_payer(cx: &mut Cx<'_>, n: &Node<'_>, signers: &BTreeMap<String, SignerSource>) -> Option<GasPayer> {
  let mut f = n.table(cx)?;
  let account = f.require(cx, "account").and_then(|n| n.string(cx));
  let signer = f.require(cx, "signer").and_then(|s| {
    let name = s.string(cx)?;
    if !signers.contains_key(&name) {
      s.invalid(cx, format!("no signer `{name}` in this network's `signers`"));
      return None;
    }
    Some(name)
  });
  f.finish(cx);
  Some(GasPayer {
    account: account?,
    signer: signer?,
  })
}

/// Every signer a keyset or a deploy step names must have a key on every
/// network, or the same manifest would not deploy everywhere.
fn check_signers(cx: &mut Cx<'_>, n: &Node<'_>, signers: &BTreeMap<String, SignerSource>, refs: &References<'_>) {
  let mut missing: Vec<(String, String)> = Vec::new();
  for (keyset, decl) in refs.keysets.into_iter().flatten() {
    for key in &decl.keys {
      if !signers.contains_key(key) {
        missing.push((key.clone(), format!("keyset `{keyset}`")));
      }
    }
  }
  for step in refs.deploy.into_iter().flatten() {
    for s in &step.signers {
      if !signers.contains_key(&s.name) {
        missing.push((s.name.clone(), format!("deploy step `{}`", step.name)));
      }
    }
  }
  let path = join(&n.path, "signers");
  for (signer, by) in missing {
    cx.error(n.at, &path, format!("no signer `{signer}`, which {by} names"));
  }
}
