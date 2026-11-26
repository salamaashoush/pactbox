//! The workloads: each is setup transactions run once, then operations of
//! one or more transactions each. Every operation is signed up front, so a
//! driver only submits.

use std::fmt::Write;
use std::path::Path;

use kda_pact_num::Decimal;
use kda_pact_value::PactValue;

use crate::fixtures::{self, pact_tests, read};
use crate::keys::Key;
use crate::node::{Backend, Gas, Node};
use crate::request::{Cap, Request, Signing, Tx, keyset_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
  /// `1` through `/local`: the fixed cost of a request.
  Unit,
  /// `coin.transfer` between funded accounts, signed and scoped to
  /// `coin.TRANSFER`.
  CoinTransfer,
  /// `coin.get-balance` through `/local`.
  CoinBalance,
  /// Deploying coin-v5 through `/local`, which rolls it back.
  DeployCoin,
  /// `marmalade-v2.ledger.mint` of a token with no policies.
  MarmaladeMint,
  /// `marmalade-v2.ledger.transfer` between two accounts.
  MarmaladeTransfer,
  /// Deploying the latest version of each mainnet module of chain 0 that
  /// deploys on its own, through `/local`.
  DeployCorpus,
  /// A three-step defpact: the exec and two continuations.
  Defpact,
  /// `enforce-guard` of a five-key keyset, signed by all five keys.
  Keyset,
  /// `map`, `filter` and `fold` over 10,000 integers.
  LoopList,
  /// `format`, `int-to-str` and `take` over 2,000 integers.
  LoopString,
  /// Decimal multiply, divide and round over 5,000 steps.
  LoopDecimal,
  /// Object construction and field access over 5,000 steps.
  LoopObject,
  /// 5,000 calls of a module's typed defun from a lambda.
  LoopDefun,
}

impl Workload {
  pub const ALL: [Self; 14] = [
    Self::Unit,
    Self::CoinTransfer,
    Self::CoinBalance,
    Self::DeployCoin,
    Self::MarmaladeMint,
    Self::MarmaladeTransfer,
    Self::DeployCorpus,
    Self::Defpact,
    Self::Keyset,
    Self::LoopList,
    Self::LoopString,
    Self::LoopDecimal,
    Self::LoopObject,
    Self::LoopDefun,
  ];

  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Unit => "unit",
      Self::CoinTransfer => "coin-transfer",
      Self::CoinBalance => "coin-balance",
      Self::DeployCoin => "deploy-coin",
      Self::MarmaladeMint => "marmalade-mint",
      Self::MarmaladeTransfer => "marmalade-transfer",
      Self::DeployCorpus => "deploy-corpus",
      Self::Defpact => "defpact",
      Self::Keyset => "keyset",
      Self::LoopList => "loop-list",
      Self::LoopString => "loop-string",
      Self::LoopDecimal => "loop-decimal",
      Self::LoopObject => "loop-object",
      Self::LoopDefun => "loop-defun",
    }
  }

  #[must_use]
  pub fn by_name(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|w| w.name() == name)
  }

  /// How many operations a run does unless told otherwise.
  #[must_use]
  pub fn default_ops(self) -> usize {
    match self {
      Self::Unit
      | Self::CoinTransfer
      | Self::CoinBalance
      | Self::MarmaladeMint
      | Self::MarmaladeTransfer
      | Self::Keyset => 2000,
      Self::Defpact => 600,
      Self::DeployCoin => 300,
      Self::DeployCorpus => 0,
      Self::LoopList | Self::LoopString | Self::LoopDecimal | Self::LoopObject | Self::LoopDefun => 100,
    }
  }

  /// Signs the workload's setup and `ops` operations (for
  /// [`Workload::DeployCorpus`], one per module, cycling when `ops` is
  /// larger and all of them when it is 0).
  ///
  /// # Errors
  ///
  /// A fixture that cannot be read, or setup that fails on our node.
  pub fn prepare(self, ops: usize, run: &str) -> Result<Prepared, String> {
    let mut s = Signing::new(format!("{run}-{}", self.name()));
    let mut p = Prepared {
      workload: self,
      setup: Vec::new(),
      ops: Vec::new(),
    };
    match self {
      Self::CoinTransfer | Self::CoinBalance | Self::DeployCoin => coin(self, ops, &mut s, &mut p)?,
      Self::MarmaladeMint | Self::MarmaladeTransfer => marmalade(self, ops, &mut s, &mut p)?,
      Self::DeployCorpus => corpus(ops, &mut s, &mut p)?,
      Self::Defpact => defpact(ops, &mut s, &mut p)?,
      Self::Unit => {
        for _ in 0..ops {
          p.ops.push(vec![s.sign(Tx::exec("1").local())?]);
        }
      },
      Self::Keyset => {
        let keys: Vec<Key> = (0..5).map(|i| Key::derive(&format!("keyset-{i}"))).collect();
        let refs: Vec<&Key> = keys.iter().collect();
        let ks = format!("{{\"ks\":{}}}", keyset_json(&refs));
        for _ in 0..ops {
          let mut tx = Tx::exec("(enforce-guard (read-keyset 'ks))").data(ks.clone()).local();
          for k in &keys {
            tx = tx.signer(k, Vec::new());
          }
          p.ops.push(vec![s.sign(tx)?]);
        }
      },
      Self::LoopList | Self::LoopString | Self::LoopDecimal | Self::LoopObject | Self::LoopDefun => {
        if self == Self::LoopDefun {
          p.setup.push(s.sign(Tx::exec(
            "(module bench G (defcap G () true) (defun sq:integer (x:integer) (+ (* x x) 1)))",
          ))?);
        }
        let code = match self {
          Self::LoopList => {
            "(fold (+) 0 (map (lambda (x) (* x 3)) (filter (lambda (x) (= 0 (mod x 2))) (enumerate 1 10000))))"
          },
          Self::LoopString => {
            "(length (concat (map (lambda (x) (take 6 (format \"{}:{}\" [x (int-to-str 16 x)]))) (enumerate 1 2000))))"
          },
          Self::LoopDecimal => {
            "(fold (lambda (a x) (round (+ (* a 1.000001) (/ (dec x) 7.0)) 12)) 0.0 (enumerate 1 5000))"
          },
          Self::LoopObject => "(fold (lambda (acc x) (+ acc (at 'b {'a: x, 'b: (* x 2)}))) 0 (enumerate 1 5000))",
          _ => "(fold (lambda (a x) (+ a (bench.sq x))) 0 (enumerate 1 5000))",
        };
        for _ in 0..ops {
          p.ops.push(vec![s.sign(Tx::exec(code).local())?]);
        }
      },
    }
    Ok(p)
  }
}

/// A workload's signed commands.
#[derive(Debug)]
pub struct Prepared {
  pub workload: Workload,
  pub setup: Vec<Request>,
  /// One entry per operation, its commands in order.
  pub ops: Vec<Vec<Request>>,
}

impl Prepared {
  /// A node with the setup run.
  ///
  /// # Errors
  ///
  /// A setup command that fails.
  pub fn node(&self, backend: Backend, gas: Gas) -> Result<Node, String> {
    let mut node = Node::new(backend, gas)?;
    for r in &self.setup {
      let out = node.submit(&r.json, r.tx.endpoint);
      if !out.ok {
        return Err(format!("{} setup failed: {}", self.workload.name(), out.json));
      }
    }
    Ok(node)
  }

  /// Runs operation `i` on `node`.
  ///
  /// # Errors
  ///
  /// A command of the operation that fails.
  pub fn run_op(&self, node: &mut Node, i: usize) -> Result<(), String> {
    for r in &self.ops[i] {
      let out = node.submit(&r.json, r.tx.endpoint);
      if !out.ok {
        return Err(format!("{} op {i} failed: {}", self.workload.name(), out.json));
      }
    }
    Ok(())
  }
}

fn file(rel: &str) -> Result<String, String> {
  read(&pact_tests().join(rel))
}

fn amount(text: &str) -> Result<PactValue, String> {
  Decimal::parse(text)
    .map(PactValue::Decimal)
    .ok_or_else(|| format!("decimal {text}"))
}

fn string(s: &str) -> PactValue {
  PactValue::String(s.into())
}

const COIN_ACCOUNTS: usize = 8;

fn coin(w: Workload, ops: usize, s: &mut Signing, p: &mut Prepared) -> Result<(), String> {
  p.setup.push(s.sign(Tx::exec(file("coin-v5/fungible-v2.pact")?))?);
  p.setup
    .push(s.sign(Tx::exec(file("coin-v5/fungible-xchain-v1.pact")?))?);
  let coin = file("coin-v5/coin-v5.pact")?;
  if w == Workload::DeployCoin {
    for _ in 0..ops {
      p.ops.push(vec![s.sign(Tx::exec(coin.clone()).local())?]);
    }
    return Ok(());
  }
  let keys: Vec<Key> = (0..COIN_ACCOUNTS).map(|i| Key::derive(&format!("coin-{i}"))).collect();
  let name = |i: usize| format!("account-{i}");
  let mut genesis = coin;
  genesis.push_str("\n(create-table coin.coin-table)\n(create-table coin.allocation-table)\n");
  let mut ks = Vec::new();
  for (i, k) in keys.iter().enumerate() {
    let _ = writeln!(
      genesis,
      "(with-capability (coin.COINBASE) (coin.coinbase \"{}\" (read-keyset 'ks{i}) 1000000.0))",
      name(i)
    );
    ks.push(format!("\"ks{i}\":{}", keyset_json(&[k])));
  }
  p.setup
    .push(s.sign(Tx::exec(genesis).data(format!("{{{}}}", ks.join(","))))?);
  for i in 0..ops {
    let (from, to) = (i % COIN_ACCOUNTS, (i + 1) % COIN_ACCOUNTS);
    let tx = if w == Workload::CoinTransfer {
      Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.0)", name(from), name(to))).signer(
        &keys[from],
        vec![Cap::new(
          "coin.TRANSFER",
          vec![string(&name(from)), string(&name(to)), amount("1.0")?],
        )],
      )
    } else {
      Tx::exec(format!("(coin.get-balance \"{}\")", name(from))).local()
    };
    p.ops.push(vec![s.sign(tx)?]);
  }
  Ok(())
}

fn marmalade_setup(s: &mut Signing, p: &mut Prepared, admins: &[Key; 3]) -> Result<(), String> {
  let m = |rel: &str| file(&format!("marmalade/pact/{rel}"));
  let refs: Vec<&Key> = admins.iter().collect();
  let signed = |tx: Tx| admins.iter().fold(tx, |tx, k| tx.signer(k, Vec::new()));
  let empty = "{\"keys\":[],\"pred\":\"keys-all\"}";
  let root = format!("{{\"ns-admin-keyset\":{empty},\"ns-genesis-keyset\":{empty},\"ns-operate-keyset\":{empty}}}");
  for f in [
    "root/fungible-v2.pact",
    "root/fungible-xchain-v1.pact",
    "root/coin.pact",
    "root/gas-payer-v1.pact",
    "root/ns.pact",
  ] {
    p.setup.push(s.sign(Tx::exec(m(f)?).data(root.clone()))?);
  }
  let ks = keyset_json(&refs);
  let kip = format!("{{\"ns\":\"kip\",\"upgrade\":false,\"ks\":{ks}}}");
  p.setup.push(s.sign(signed(
    Tx::exec("(define-namespace 'kip (read-keyset 'ks) (read-keyset 'ks)) (define-namespace 'util (read-keyset 'ks) (read-keyset 'ks))").data(kip.clone()),
  ))?);
  for f in [
    "kip/account-protocols-v1.pact",
    "kip/manifest.pact",
    "kip/token-policy-v2.pact",
    "kip/updatable-uri-policy-v1.pact",
    "kip/poly-fungible-v3.pact",
    "util/fungible-util.pact",
    "util/guards1.pact",
  ] {
    p.setup.push(s.sign(signed(Tx::exec(m(f)?).data(kip.clone())))?);
  }
  let ns_data = |upgrade: &str| {
    format!(
      "{{\"ns\":\"marmalade-v2\",\"marmalade-admin\":{ks},\"marmalade-user\":{ks},\
       \"marmalade-v2.marmalade-contract-admin\":{ks},{upgrade}}}"
    )
  };
  let fresh = ns_data("\"upgrade\":false");
  for f in ["marmalade-ns/ns-marmalade.pact", "marmalade-ns/ns-contract-admin.pact"] {
    p.setup.push(s.sign(signed(Tx::exec(m(f)?).data(fresh.clone())))?);
  }
  for f in [
    "ledger/ledger.interface.pact",
    "ledger/ledger-v2.interface.pact",
    "policy-manager/sale.interface.pact",
    "policy-manager/policy-manager.pact",
    "ledger/ledger.pact",
    "marmalade-util/util-v1.pact",
    "concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact",
    "concrete-policies/royalty-policy/royalty-policy-v1.pact",
    "concrete-policies/collection-policy/collection-policy-v1.pact",
    "concrete-policies/guard-policy/guard-policy-v1.pact",
    "policy-manager/manager-init.pact",
  ] {
    p.setup.push(s.sign(signed(Tx::exec(m(f)?).data(fresh.clone())))?);
  }
  let upgrade = ns_data("\"upgrade\":true,\"upgrade_version_1\":true");
  for f in [
    "ledger/ledger.pact",
    "concrete-policies/guard-policy/guard-policy-v1.pact",
  ] {
    p.setup.push(s.sign(signed(Tx::exec(m(f)?).data(upgrade.clone())))?);
  }
  Ok(())
}

fn marmalade(w: Workload, ops: usize, s: &mut Signing, p: &mut Prepared) -> Result<(), String> {
  let admins = [
    Key::derive("marmalade-admin"),
    Key::derive("marmalade-user"),
    Key::derive("marmalade-contract-admin"),
  ];
  marmalade_setup(s, p, &admins)?;
  let creator = Key::derive("marmalade-creator");
  let holders = [Key::derive("marmalade-holder-0"), Key::derive("marmalade-holder-1")];
  let account = |k: &Key| format!("k:{}", k.public());
  let token_data = format!(
    "{{\"c-ks\":{},\"g0\":{},\"g1\":{}}}",
    keyset_json(&[&creator]),
    keyset_json(&[&holders[0]]),
    keyset_json(&[&holders[1]])
  );
  let token_id_code =
    "(marmalade-v2.ledger.create-token-id {'uri: \"bench-uri\", 'precision: 0, 'policies: []} (read-keyset 'c-ks))";
  let id_query = s.sign(Tx::exec(token_id_code).data(token_data.clone()).local())?;
  let mut scratch = p.node(Backend::Memory, Gas::Free)?;
  let out = scratch.submit(&id_query.json, id_query.tx.endpoint);
  let id = token_id(&out.json).ok_or_else(|| format!("token id: {}", out.json))?;
  p.setup.push(
    s.sign(
      Tx::exec(format!(
        "(marmalade-v2.ledger.create-token \"{id}\" 0 \"bench-uri\" [] (read-keyset 'c-ks))"
      ))
      .data(token_data.clone())
      .signer(&creator, Vec::new()),
    )?,
  );
  let mint = |s: &mut Signing, to: usize, amt: &str| -> Result<Request, String> {
    s.sign(
      Tx::exec(format!(
        "(marmalade-v2.ledger.mint \"{id}\" \"{}\" (read-keyset 'g{to}) {amt})",
        account(&holders[to])
      ))
      .data(token_data.clone())
      .signer(
        &creator,
        vec![Cap::new(
          "marmalade-v2.ledger.MINT",
          vec![string(&id), string(&account(&holders[to])), amount(amt)?],
        )],
      ),
    )
  };
  if w == Workload::MarmaladeMint {
    for i in 0..ops {
      p.ops.push(vec![mint(s, i % 2, "1.0")?]);
    }
    return Ok(());
  }
  p.setup.push(mint(s, 0, "1000000.0")?);
  p.setup.push(mint(s, 1, "1000000.0")?);
  for i in 0..ops {
    let (from, to) = (i % 2, (i + 1) % 2);
    let (sender, receiver) = (account(&holders[from]), account(&holders[to]));
    p.ops.push(vec![
      s.sign(
        Tx::exec(format!(
          "(marmalade-v2.ledger.transfer \"{id}\" \"{sender}\" \"{receiver}\" 1.0)"
        ))
        .signer(
          &holders[from],
          vec![Cap::new(
            "marmalade-v2.ledger.TRANSFER",
            vec![string(&id), string(&sender), string(&receiver), amount("1.0")?],
          )],
        ),
      )?,
    ]);
  }
  Ok(())
}

/// The string a successful result JSON carries as its data.
fn token_id(result: &str) -> Option<String> {
  let json = kda_pact_value::json::Json::parse(result)?;
  json.get("result")?.get("data")?.as_str().map(str::to_owned)
}

fn defpact(ops: usize, s: &mut Signing, p: &mut Prepared) -> Result<(), String> {
  p.setup.push(s.sign(Tx::exec(
    "(module pacts G (defcap G () true)
       (defpact p:integer (x:integer)
         (step (yield {'v: (+ x 1)}))
         (step (resume {'v := v} (yield {'v: (* v 2)})))
         (step (resume {'v := v} v))))",
  ))?);
  for i in 0..ops {
    let start = s.sign(Tx::exec(format!("(pacts.p {i})")))?;
    let id: kda_pact_value::Text = start.command.hash.to_text().into();
    let one = s.sign(Tx::cont(id.clone(), 1))?;
    let two = s.sign(Tx::cont(id, 2))?;
    p.ops.push(vec![start, one, two]);
  }
  Ok(())
}

/// The namespace a corpus file's module was deployed in, from its name
/// (`ns.module-height.pact`); none for a root module.
fn corpus_namespace(path: &Path) -> Option<String> {
  let stem = path.file_stem()?.to_str()?;
  let (name, _height) = stem.rsplit_once('-')?;
  name.rsplit_once('.').map(|(ns, _)| ns.to_owned())
}

fn corpus(ops: usize, s: &mut Signing, p: &mut Prepared) -> Result<(), String> {
  let admins = [
    Key::derive("marmalade-admin"),
    Key::derive("marmalade-user"),
    Key::derive("marmalade-contract-admin"),
  ];
  marmalade_setup(s, p, &admins)?;
  let files = fixtures::pact_files(&fixtures::corpus().join("0/latest"));
  let mut namespaces: Vec<String> = files.iter().filter_map(|f| corpus_namespace(f)).collect();
  namespaces.sort();
  namespaces.dedup();
  let ks = format!("{{\"ks\":{}}}", keyset_json(&[&admins[0]]));
  // ns.pact defines user, free and kadena; setup defines the rest.
  let mut define = String::new();
  for ns in namespaces
    .iter()
    .filter(|n| !matches!(n.as_str(), "kip" | "util" | "marmalade-v2" | "user" | "free" | "kadena"))
  {
    let _ = writeln!(
      define,
      "(define-namespace \"{ns}\" (read-keyset 'ks) (read-keyset 'ks))"
    );
  }
  p.setup
    .push(s.sign(Tx::exec(define).data(ks).signer(&admins[0], Vec::new()))?);
  let mut node = p.node(Backend::Memory, Gas::Free)?;
  let mut deployable = Vec::new();
  for f in &files {
    let Some(ns) = corpus_namespace(f) else { continue };
    let Ok(text) = read(f) else { continue };
    let r = s.sign(Tx::exec(format!("(namespace \"{ns}\")\n{text}")).local())?;
    if node.submit(&r.json, r.tx.endpoint).ok {
      deployable.push(r.tx);
    }
  }
  let n = if ops == 0 { deployable.len() } else { ops };
  for i in 0..n {
    if let Some(tx) = deployable.get(i % deployable.len().max(1)) {
      p.ops.push(vec![s.sign(tx.clone())?]);
    }
  }
  Ok(())
}
