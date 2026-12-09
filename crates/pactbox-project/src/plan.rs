//! The deploy plan for one network: the steps the manifest and the
//! dependency graph imply, in order, with the keys that sign them
//! (`docs/plans/project-and-deploy.md` sections 2.1 to 2.3). Planning reads
//! no chain; what each step does on a chain is decided by the engine's
//! probes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use pactbox_api::SigCapability;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::{blake2b_256, encode_base64url};
use pactbox_ir::{Governance, ModuleData};
use pactbox_num::Decimal;
use pactbox_syntax::ast::{Expr, Item, SourceFile as Ast, SyntaxToken};
use pactbox_syntax::{Entry, ParseOptions, parse, parse_with};
use pactbox_target::TargetId;
use pactbox_value::{KeySet, KeySetPredicate, PactValue, Text};

use crate::files::ProjectFiles;
use crate::keys::{DevAccount, KeyRing};
use crate::manifest::{
  Chains, Code, Data, DataSource, DeployStep, NamespaceTarget, Network, NetworkKind, Predicate, When,
};
use crate::target::TargetModules;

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
  /// The chains to deploy to in place of the network's own: those of the
  /// node the deploy goes to, when that node is not the network the
  /// manifest describes.
  pub chains: Option<Vec<ChainId>>,
}

#[derive(Clone, Debug)]
pub struct Plan {
  pub network: String,
  pub network_id: String,
  pub local: bool,
  /// Primary compilation target declared in `[project]`.
  pub project_target: TargetId,
  /// Resolved parser options from `[language]` and the project target.
  pub parse_options: ParseOptions,
  pub chains: Vec<ChainId>,
  /// The home namespace the project's sources are written against.
  pub home: String,
  pub target: NamespaceTarget,
  /// Every home namespace the deploy binds (the project's, and those of the
  /// dependencies it deploys) and where it goes on this network.
  pub homes: BTreeMap<String, NamespaceTarget>,
  /// The names each home namespace declares, which string literals may
  /// name as `"<home>.<name>"`: keysets and modules.
  pub names: BTreeMap<String, BTreeSet<String>>,
  /// What the network already has, which files are bound against.
  pub target_modules: TargetModules,
  /// Each declared keyset with this network's keys, by role.
  pub keysets: BTreeMap<String, KeySet>,
  /// Maps a keyset key (e.g. a 64-hex Blake2b-256 Ed448 digest) back to its
  /// standalone signer key (114-hex Ed448 pubkey) for signing transactions.
  pub signer_keys: BTreeMap<String, String>,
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
  /// A keyset `<target of home>.<name>`, with the keys of the project's
  /// keyset `role`.
  Keyset {
    home: String,
    name: String,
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
  /// The dependency the file belongs to; `None` for the project's own.
  pub package: Option<String>,
  pub path: String,
  /// The namespace the file is written against.
  pub home: String,
  /// The file as written.
  pub source: String,
  /// The file as sent: `source` bound to the network's namespaces. Until
  /// the engine binds it, `source`.
  pub text: String,
  /// The modules and interfaces it defines, in source order; until the
  /// engine binds the file, only their names in the home namespace.
  pub forms: Vec<Form>,
  /// `[[deploy]]` code appended when the file is installed or upgraded.
  pub on_install: Vec<String>,
  pub on_upgrade: Vec<String>,
  /// Message data a dependency's files read.
  pub data: BTreeMap<String, DataSource>,
  /// Keyset names the file's governance may use, within its namespace,
  /// with the project's keyset role whose keys they hold.
  pub keysets: BTreeMap<String, String>,
}

/// A dependency's contract file, as `pactbox-packages` hands it over for
/// the deploy to bind and send: unbound, with what the binding and the
/// deploy need to know of its package.
#[derive(Clone, Debug)]
pub struct DependencyUnit {
  pub package: String,
  /// The package's home namespace, which the network's `bind` moves.
  pub home: String,
  /// Within the package, with `/` separators.
  pub path: String,
  pub text: String,
  /// The package's `[package.data]`.
  pub data: BTreeMap<String, DataSource>,
  /// The package's `[package.keysets]`: keyset name to role.
  pub keysets: BTreeMap<String, String>,
  /// The names the package declares in its home namespace (keysets and
  /// modules), which its string literals may name.
  pub names: Vec<String>,
  /// The package's install-time `[[package.deploy]]` steps (`when != Upgrade`),
  /// with file-backed code and data already read.
  pub deploy: Vec<DeployStep>,
}

/// What planning takes besides the project: the network's existing
/// modules and the dependency files to deploy, both from
/// `pactbox-packages`.
#[derive(Clone, Debug, Default)]
pub struct PlanInput {
  pub target: TargetModules,
  pub dependencies: Vec<DependencyUnit>,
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
  /// The dependency this step belongs to; `None` for the project's own.
  pub package: Option<String>,
  /// The namespace this step is written against.
  pub home: String,
  pub code: String,
  /// Package `[package.data]` defaults resolved against the bound namespace
  /// before overlaying `data`; empty for project deploy steps.
  pub base_data: BTreeMap<String, DataSource>,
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
  /// A file that does not parse: its location and the error.
  Source(String),
  /// A dependency bound to a principal namespace other than the
  /// project's.
  BindTarget(String),
  /// A dependency's keyset holds a role the project declares no keyset for.
  NoRole {
    package: String,
    keyset: String,
    role: String,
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
      Self::BindTarget(home) => write!(
        f,
        "`{home}` is bound to a principal namespace other than the project's; bind it to the project's or to a namespace by name"
      ),
      Self::NoRole { package, keyset, role } => write!(
        f,
        "package `{package}` keyset `{keyset}` takes role `{role}`, but pact.toml has no [keysets.{role}]"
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

/// A digest of what a step sends.
fn digest(parts: &[&str]) -> String {
  let joined = parts.join("\0");
  encode_base64url(&blake2b_256(joined.as_bytes()))
}

impl Plan {
  /// Plans deploying `project` with the dependencies `input` names to its
  /// network `network`, signing with `keys`. A dependency is deployed when
  /// the network's `bind` moves its home namespace; the others are the
  /// network's already, or a local network's install.
  ///
  /// # Errors
  ///
  /// The network or a key missing, a contract that does not parse, a
  /// deploy step that names nothing, or a dependency bound where it cannot
  /// go.
  pub fn build(
    project: &ProjectFiles,
    network: &str,
    keys: &KeyRing,
    options: PlanOptions,
    input: PlanInput,
  ) -> Result<Self, PlanError> {
    let manifest = &project.manifest;
    let Some(config) = manifest.project.as_ref() else {
      return Err(PlanError::Source("pact.toml has no [project]".to_owned()));
    };
    let net = manifest
      .networks
      .get(network)
      .ok_or_else(|| PlanError::NoNetwork(network.to_owned()))?;
    let (local, network_id, chains) = network_chains(net, options.chains.as_deref())?;
    let keysets = keysets(project, keys)?;
    let gas = gas_payment(net, network, local, keys)?;
    let (dependencies, mut homes, mut names) = bound_dependencies(net, &keysets, input.dependencies)?;
    homes.insert(config.namespace.clone(), net.namespace.clone());

    let mut steps = vec![Step {
      name: "namespace".to_owned(),
      chains: chains.clone(),
      digest: digest(&[&format!("{:?}", net.namespace)]),
      kind: StepKind::Namespace,
    }];
    steps.extend(keyset_steps(&config.namespace, &keysets, &dependencies, &chains));
    steps.extend(fund_steps(&config.name, net, &chains));
    let roles: BTreeMap<String, String> = keysets.keys().map(|r| (r.clone(), r.clone())).collect();
    let parse_options = manifest.parse_options();
    let mut pkg_groups = group_dependencies(dependencies)?;
    let mut pkg_transactions = Vec::with_capacity(pkg_groups.len());
    for group in &mut pkg_groups {
      pkg_transactions.push(package_deploy_steps(group, &chains, keys, &keysets)?);
    }
    let mut project_files = Vec::new();
    for file in &project.contracts {
      let step = file_step(
        None,
        file.path.clone(),
        config.namespace.clone(),
        file.text.clone(),
        BTreeMap::new(),
        roles.clone(),
        parse_options,
      )?;
      let own = names.entry(config.namespace.clone()).or_default();
      let prefix = format!("{}.", config.namespace);
      own.extend(
        step
          .forms
          .iter()
          .filter_map(|f| f.name.strip_prefix(&prefix).map(str::to_owned)),
      );
      project_files.push(step);
    }
    names
      .entry(config.namespace.clone())
      .or_default()
      .extend(keysets.keys().cloned());
    let transactions = deploy_steps(
      project,
      &config.namespace,
      &chains,
      keys,
      &mut pkg_groups,
      &mut project_files,
    )?;
    for (group, txs) in pkg_groups.into_iter().zip(pkg_transactions) {
      steps.extend(group.files.into_iter().map(|f| file_to_step(f, &chains)));
      steps.extend(txs);
    }
    steps.extend(project_files.into_iter().map(|f| file_to_step(f, &chains)));
    steps.extend(transactions);
    Ok(Self {
      network: network.to_owned(),
      network_id,
      local,
      project_target: config.target.clone(),
      parse_options,
      chains,
      home: config.namespace.clone(),
      target: net.namespace.clone(),
      homes,
      names,
      target_modules: input.target,
      keysets,
      signer_keys: keys
        .signers
        .values()
        .map(|k| {
          let ks = pactbox_api::Signer::for_keyset_key(&k.public, Vec::new()).keyset_key();
          (ks, k.public.clone())
        })
        .collect(),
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

  /// Resolves a keyset key (such as an Ed448 64-hex digest) back to its
  /// standalone signer key (114-hex Ed448 pubkey), or returns `key` itself.
  #[must_use]
  pub fn signer_for_keyset_key<'a>(&'a self, key: &'a str) -> &'a str {
    self.signer_keys.get(key).map_or(key, String::as_str)
  }
}

/// The dependencies the network's `bind` moves, each checked against where
/// it is bound and the roles its keysets take, with their home namespaces'
/// targets and declared names.
type Bound = (
  Vec<DependencyUnit>,
  BTreeMap<String, NamespaceTarget>,
  BTreeMap<String, BTreeSet<String>>,
);

fn bound_dependencies(
  net: &Network,
  keysets: &BTreeMap<String, KeySet>,
  units: Vec<DependencyUnit>,
) -> Result<Bound, PlanError> {
  let mut homes = BTreeMap::new();
  let mut names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  let bound: Vec<(DependencyUnit, NamespaceTarget)> = units
    .into_iter()
    .filter_map(|u| net.bind.get(&u.home).cloned().map(|target| (u, target)))
    .collect();
  let mut dependencies = Vec::new();
  for (unit, target) in bound {
    if matches!(target, NamespaceTarget::Principal { .. }) && target != net.namespace {
      return Err(PlanError::BindTarget(unit.home.clone()));
    }
    for (keyset, role) in &unit.keysets {
      if !keysets.contains_key(role) {
        return Err(PlanError::NoRole {
          package: unit.package.clone(),
          keyset: keyset.clone(),
          role: role.clone(),
        });
      }
    }
    homes.insert(unit.home.clone(), target);
    names
      .entry(unit.home.clone())
      .or_default()
      .extend(unit.names.iter().cloned());
    dependencies.push(unit);
  }
  Ok((dependencies, homes, names))
}

/// A step for each keyset: the project's, by role, and each deployed
/// dependency's, under its own name with the keys of its role.
fn keyset_steps(
  home: &str,
  keysets: &BTreeMap<String, KeySet>,
  dependencies: &[DependencyUnit],
  chains: &[ChainId],
) -> Vec<Step> {
  let mut wanted: BTreeSet<(String, String, String)> = keysets
    .keys()
    .map(|role| (home.to_owned(), role.clone(), role.clone()))
    .collect();
  for unit in dependencies {
    for (keyset, role) in &unit.keysets {
      wanted.insert((unit.home.clone(), keyset.clone(), role.clone()));
    }
  }
  wanted
    .into_iter()
    .filter_map(|(h, name, role)| keysets.get(&role).map(|set| (h, name, role, set)))
    .map(|(h, name, role, set)| {
      let keys: Vec<&str> = set.keys.iter().map(|k| &**k).collect();
      Step {
        name: if h == home {
          format!("keyset {name}")
        } else {
          format!("keyset {h}.{name}")
        },
        chains: chains.to_vec(),
        digest: digest(&[&h, &name, &keys.join(","), &set.predicate.render()]),
        kind: StepKind::Keyset { home: h, name, role },
      }
    })
    .collect()
}

/// On a local network, a step funding each of the project's accounts.
fn fund_steps(project: &str, net: &Network, chains: &[ChainId]) -> Vec<Step> {
  let NetworkKind::Local(l) = &net.kind else {
    return Vec::new();
  };
  l.accounts
    .iter()
    .map(|local| {
      let account = DevAccount::project(project, local);
      Step {
        name: format!("fund {}", local.name),
        chains: chains.to_vec(),
        digest: digest(&[&account.account, DEV_FUNDING]),
        kind: StepKind::Fund {
          public: account.keyset_key(),
          account: account.account,
        },
      }
    })
    .collect()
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
      let ks_key = pactbox_api::Signer::for_keyset_key(&public(keys, signer)?, Vec::new()).keyset_key();
      set.insert(Text::from(ks_key));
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

struct PackageGroup {
  package: String,
  home: String,
  data: BTreeMap<String, DataSource>,
  keysets: BTreeMap<String, String>,
  files: Vec<FileStep>,
  deploy: Vec<DeployStep>,
}

fn group_dependencies(dependencies: Vec<DependencyUnit>) -> Result<Vec<PackageGroup>, PlanError> {
  let mut groups: Vec<PackageGroup> = Vec::new();
  for unit in dependencies {
    let step = file_step(
      Some(unit.package.clone()),
      unit.path,
      unit.home.clone(),
      unit.text,
      unit.data.clone(),
      unit.keysets.clone(),
      ParseOptions::default(),
    )?;
    if let Some(last) = groups.last_mut().filter(|g| g.package == unit.package) {
      last.files.push(step);
      last.deploy.extend(unit.deploy);
    } else {
      groups.push(PackageGroup {
        package: unit.package,
        home: unit.home,
        data: unit.data,
        keysets: unit.keysets,
        files: vec![step],
        deploy: unit.deploy,
      });
    }
  }
  Ok(groups)
}

fn file_to_step(file: FileStep, chains: &[ChainId]) -> Step {
  let mut parts = vec![file.home.as_str(), file.source.as_str()];
  parts.extend(file.on_install.iter().map(String::as_str));
  parts.push("\0upgrade");
  parts.extend(file.on_upgrade.iter().map(String::as_str));
  Step {
    name: file
      .package
      .as_ref()
      .map_or_else(|| file.path.clone(), |p| format!("{p}/{}", file.path)),
    chains: chains.to_vec(),
    digest: digest(&parts),
    kind: StepKind::File(file),
  }
}

fn resolve_step_chains(step_name: &str, step_chains: &Chains, chains: &[ChainId]) -> Result<Vec<ChainId>, PlanError> {
  match step_chains {
    Chains::All => Ok(chains.to_vec()),
    Chains::Only(only) => {
      if let Some(c) = only.iter().find(|c| !chains.contains(c)) {
        return Err(PlanError::NotOnNetwork {
          step: step_name.to_owned(),
          chain: *c,
        });
      }
      Ok(only.clone())
    },
  }
}

fn package_step_signers(
  step_name: &str,
  step_signers: &[crate::manifest::StepSigner],
  group_keysets: &BTreeMap<String, String>,
  keys: &KeyRing,
  keysets: &BTreeMap<String, KeySet>,
) -> Result<Vec<(String, Vec<SigCapability>)>, PlanError> {
  let mut signers = Vec::new();
  if step_signers.is_empty() {
    let mut seen = BTreeSet::new();
    for role in group_keysets.values() {
      if let Some(ks) = keysets.get(role) {
        for key in &ks.keys {
          if seen.insert(key.to_string()) {
            signers.push((key.to_string(), Vec::new()));
          }
        }
      }
    }
    return Ok(signers);
  }
  for s in step_signers {
    let caps = s
      .caps
      .iter()
      .map(|c| {
        SigCapability::parse(c).map_err(|message| PlanError::Capability {
          step: step_name.to_owned(),
          message,
        })
      })
      .collect::<Result<Vec<_>, _>>()?;
    if let Some(pub_key) = keys.public(&s.name) {
      signers.push((pub_key.to_owned(), caps));
    } else if let Some(ks) = keysets.get(&s.name) {
      for key in &ks.keys {
        signers.push((key.to_string(), caps.clone()));
      }
    } else {
      return Err(PlanError::NoSigner(s.name.clone()));
    }
  }
  Ok(signers)
}

/// A bound dependency's install-time `[[package.deploy]]` steps (`when != Upgrade`):
/// module-bound `install` steps without custom data/check/signers attach to that
/// module's file; all other steps become transactions emitted right after the
/// package's modules.
fn package_deploy_steps(
  group: &mut PackageGroup,
  chains: &[ChainId],
  keys: &KeyRing,
  keysets: &BTreeMap<String, KeySet>,
) -> Result<Vec<Step>, PlanError> {
  let mut out = Vec::new();
  let steps = std::mem::take(&mut group.deploy);
  for step in steps.into_iter().filter(|s| s.when != When::Upgrade) {
    let step_name = format!("{}/{}", group.package, step.name);
    let code = match step.code {
      Code::Inline(c) => c,
      Code::File(f) => {
        return Err(PlanError::Source(format!(
          "{step_name}: deploy step file `{f}` was not loaded"
        )));
      },
    };
    if step.when == When::Install
      && !step.after.is_empty()
      && step.data.is_none()
      && step.check.is_none()
      && step.signers.is_empty()
      && matches!(step.chains, Chains::All)
    {
      let module = step.after.first().cloned().unwrap_or_default();
      let full = qualified(&module, &group.home);
      let Some(file) = group
        .files
        .iter_mut()
        .find(|f| f.forms.iter().any(|m| m.name == full || m.name == module))
      else {
        return Err(PlanError::NoModule {
          step: step_name,
          module,
        });
      };
      file.on_install.push(code);
      continue;
    }
    let data_json = match step.data {
      None => None,
      Some(Data::Inline(j)) => Some(j),
      Some(Data::File(f)) => {
        return Err(PlanError::Source(format!(
          "{step_name}: deploy step data file `{f}` was not loaded"
        )));
      },
    };
    let data_value = match &data_json {
      None => PactValue::Object(Arc::default()),
      Some(j) => PactValue::from_json(j).ok_or_else(|| PlanError::Data {
        step: step_name.clone(),
      })?,
    };
    let step_chains = resolve_step_chains(&step_name, &step.chains, chains)?;
    let signers = package_step_signers(&step_name, &step.signers, &group.keysets, keys, keysets)?;
    let signer_text: Vec<String> = step
      .signers
      .iter()
      .map(|s| format!("{} {}", s.name, s.caps.join(" ")))
      .collect();
    let data_text = data_json.as_ref().map_or_default(pactbox_value::json::Json::encode);
    let when = if step.when == When::Always {
      When::Always
    } else {
      When::Once
    };
    out.push(Step {
      name: step_name,
      chains: step_chains,
      digest: digest(&[
        &group.package,
        &group.home,
        &code,
        &data_text,
        &signer_text.join(","),
        &format!("{when:?}"),
      ]),
      kind: StepKind::Transaction(TxStep {
        package: Some(group.package.clone()),
        home: group.home.clone(),
        code,
        base_data: group.data.clone(),
        data: data_value,
        when,
        check: step.check,
        signers,
      }),
    });
  }
  Ok(out)
}

/// The `[[deploy]]` steps: `install` and `upgrade` ones joined to the file
/// whose module they follow, the rest as transactions after every file.
fn deploy_steps(
  project: &ProjectFiles,
  home: &str,
  chains: &[ChainId],
  keys: &KeyRing,
  pkg_groups: &mut [PackageGroup],
  project_files: &mut [FileStep],
) -> Result<Vec<Step>, PlanError> {
  let mut out = Vec::new();
  for step in &project.manifest.deploy {
    let (code, data) = project.steps.get(&step.name).cloned().unwrap_or_default();
    if matches!(step.when, When::Install | When::Upgrade) {
      let module = step.after.first().cloned().unwrap_or_default();
      let full = qualified(&module, home);
      let file = pkg_groups
        .iter_mut()
        .flat_map(|g| g.files.iter_mut())
        .chain(project_files.iter_mut())
        .find(|f| f.forms.iter().any(|m| m.name == full || m.name == module));
      let Some(file) = file else {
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
    let data_text = data.as_ref().map_or_default(pactbox_value::json::Json::encode);
    out.push(Step {
      name: step.name.clone(),
      chains: step_chains,
      digest: digest(&[&code, &data_text, &signer_text.join(","), &format!("{:?}", step.when)]),
      kind: StepKind::Transaction(TxStep {
        package: None,
        home: home.to_owned(),
        code,
        base_data: BTreeMap::new(),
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
    .unwrap_or_else(|| Decimal::from_integer(pactbox_num::Integer::from(0)))
}

fn predicate(p: &Predicate) -> KeySetPredicate {
  KeySetPredicate::parse(p.name()).unwrap_or(KeySetPredicate::KeysAll)
}

/// Whether the network is local, its id, and the chains the deploy goes
/// to: `served` where given, else the network's own.
fn network_chains(net: &Network, served: Option<&[ChainId]>) -> Result<(bool, String, Vec<ChainId>), PlanError> {
  match &net.kind {
    NetworkKind::Local(l) => Ok((
      true,
      "development".to_owned(),
      served.map_or_else(|| l.chains.chains().collect(), <[ChainId]>::to_vec),
    )),
    NetworkKind::Remote(r) => {
      let chains = match (served, &r.chains) {
        (Some(served), _) => served.to_vec(),
        (None, Chains::Only(c)) => c.clone(),
        (None, Chains::All) => ChainwebVersion::by_name(&r.network_id)
          .ok_or_else(|| PlanError::UnknownChains(r.network_id.clone()))?
          .graph
          .chains()
          .collect(),
      };
      Ok((false, r.network_id.clone(), chains))
    },
  }
}

/// A contract file as planned: checked for syntax, its modules and
/// interfaces named in its home namespace (or the one a literal
/// `(namespace ...)` selects). Lowering, binding and the order the files
/// go in are the engine's, once it knows where each namespace goes.
fn file_step(
  package: Option<String>,
  path: String,
  home: String,
  text: String,
  data: BTreeMap<String, DataSource>,
  keysets: BTreeMap<String, String>,
  parse_options: ParseOptions,
) -> Result<FileStep, PlanError> {
  let parsed = parse_with(&text, Entry::Program, parse_options);
  if let Some(e) = parsed.errors.first() {
    let (line, col) = line_col(&text, e.offset(&parsed.tokens).unwrap_or(0));
    return Err(PlanError::Source(format!(
      "{path}:{line}:{col}: {}",
      e.message(&text, &parsed.tokens)
    )));
  }
  let mut namespace = home.clone();
  let mut forms = Vec::new();
  for item in Ast::new(&text, &parsed).items() {
    let (name, interface, code) = match item {
      Item::Module(m) => (m.name(), false, m.0.text()),
      Item::Interface(i) => (i.name(), true, i.0.text()),
      Item::Expr(Expr::App(app)) => {
        let head = match app.head() {
          Some(Expr::Var(v)) => v.syntax().text(),
          _ => "",
        };
        if let (true, Some(Expr::String(ns))) = (head == "namespace", app.args().next())
          && let Some(ns) = ns.token().and_then(SyntaxToken::string_value)
        {
          namespace = ns;
        }
        continue;
      },
      _ => continue,
    };
    let bare = name.map_or_default(|t| t.text().to_owned());
    forms.push(Form {
      name: if namespace.is_empty() {
        bare
      } else {
        format!("{namespace}.{bare}")
      },
      interface,
      governance: None,
      code: code.to_owned(),
    });
  }
  if forms.is_empty() {
    return Err(PlanError::Source(format!(
      "{path} defines no module or interface: a contract is redeployed by its module hash, so code that runs \
       once belongs in a [[deploy]] step with when = \"once\""
    )));
  }
  Ok(FileStep {
    package,
    path,
    home,
    source: text.clone(),
    text,
    forms,
    on_install: Vec::new(),
    on_upgrade: Vec::new(),
    data,
    keysets,
  })
}

/// The forms of a bound file: each module and interface it defines, with
/// its text as `describe-module` will give it back.
pub(crate) fn forms_of(text: &str, modules: &[ModuleData]) -> Vec<Form> {
  let parsed = parse(text, Entry::Program);
  let codes = Ast::new(text, &parsed).items().filter_map(|item| match item {
    Item::Module(m) => Some(m.0.text().to_owned()),
    Item::Interface(i) => Some(i.0.text().to_owned()),
    _ => None,
  });
  modules
    .iter()
    .zip(codes)
    .map(|(m, code)| Form {
      name: m.name().to_string(),
      interface: matches!(m, ModuleData::Interface(_)),
      governance: match m {
        ModuleData::Module(module) => Some(module.governance.clone()),
        ModuleData::Interface(_) => None,
      },
      code,
    })
    .collect()
}

fn line_col(text: &str, at: u32) -> (usize, usize) {
  let before = text.get(..at as usize).unwrap_or(text);
  (
    before.matches('\n').count() + 1,
    before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1,
  )
}
