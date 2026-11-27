//! The deploy plan for one network: the steps the manifest and the
//! dependency graph imply, in order, with the keys that sign them
//! (`docs/plans/project-and-deploy.md` sections 2.1 to 2.3). Planning reads
//! no chain; what each step does on a chain is decided by the engine's
//! probes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::SigCapability;
use kda_pact_crypto::{blake2b_256, encode_base64url};
use kda_pact_ir::{Governance, ModuleData};
use kda_pact_num::Decimal;
use kda_pact_repl::check::{DiagnosticKind, Host, analyze};
use kda_pact_syntax::ast::{Item, SourceFile as Ast};
use kda_pact_syntax::{Entry, parse};
use kda_pact_value::{KeySet, KeySetPredicate, ModuleName, PactValue, Text};

use crate::files::ProjectFiles;
use crate::keys::{DevAccount, KeyRing};
use crate::manifest::{Chains, NamespaceTarget, Network, NetworkKind, Predicate, When};

/// The development network's genesis account that administers `ns`, pays
/// for local deploys by default and funds the project's accounts.
const DEV_ADMIN: &str = "sender00";
/// Chainweb's per-block gas limit, the most one transaction can use.
pub const BLOCK_GAS_LIMIT: u64 = 150_000;
/// Chainweb's least gas price.
const MIN_GAS_PRICE: &str = "0.00000001";
/// What each project account is funded with at `pact dev` start.
pub const DEV_FUNDING: &str = "1000.0";

#[derive(Clone, Debug, Default)]
pub struct PlanOptions {
  /// Redefine an existing principal namespace whose user guard is not the
  /// project's keyset.
  pub accept_namespace_change: bool,
  /// `once` steps to run again although they ran with other code or data.
  pub rerun: Vec<String>,
  /// Modules whose upgrade may break their callers.
  pub accept_breaking: Vec<String>,
  /// Gather the signatures of keys this process does not hold offline,
  /// rather than fail.
  pub offline_sign: bool,
}

#[derive(Clone, Debug)]
pub struct Plan {
  pub network: String,
  pub network_id: String,
  pub local: bool,
  pub chains: Vec<ChainId>,
  /// The home namespace the sources are written against.
  pub home: String,
  pub target: NamespaceTarget,
  /// Each declared keyset with this network's keys, by role.
  pub keysets: BTreeMap<String, KeySet>,
  pub gas: GasPayment,
  /// The development `ns` administrator, on a local network.
  pub ns_admin: Option<String>,
  pub upgrade_key: String,
  pub options: PlanOptions,
  pub steps: Vec<Step>,
}

#[derive(Clone, Debug)]
pub struct GasPayment {
  pub account: String,
  pub public: String,
  pub price: Decimal,
}

#[derive(Clone, Debug)]
pub struct Step {
  pub name: String,
  pub chains: Vec<ChainId>,
  /// What the step sends, so that a step that ran can be told from one
  /// that changed since.
  pub digest: String,
  pub kind: StepKind,
}

#[derive(Clone, Debug)]
pub enum StepKind {
  /// Make the target namespace exist with the project's guards.
  Namespace,
  Keyset {
    role: String,
  },
  /// Fund a project account on a local network.
  Fund {
    account: String,
    public: String,
  },
  File(FileStep),
  Transaction(TxStep),
}

#[derive(Clone, Debug)]
pub struct FileStep {
  pub path: String,
  pub text: String,
  /// The modules and interfaces it defines, in source order.
  pub forms: Vec<Form>,
  /// `[[deploy]]` code appended when the file is installed or upgraded.
  pub on_install: Vec<String>,
  pub on_upgrade: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Form {
  /// The full name, `ns.module`.
  pub name: String,
  pub interface: bool,
  pub governance: Option<Governance>,
  /// The form's text, which is what `describe-module` returns as `code`.
  pub code: String,
}

#[derive(Clone, Debug)]
pub struct TxStep {
  pub code: String,
  pub data: PactValue,
  pub when: When,
  pub check: Option<String>,
  /// Each signer's public key and the capabilities it is scoped to; none
  /// is an unscoped signature.
  pub signers: Vec<(String, Vec<SigCapability>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
  NoNetwork(String),
  /// A network id Chainweb does not define, with no chains given.
  UnknownChains(String),
  NoGasPayer(String),
  /// A signer a step needs has no key on this network.
  NoSigner(String),
  /// A file that does not parse or lower: the check's text.
  Source(String),
  Cycle(Vec<String>),
  /// The sources go to a namespace other than their home: that is the
  /// compiler's namespace binding.
  NeedsBinding {
    home: String,
    target: String,
  },
  NoModule {
    step: String,
    module: String,
  },
  Capability {
    step: String,
    message: String,
  },
  Data {
    step: String,
  },
  NotOnNetwork {
    step: String,
    chain: ChainId,
  },
}

impl fmt::Display for PlanError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NoNetwork(n) => write!(f, "pact.toml has no network `{n}`"),
      Self::UnknownChains(id) => write!(
        f,
        "Chainweb defines no network `{id}`; list the chains to deploy to in `chains`"
      ),
      Self::NoGasPayer(n) => write!(f, "network `{n}` has no `gas-payer`"),
      Self::NoSigner(s) => write!(f, "no key for signer `{s}` on this network"),
      Self::Source(e) => write!(f, "{e}"),
      Self::Cycle(files) => write!(
        f,
        "contract files depend on each other in a cycle: {}",
        files.join(" -> ")
      ),
      Self::NeedsBinding { home, target } => write!(
        f,
        "the sources are written in namespace `{home}`; deploying them under `{target}` needs the compiler's namespace binding, which kda-pact-packages provides"
      ),
      Self::NoModule { step, module } => {
        write!(f, "deploy step `{step}` follows `{module}`, which no contract defines")
      },
      Self::Capability { step, message } => write!(f, "deploy step `{step}`: {message}"),
      Self::Data { step } => write!(f, "deploy step `{step}`: its data is not Pact message data"),
      Self::NotOnNetwork { step, chain } => write!(f, "deploy step `{step}`: chain {chain} is not deployed to"),
    }
  }
}

impl std::error::Error for PlanError {}

struct NoHost;

impl Host for NoHost {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

/// A digest of what a step sends.
fn digest(parts: &[&str]) -> String {
  let joined = parts.join("\0");
  encode_base64url(&blake2b_256(joined.as_bytes()))
}

impl Plan {
  /// Plans deploying `project` to its network `network`, signing with
  /// `keys`.
  ///
  /// # Errors
  ///
  /// The network or a key missing, a contract that does not lower, a
  /// dependency cycle, a deploy step that names nothing, or sources that
  /// need a namespace binding.
  pub fn build(project: &ProjectFiles, network: &str, keys: &KeyRing, options: PlanOptions) -> Result<Self, PlanError> {
    let manifest = &project.manifest;
    let Some(config) = manifest.project.as_ref() else {
      return Err(PlanError::Source("pact.toml has no [project]".to_owned()));
    };
    let net = manifest
      .networks
      .get(network)
      .ok_or_else(|| PlanError::NoNetwork(network.to_owned()))?;
    let (local, network_id, chains) = network_chains(net)?;
    let keysets = keysets(project, keys)?;
    let gas = gas_payment(net, network, local, keys)?;
    let bound = matches!(&net.namespace, NamespaceTarget::Name(n) if *n == config.namespace);
    if !bound && !project.contracts.is_empty() {
      return Err(PlanError::NeedsBinding {
        home: config.namespace.clone(),
        target: match &net.namespace {
          NamespaceTarget::Name(n) => n.clone(),
          NamespaceTarget::Principal { keyset } => format!("the principal namespace of keyset `{keyset}`"),
        },
      });
    }

    let mut steps = vec![Step {
      name: "namespace".to_owned(),
      chains: chains.clone(),
      digest: digest(&[&format!("{:?}", net.namespace)]),
      kind: StepKind::Namespace,
    }];
    for (role, set) in &keysets {
      let keys: Vec<&str> = set.keys.iter().map(|k| &**k).collect();
      steps.push(Step {
        name: format!("keyset {role}"),
        chains: chains.clone(),
        digest: digest(&[role, &keys.join(","), &set.predicate.render()]),
        kind: StepKind::Keyset { role: role.clone() },
      });
    }
    if let NetworkKind::Local(l) = &net.kind {
      for name in &l.accounts {
        let account = DevAccount::project(&config.name, name);
        steps.push(Step {
          name: format!("fund {name}"),
          chains: chains.clone(),
          digest: digest(&[&account.account, DEV_FUNDING]),
          kind: StepKind::Fund {
            account: account.account,
            public: account.public,
          },
        });
      }
    }
    let mut files = file_steps(project)?;
    let transactions = deploy_steps(project, &config.namespace, &chains, keys, &mut files)?;
    for file in files {
      let mut parts = vec![file.text.as_str()];
      parts.extend(file.on_install.iter().map(String::as_str));
      parts.push("\0upgrade");
      parts.extend(file.on_upgrade.iter().map(String::as_str));
      steps.push(Step {
        name: file.path.clone(),
        chains: chains.clone(),
        digest: digest(&parts),
        kind: StepKind::File(file),
      });
    }
    steps.extend(transactions);
    Ok(Self {
      network: network.to_owned(),
      network_id,
      local,
      chains,
      home: config.namespace.clone(),
      target: net.namespace.clone(),
      keysets,
      gas,
      ns_admin: local
        .then(|| DevAccount::genesis(DEV_ADMIN).map(|a| a.public))
        .flatten(),
      upgrade_key: config.upgrade_key.clone(),
      options,
      steps,
    })
  }

  /// The project's keyset with role `role`.
  #[must_use]
  pub fn keyset(&self, role: &str) -> Option<&KeySet> {
    self.keysets.get(role)
  }
}

fn public(keys: &KeyRing, signer: &str) -> Result<String, PlanError> {
  keys
    .public(signer)
    .map(str::to_owned)
    .ok_or_else(|| PlanError::NoSigner(signer.to_owned()))
}

/// Each declared keyset with the network's keys.
fn keysets(project: &ProjectFiles, keys: &KeyRing) -> Result<BTreeMap<String, KeySet>, PlanError> {
  let mut out = BTreeMap::new();
  for (role, decl) in &project.manifest.keysets {
    let mut set = BTreeSet::new();
    for signer in &decl.keys {
      set.insert(Text::from(public(keys, signer)?));
    }
    out.insert(
      role.clone(),
      KeySet {
        keys: set,
        predicate: predicate(&decl.pred),
      },
    );
  }
  Ok(out)
}

fn gas_payment(net: &Network, network: &str, local: bool, keys: &KeyRing) -> Result<GasPayment, PlanError> {
  match &net.gas_payer {
    Some(g) => Ok(GasPayment {
      account: g.account.clone(),
      public: public(keys, &g.signer)?,
      price: gas_price(net),
    }),
    None if local => {
      let admin = DevAccount::genesis(DEV_ADMIN).ok_or_else(|| PlanError::NoSigner(DEV_ADMIN.to_owned()))?;
      Ok(GasPayment {
        account: admin.account,
        public: admin.public,
        price: gas_price(net),
      })
    },
    None => Err(PlanError::NoGasPayer(network.to_owned())),
  }
}

/// The `[[deploy]]` steps: `install` and `upgrade` ones joined to the file
/// whose module they follow, the rest as transactions after every file.
fn deploy_steps(
  project: &ProjectFiles,
  home: &str,
  chains: &[ChainId],
  keys: &KeyRing,
  files: &mut [FileStep],
) -> Result<Vec<Step>, PlanError> {
  let mut out = Vec::new();
  for step in &project.manifest.deploy {
    let (code, data) = project.steps.get(&step.name).cloned().unwrap_or_default();
    if matches!(step.when, When::Install | When::Upgrade) {
      let module = step.after.first().cloned().unwrap_or_default();
      let full = qualified(&module, home);
      let Some(file) = files
        .iter_mut()
        .find(|f| f.forms.iter().any(|m| m.name == full || m.name == module))
      else {
        return Err(PlanError::NoModule {
          step: step.name.clone(),
          module,
        });
      };
      if step.when == When::Install {
        file.on_install.push(code);
      } else {
        file.on_upgrade.push(code);
      }
      continue;
    }
    let data_value = match &data {
      None => PactValue::Object(Arc::default()),
      Some(j) => PactValue::from_json(j).ok_or_else(|| PlanError::Data {
        step: step.name.clone(),
      })?,
    };
    let step_chains = match &step.chains {
      Chains::All => chains.to_vec(),
      Chains::Only(only) => {
        if let Some(c) = only.iter().find(|c| !chains.contains(c)) {
          return Err(PlanError::NotOnNetwork {
            step: step.name.clone(),
            chain: *c,
          });
        }
        only.clone()
      },
    };
    let mut signers = Vec::new();
    for s in &step.signers {
      let caps = s
        .caps
        .iter()
        .map(|c| {
          SigCapability::parse(c).map_err(|message| PlanError::Capability {
            step: step.name.clone(),
            message,
          })
        })
        .collect::<Result<Vec<_>, _>>()?;
      signers.push((public(keys, &s.name)?, caps));
    }
    let signer_text: Vec<String> = step
      .signers
      .iter()
      .map(|s| format!("{} {}", s.name, s.caps.join(" ")))
      .collect();
    let data_text = data
      .as_ref()
      .map(kda_pact_value::json::Json::encode)
      .unwrap_or_default();
    out.push(Step {
      name: step.name.clone(),
      chains: step_chains,
      digest: digest(&[&code, &data_text, &signer_text.join(","), &format!("{:?}", step.when)]),
      kind: StepKind::Transaction(TxStep {
        code,
        data: data_value,
        when: step.when,
        check: step.check.clone(),
        signers,
      }),
    });
  }
  Ok(out)
}

fn qualified(module: &str, home: &str) -> String {
  if module.contains('.') {
    module.to_owned()
  } else {
    format!("{home}.{module}")
  }
}

fn gas_price(net: &Network) -> Decimal {
  net
    .gas_price
    .clone()
    .or_else(|| Decimal::parse(MIN_GAS_PRICE))
    .unwrap_or_else(|| Decimal::from_integer(kda_pact_num::Integer::from(0)))
}

fn predicate(p: &Predicate) -> KeySetPredicate {
  KeySetPredicate::parse(p.name()).unwrap_or(KeySetPredicate::KeysAll)
}

/// Whether the network is local, its id, and the chains the deploy goes
/// to.
fn network_chains(net: &Network) -> Result<(bool, String, Vec<ChainId>), PlanError> {
  match &net.kind {
    NetworkKind::Local(l) => Ok((true, "development".to_owned(), l.chains.chains().collect())),
    NetworkKind::Remote(r) => {
      let chains = match &r.chains {
        Chains::Only(c) => c.clone(),
        Chains::All => ChainwebVersion::by_name(&r.network_id)
          .ok_or_else(|| PlanError::UnknownChains(r.network_id.clone()))?
          .graph
          .chains()
          .collect(),
      };
      Ok((false, r.network_id.clone(), chains))
    },
  }
}

/// Each contract file lowered on its own, its modules found and the files
/// ordered so each comes after the files defining what it uses.
fn file_steps(project: &ProjectFiles) -> Result<Vec<FileStep>, PlanError> {
  let mut analysed = Vec::new();
  for file in &project.contracts {
    let analysis = analyze(&file.path, &file.text, &NoHost);
    if let Some(d) = analysis
      .diagnostics
      .iter()
      .find(|d| matches!(d.kind, DiagnosticKind::Syntax | DiagnosticKind::Lowering(_)))
    {
      return Err(PlanError::Source(format!(
        "{}:{}:{}: {}",
        file.path, d.span.start.line, d.span.start.col, d.message
      )));
    }
    let parsed = parse(&file.text, Entry::Program);
    let codes: Vec<String> = Ast::new(&file.text, &parsed)
      .items()
      .filter_map(|item| match item {
        Item::Module(m) => Some(m.0.text().to_owned()),
        Item::Interface(i) => Some(i.0.text().to_owned()),
        _ => None,
      })
      .collect();
    let forms: Vec<Form> = analysis
      .modules
      .iter()
      .zip(codes)
      .map(|(m, code)| Form {
        name: m.data.name().to_string(),
        interface: matches!(m.data, ModuleData::Interface(_)),
        governance: match &m.data {
          ModuleData::Module(module) => Some(module.governance.clone()),
          ModuleData::Interface(_) => None,
        },
        code,
      })
      .collect();
    let uses: Vec<String> = analysis.external.iter().map(|(n, _)| n.to_string()).collect();
    analysed.push((
      FileStep {
        path: file.path.clone(),
        text: file.text.clone(),
        forms,
        on_install: Vec::new(),
        on_upgrade: Vec::new(),
      },
      uses,
    ));
  }
  order(analysed)
}

/// Kahn's sort over files, ties broken by path, so the order is the same
/// on every run.
fn order(files: Vec<(FileStep, Vec<String>)>) -> Result<Vec<FileStep>, PlanError> {
  let definer: BTreeMap<&str, usize> = files
    .iter()
    .enumerate()
    .flat_map(|(i, (f, _))| f.forms.iter().map(move |m| (m.name.as_str(), i)))
    .collect();
  let deps: Vec<BTreeSet<usize>> = files
    .iter()
    .enumerate()
    .map(|(i, (_, uses))| {
      uses
        .iter()
        .filter_map(|u| definer.get(u.as_str()).copied())
        .filter(|d| *d != i)
        .collect()
    })
    .collect();
  let mut done: Vec<usize> = Vec::new();
  let mut left: BTreeSet<usize> = (0..files.len()).collect();
  while !left.is_empty() {
    let Some(&next) = left.iter().find(|i| deps[**i].iter().all(|d| done.contains(d))) else {
      let mut cycle: Vec<String> = left.iter().map(|i| files[*i].0.path.clone()).collect();
      cycle.sort();
      return Err(PlanError::Cycle(cycle));
    };
    left.remove(&next);
    done.push(next);
  }
  let mut slots: Vec<Option<FileStep>> = files.into_iter().map(|(f, _)| Some(f)).collect();
  Ok(done.into_iter().filter_map(|i| slots[i].take()).collect())
}
