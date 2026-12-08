//! The typed contents of `pact.toml` (`docs/plans/project-and-deploy.md`
//! section 2.0). Parsing and validation are in `decode`; these types hold
//! only what parsed and checked.

use std::collections::BTreeMap;

use pactbox_api::Scheme;
use pactbox_chainweb_version::{ChainGraph, ChainId};
use pactbox_ir::LowerOptions;
use pactbox_num::Decimal;
use pactbox_syntax::ParseOptions;
use pactbox_target::TargetId;
use pactbox_value::json::Json;

/// The `pact.toml` of a project, a package, or both.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
  pub project: Option<Project>,
  pub package: Option<Package>,
  pub toolchain: Option<Toolchain>,
  pub codegen: Codegen,
  pub test: TestConfig,
  pub language: LanguageConfig,
  pub zk: Option<ZkConfig>,
  pub target_config: BTreeMap<TargetId, serde_json::Value>,
  pub dependencies: BTreeMap<String, Dependency>,
  pub keysets: BTreeMap<String, KeysetDecl>,
  pub networks: BTreeMap<String, Network>,
  pub deploy: Vec<DeployStep>,
}

/// `[language]`: opt-in Pact language extensions (`extended-types` and
/// `syntax-sugars`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LanguageConfig {
  pub extended_types: Option<bool>,
  pub syntax_sugars: Option<bool>,
}

impl Manifest {
  fn target_defaults_extended(&self) -> bool {
    self.project.as_ref().is_some_and(|p| {
      let is_ext = |t: &TargetId| matches!(t.as_str(), TargetId::MIDNIGHT | TargetId::KADENA_ZK);
      is_ext(&p.target) || p.targets.iter().any(is_ext)
    })
  }

  /// Resolves parser options from `[language]` and the active project target.
  ///
  /// Standard `kadena` projects default to strict Pact 5.4.1 (`false`).
  /// `midnight` and `kadena-zk` targets enable extended types and syntax
  /// sugars automatically unless explicitly set to `false` in `[language]`.
  #[must_use]
  pub fn parse_options(&self) -> ParseOptions {
    let default = self.target_defaults_extended();
    ParseOptions {
      extended_types: self.language.extended_types.unwrap_or(default),
      syntax_sugars: self.language.syntax_sugars.unwrap_or(default),
    }
  }

  /// Resolves IR lowering options from `[language]` and the active project target.
  #[must_use]
  pub fn lower_options(&self) -> LowerOptions {
    let parse = self.parse_options();
    LowerOptions {
      allow_recursion: false,
      extended_types: parse.extended_types,
      syntax_sugars: parse.syntax_sugars,
    }
  }
}

/// `[zk]`: zero-knowledge proving and verification configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZkConfig {
  pub system: Option<String>,
  pub verifier_mode: Option<String>,
  pub merkle_depth: Option<u8>,
}

/// Which JS test runner `pact test` orchestrates beside `.repl` suites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsRunner {
  Vitest,
  Rstest,
}

impl JsRunner {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Vitest => "vitest",
      Self::Rstest => "rstest",
    }
  }
}

/// `[test] js`: automatic from `package.json`, an explicit runner, or off (`false`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TestJs {
  #[default]
  Auto,
  Runner(JsRunner),
  Disabled,
}

/// `[test]`: test runner configuration in `pact.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestConfig {
  pub js: TestJs,
  /// The network JS tests run against; the first local network when
  /// absent. `pact test --network` overrides it.
  pub network: Option<String>,
  /// A running devnet serving the local network `network` names, which
  /// tests attach to rather than starting their own. `pact test --node`
  /// overrides it.
  pub node: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
  pub name: String,
  /// The home namespace the sources and tests are written against; each
  /// network binds it to its own `namespace`. Optional for non-Kadena
  /// targets (empty when omitted).
  pub namespace: String,
  pub contracts: Vec<String>,
  pub tests: Vec<String>,
  /// The message data key the deployer sets to whether a step upgrades.
  pub upgrade_key: String,
  /// Primary compilation target (`"kadena"` by default).
  pub target: TargetId,
  /// Additional compilation targets for multi-target builds.
  pub targets: Vec<TargetId>,
}

/// The default of [`Project::upgrade_key`].
pub const UPGRADE_KEY: &str = "upgrade";

/// `[codegen]`: where `pact codegen` writes TypeScript, and which
/// modules besides the project's own it generates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Codegen {
  /// Relative to the manifest.
  pub out: String,
  /// Dependencies' modules, `module` or `namespace.module`.
  pub modules: Vec<String>,
  /// The runtime package generated code imports.
  pub runtime: CodegenRuntime,
}

/// Which runtime package generated code is written against: the wasm
/// build for browsers, workers and Deno, or the native addon for Node and
/// Bun. Bundler plugins choose per build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodegenRuntime {
  #[default]
  Wasm,
  Node,
}

/// The default of [`Codegen::out`].
pub const CODEGEN_OUT: &str = "src/pact";

impl Default for Codegen {
  fn default() -> Self {
    Self {
      out: CODEGEN_OUT.to_owned(),
      modules: Vec::new(),
      runtime: CodegenRuntime::Wasm,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
  pub pact: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
  pub name: String,
  pub version: String,
  pub namespace: String,
  pub contracts: Vec<String>,
  pub tests: Vec<String>,
  /// Keyset names as the sources write them (`"<home>.<name>"`, by
  /// `<name>`), each mapped to the role a consumer fills in.
  pub keysets: BTreeMap<String, String>,
  /// Message data keys the package's files read at deploy.
  pub data: BTreeMap<String, DataSource>,
  pub deploy: Vec<DeployStep>,
  /// Where the package already lives, by network id.
  pub deployed: BTreeMap<String, Deployed>,
  pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DataSource {
  /// The namespace the package's home namespace is bound to.
  Namespace,
  /// The bound full name of a keyset the package declares.
  Keyset(String),
  Value(Json),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deployed {
  pub namespace: String,
  pub chains: Chains,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dependency {
  Path(String),
  Git {
    url: String,
    pin: GitPin,
    /// The workspace member within the repository.
    path: Option<String>,
  },
  Chain {
    network: String,
    modules: Vec<String>,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitPin {
  Rev(String),
  Tag(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeysetDecl {
  /// Signer names, which each network maps to a key.
  pub keys: Vec<String>,
  pub pred: Predicate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Predicate {
  KeysAll,
  KeysAny,
  Keys2,
  /// A user predicate, by its qualified name.
  Custom(String),
}

impl Predicate {
  #[must_use]
  pub fn name(&self) -> &str {
    match self {
      Self::KeysAll => "keys-all",
      Self::KeysAny => "keys-any",
      Self::Keys2 => "keys-2",
      Self::Custom(name) => name,
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
  pub kind: NetworkKind,
  /// Where the project's home namespace goes on this network.
  pub namespace: NamespaceTarget,
  pub gas_payer: Option<GasPayer>,
  pub gas_price: Option<Decimal>,
  pub signers: BTreeMap<String, SignerSource>,
  /// Home namespaces of dependencies, bound to namespaces on this network.
  pub bind: BTreeMap<String, NamespaceTarget>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NetworkKind {
  Local(LocalNetwork),
  Remote(RemoteNetwork),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalNetwork {
  pub chains: ChainGraph,
  pub genesis: Genesis,
  pub port: u16,
  pub mining: Mining,
  /// The project's own development accounts, funded at start.
  pub accounts: Vec<LocalAccount>,
  /// Chainweb's post-quantum fork (`Chainweb33`) from genesis, as
  /// `--post-quantum` gives it: SLH-DSA keys, signatures and `q:`
  /// accounts. Off unless asked; no public network has it yet.
  pub post_quantum: bool,
  /// Dependencies installed after genesis.
  pub packages: Vec<String>,
  /// Install mainnet's well-known modules (`util`, `kip`) after genesis,
  /// as `pactbox_network::prelude` lists them; on unless turned off.
  pub prelude: bool,
  /// Index the network and serve the Kadena GraphQL API and
  /// chainweb-data's endpoints beside it; defaults to `true` for local
  /// networks (`indexer = false` or `--no-indexer` disables it).
  pub indexer: bool,
}

/// One of a local network's own development accounts: a name, and the
/// scheme of the key derived for it (`k:` for Ed25519, `q:` for SLH-DSA).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAccount {
  pub name: String,
  pub scheme: Scheme,
}

/// `pact server --chains`'s port, Chainweb's service port.
pub const LOCAL_PORT: u16 = 1848;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Genesis {
  Development,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mining {
  OnDemand,
  Manual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteNetwork {
  pub url: String,
  pub network_id: String,
  pub chains: Chains,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chains {
  All,
  Only(Vec<ChainId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamespaceTarget {
  Name(String),
  /// `ns.create-principal-namespace` of the declared keyset with this role,
  /// as the network's signers fill it in.
  Principal {
    keyset: String,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GasPayer {
  pub account: String,
  pub signer: String,
}

/// Where a signer's key comes from. None of these holds a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignerSource {
  Keystore(String),
  /// A hex secret key in this environment variable.
  Env {
    var: String,
    public: Option<String>,
  },
  /// A signer program speaking the external signer protocol.
  External {
    program: String,
    public: String,
  },
  /// A development account's published or derived key: local networks only.
  Dev(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeployStep {
  pub name: String,
  pub code: Code,
  pub data: Option<Data>,
  pub after: Vec<String>,
  pub when: When,
  pub chains: Chains,
  /// Code `/local` runs to tell whether the step's effect is already there.
  pub check: Option<String>,
  pub signers: Vec<StepSigner>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Code {
  Inline(String),
  File(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Data {
  Inline(Json),
  File(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
  /// In the install transaction of the file it follows.
  Install,
  /// In the upgrade transaction of the file it follows.
  Upgrade,
  Once,
  Always,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepSigner {
  pub name: String,
  /// Capabilities the signature is scoped to, as Pact source; none is an
  /// unscoped signature.
  pub caps: Vec<String>,
}
