//! Pact projects: the `pact.toml` manifest ([`Manifest`]), its typed
//! contents and located errors, the files `pact new` starts a project with
//! ([`scaffold`]), and deploying: the plan for a network ([`Plan`]), the
//! engine that runs it without doing I/O ([`Engine`]), its journal, and,
//! with the `node` feature, the driver that runs it against a node
//! ([`deploy`]). The design is `docs/plans/project-and-deploy.md`.

mod decode;
#[cfg(feature = "node")]
mod driver;
mod engine;
mod error;
pub mod external;
mod files;
mod inprocess;
mod journal;
#[cfg(feature = "node")]
pub mod keychain;
mod keys;
mod keystore;
mod manifest;
mod plan;
mod scaffold;
mod surface;
mod target;
mod worker;

#[cfg(feature = "node")]
pub use driver::{DeployError, DeployOptions, Secrets, deploy, journal_dir};
pub use engine::{Engine, Next, Outcome, Report, Request, Response, SignItem, SignOutcome, Status};
pub use files::{LoadError, ProjectFiles, SourceFile, find_root, glob_matches, stamps};
pub use inprocess::{Halt, Run, chain_modules, deploy_in_process, genesis, plan_in_process};
pub use journal::{Journal, JournalError, Pending, Record};
pub use keys::{DevAccount, HeldSignatures, Key, KeyError, KeyRing, dev_accounts};
pub use keystore::{Keystore, KeystoreError, StoredKey};
pub use plan::{
  BLOCK_GAS_LIMIT, DEV_FUNDING, DependencyUnit, FileStep, Form, GasPayment, Plan, PlanError, PlanInput, PlanOptions,
  Step, StepKind, TxStep,
};

pub use error::{ManifestError, ManifestErrors};
pub use kda_pact_target::TargetId;
pub use manifest::{
  CODEGEN_OUT, Chains, Code, Codegen, CodegenRuntime, Data, DataSource, Dependency, DeployStep, Deployed, GasPayer,
  Genesis, GitPin, JsRunner, KeysetDecl, LOCAL_PORT, LanguageConfig, LocalAccount, LocalNetwork, Manifest, Mining,
  NamespaceTarget, Network, NetworkKind, Package, Predicate, Project, RemoteNetwork, SignerSource, StepSigner,
  TestConfig, TestJs, Toolchain, UPGRADE_KEY, When, ZkConfig,
};
pub use scaffold::{
  Bundler, Framework, ProjectKind, ScaffoldError, ScaffoldFile, ScaffoldOptions, Template, TestRunner, scaffold,
  scaffold_with,
};
pub use target::TargetModules;
pub use worker::{WORKER_KEY_VAR, WORKER_SIGNER, WorkerGas, worker_manifest};

/// The manifest's file name.
pub const MANIFEST: &str = "pact.toml";

impl Manifest {
  /// Reads a manifest's text; `file` names it in errors.
  ///
  /// # Errors
  ///
  /// Every problem the manifest has, each with its line, column and key.
  pub fn parse(file: &str, text: &str) -> Result<Self, ManifestErrors> {
    decode::parse(file, text)
  }
}
