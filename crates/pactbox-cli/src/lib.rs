//! `pact`: the interactive REPL, a script runner, a parallel test runner, a
//! static checker, a formatter, a key generator and a request builder over
//! the `PactBox` crates.

mod account;
mod build;
mod builtins;
mod check;
mod codegen;
mod deploy;
mod dev;
mod devnet;
mod devnet_midnight;
mod fmt;
mod interactive;
mod key;
mod keygen;
mod new;
mod node;
mod offline;
mod package;
mod prompt;
mod request;
#[cfg(unix)]
mod signals;
mod style;
mod test;
pub mod test_host;
mod ui;
mod verify;
mod zk;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use clap::{Args, Parser, Subcommand, ValueEnum};
use pactbox_network::{ChainGraph, Miner, MiningPolicy};
use pactbox_repl::{AuditPolicy, ChainsConfig, Console, Repl, ReplConfig, TargetRuntimeOptions};
use pactbox_server::{MiningMode, NodeConfig};
use pactbox_target::TargetId;
use pactbox_vm::{GasModel, PACT_VERSION};

use crate::style::Style;

/// `println!` that ignores a closed stdout: output piped into `head` must
/// not panic.
macro_rules! outln {
  ($($arg:tt)*) => {{
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout().lock(), $($arg)*);
  }};
}
pub(crate) use outln;

/// `print!` that ignores a closed stdout.
macro_rules! out {
  ($($arg:tt)*) => {{
    use std::io::Write as _;
    let _ = write!(std::io::stdout().lock(), $($arg)*);
  }};
}
pub(crate) use out;

static VERSION: LazyLock<String> = LazyLock::new(|| format!("{} (Pact {PACT_VERSION})", env!("CARGO_PKG_VERSION")));

#[derive(Parser)]
#[command(
  name = "pact",
  version = VERSION.as_str(),
  about = "Run, test and explore Pact code",
  arg_required_else_help = true,
  styles = ui::clap_styles(),
  max_term_width = 100
)]
struct Cli {
  /// When to use terminal colours: auto, always, or never.
  #[arg(long, value_enum, global = true, default_value_t = ui::ColorMode::Auto, help_heading = "Global")]
  color: ui::ColorMode,

  /// Suppress incidental notes and hints.
  #[arg(short, long, global = true, help_heading = "Global")]
  quiet: bool,

  #[command(subcommand)]
  command: Command,
}

#[derive(Subcommand)]
enum Command {
  /// Start the interactive REPL.
  Repl(SessionArgs),
  /// Run `.repl` or `.pact` files with REPL semantics, each in a fresh
  /// session.
  Run(RunArgs),
  /// Run every `.repl` file under the given paths in parallel and report
  /// the results.
  Test(test::TestArgs),
  /// Report syntax errors, shadowed natives and type errors in the given
  /// files without running them.
  Check(check::CheckArgs),
  /// Format `.pact` and `.repl` files in place, or standard input.
  Fmt(fmt::FmtArgs),
  /// Load files as `pact run` does and prove the `@model` properties and
  /// invariants of their modules with an SMT solver.
  Verify(verify::VerifyArgs),
  /// List the natives with their arities.
  Builtins,
  /// Print a native's documentation.
  Doc {
    /// The native, as source code names it.
    native: String,
  },
  /// Generate an ed25519 keypair.
  Keygen(keygen::KeygenArgs),
  /// Create a project: `pact.toml`, a module, a test and a `.gitignore`.
  New(new::NewArgs),
  /// Start the project's local network, deploy the project to it, and
  /// redeploy whenever a project file changes.
  Dev(dev::DevArgs),
  /// Manage local Chainweb devnet instances: start (foreground or detached),
  /// stop, restart, inspect status, follow logs, reset, mine, and control
  /// snapshots or block time.
  #[command(subcommand)]
  Devnet(devnet::DevnetCommand),
  /// Write TypeScript for the project's modules and the dependency
  /// modules `[codegen]` lists, for the JavaScript client.
  Codegen(codegen::CodegenArgs),
  /// Compile a Pact file for a target (`kadena`, `kadena-zk`, `midnight`,
  /// `zk-circuit`) and emit target artifacts.
  Build(build::BuildArgs),
  /// Compile, set up, prove, verify, and audit BN254 Groth16 zero-knowledge
  /// circuits from `@model [(zk)]` Pact functions.
  #[command(subcommand)]
  Zk(zk::ZkCommand),
  /// Deploy the project to one of its networks: install what is absent,
  /// upgrade what changed, skip what is in place.
  Deploy(deploy::DeployArgs),
  /// Add a dependency to pact.toml (a path, a git repository at a commit
  /// or tag, or modules on a network) and pin it in pact.lock.
  Add(package::AddArgs),
  /// Remove a dependency from pact.toml and pact.lock.
  Remove(package::RemoveArgs),
  /// Resolve dependencies again from pact.toml and rewrite pact.lock.
  Update(package::UpdateArgs),
  /// Copy every fetched dependency into vendor/, which pact then reads
  /// them from.
  Vendor,
  /// Send a command built from a request YAML file to a network of the
  /// project; prints its request key.
  Send(node::SendArgs),
  /// Run a command built from a request YAML file on a network of the
  /// project through `/local`, keeping nothing.
  Local(node::LocalArgs),
  /// The results of sent commands, by request key.
  Poll(node::PollArgs),
  /// Coin accounts on a network: balances, creating, transferring
  /// (across chains too) and funding for testing.
  #[command(subcommand)]
  Account(account::AccountCommand),
  /// Manage the keystore: keys sealed under a passphrase, outside any
  /// project.
  #[command(subcommand)]
  Key(key::KeyCommand),
  /// Add signatures to signature data, as `pact request --unsigned` and
  /// `pact deploy --offline-sign` write it.
  Sign(offline::SignArgs),
  /// Merge copies of one command's signature data signed by different
  /// signers.
  CombineSigs(offline::CombineArgs),
  /// Build a signed command from a request YAML file, as JSON for `/send`
  /// or `/local`, or the YAML for offline signing.
  Request(request::RequestArgs),
  /// Run the language server on standard input and output.
  Lsp,
  /// Serve the Pact HTTP API (`/send`, `/local`, `/poll`, `/listen`) with
  /// the settings in a YAML config file, or with `--chains` a Chainweb
  /// node's API over a local network of chains.
  Server(ServerArgs),
}

#[derive(Args)]
struct ServerArgs {
  /// The config file: `port`, `persistDir`, `logDir`, `gasLimit`.
  #[arg(required_unless_present = "chains", conflicts_with = "chains")]
  config: Option<PathBuf>,

  /// Serve a Chainweb node's API over this many chains (1, 2, 3, 10 or
  /// 20) or this graph (singleton, pair, triangle, petersen, twenty).
  /// Defaults to 20 chains when given with no value.
  #[arg(long, value_name = "N|GRAPH", num_args = 0..=1, default_missing_value = "20", value_parser = parse_graph)]
  chains: Option<ChainGraph>,

  /// The network's name, which its paths and commands carry.
  #[arg(long, value_name = "ID", requires = "chains", default_value = "development")]
  network_id: String,

  /// Start every chain with the development genesis: the coin contract,
  /// the ns module and its namespaces, and the funded accounts sender00 to
  /// sender09. Without it no gas is paid.
  #[arg(long, requires = "chains")]
  genesis: bool,

  /// Run Chainweb's next fork, post-quantum signatures (`Chainweb33`), from
  /// genesis: SLH-DSA keys, `q:` and `x:` principals, `post33` gas. No
  /// network has it yet; without this the network is chainweb-node 3.2.1's.
  #[arg(long, requires = "chains")]
  post_quantum: bool,

  /// When blocks are mined: on-demand, as devnet's mining trigger mines
  /// (sent transactions taken together for 50 ms, then a block to take
  /// them in and five confirmations a second apart, a round after ten
  /// idle seconds), or manual (POST /make-blocks).
  #[arg(long, value_name = "MODE", requires = "chains", default_value = "on-demand", value_parser = parse_mining)]
  mining: MiningMode,

  /// The port to listen on, at 127.0.0.1.
  #[arg(long, requires = "chains", default_value_t = 1848)]
  port: u16,

  /// The account blocks pay their coinbase and gas fees to; without it,
  /// the account Chainweb pays when no miner is set.
  #[arg(long, value_name = "ACCOUNT", requires_all = ["chains", "miner_key"])]
  miner_account: Option<String>,

  /// A public key guarding the miner account (repeat for more).
  #[arg(long, value_name = "KEY", requires = "miner_account")]
  miner_key: Vec<String>,

  /// Index the network into this file and serve the Kadena GraphQL API on
  /// `/graphql` and chainweb-data's endpoints beside the node's API. An
  /// existing index must be of the same network.
  #[arg(long, value_name = "FILE", requires = "chains")]
  indexer: Option<PathBuf>,

  /// Persist each chain's Pact state in this directory (`chain-<id>.sqlite`).
  #[arg(long, value_name = "DIR", requires = "chains")]
  persist_dir: Option<PathBuf>,

  /// Disable the SSE `/header/updates` and `/block/updates` streams.
  #[arg(long, requires = "chains")]
  no_header_stream: bool,
}

pub(crate) fn parse_mining(spec: &str) -> Result<MiningMode, String> {
  match spec {
    "on-demand" => Ok(MiningMode::OnDemand(MiningPolicy::devnet())),
    "manual" => Ok(MiningMode::Manual),
    _ => Err("expected on-demand or manual".to_owned()),
  }
}

#[derive(Args, Clone)]
pub(crate) struct SessionArgs {
  /// Charge gas with this model.
  #[arg(long, value_enum)]
  gas_model: Option<GasModelArg>,

  /// Fail once this much gas is used. Without a limit nothing is metered.
  #[arg(long, value_name = "GAS")]
  gas_limit: Option<u64>,

  #[command(flatten)]
  chains: ChainArgs,

  /// Execution target (`kadena`, `kadena-zk`, `midnight`, `zk-circuit`).
  /// Defaults to `[project].target` in `pact.toml`, or `kadena`.
  #[arg(long, value_name = "TARGET")]
  target: Option<String>,

  /// Generate and verify full BN254 Groth16 proofs during `kadena-zk` execution.
  #[arg(long)]
  prove: bool,

  /// Verify live ZKIR v3.2 transcripts during `midnight` simulation.
  #[arg(long)]
  verify_zkir: bool,

  /// Automatic privacy/taint audit policy (`off`, `report`, `fail`).
  #[arg(long, value_enum)]
  privacy_audit: Option<PrivacyAuditArg>,
}

/// The network of chains a session runs on, if any.
#[derive(Args, Clone)]
pub(crate) struct ChainArgs {
  /// Run on a network of chains, each with its own database and blocks:
  /// 1, 2, 3, 10 or 20 chains, or the graph singleton, pair, triangle,
  /// petersen or twenty.
  #[arg(long, value_name = "N|GRAPH", value_parser = parse_graph)]
  chains: Option<ChainGraph>,

  /// The network id the session's commands name.
  #[arg(long, value_name = "ID", requires = "chains")]
  network_id: Option<String>,

  /// Start every chain with the development genesis: the coin contract,
  /// the ns module and its namespaces, and the funded accounts sender00 to
  /// sender09.
  #[arg(long, requires = "chains")]
  genesis: bool,

  /// Run Chainweb's next fork, post-quantum signatures (`Chainweb33`), from
  /// genesis. No network has it yet.
  #[arg(long, requires = "chains")]
  post_quantum: bool,
}

impl ChainArgs {
  fn config(&self) -> Option<ChainsConfig> {
    self.chains.clone().map(|graph| {
      let mut chains = ChainsConfig::new(graph);
      chains.genesis = self.genesis;
      chains.post_quantum = self.post_quantum;
      if let Some(id) = &self.network_id {
        chains.network_id.clone_from(id);
      }
      chains
    })
  }
}

pub(crate) fn parse_graph(spec: &str) -> Result<ChainGraph, String> {
  ChainGraph::parse(spec)
    .ok_or_else(|| "expected 1, 2, 3, 10 or 20, or singleton, pair, triangle, petersen or twenty".to_owned())
}

impl SessionArgs {
  pub(crate) fn has_gas_model(&self) -> bool {
    self.gas_model.is_some()
  }

  pub(crate) fn config(&self, coverage: bool) -> ReplConfig {
    let (target, lower_options) = check::resolve_language(self.target.as_deref());
    let non_default_target = target.as_str() != TargetId::KADENA;
    let parse_options = lower_options.parse_options();

    let target_options = TargetRuntimeOptions {
      target,
      zk_prove: self.prove,
      verify_zkir: self.verify_zkir,
      privacy_audit: match self.privacy_audit {
        Some(PrivacyAuditArg::Report) => AuditPolicy::Report,
        Some(PrivacyAuditArg::Fail) => AuditPolicy::Fail,
        Some(PrivacyAuditArg::Off) | None => AuditPolicy::Off,
      },
      ..TargetRuntimeOptions::default()
    };

    let config = ReplConfig {
      gas_model: match self.gas_model {
        Some(GasModelArg::Table) => GasModel::Table,
        Some(GasModelArg::Free) | None => GasModel::Free,
      },
      gas_limit: self.gas_limit,
      coverage,
      chains: self.chains.config(),
      packages: package::locked_here().map_or_default(|r| {
        pactbox_packages::roots(&r)
          .into_iter()
          .map(|(name, dir)| (name, dir.to_string_lossy().into_owned()))
          .collect()
      }),
      zk_stdlib: non_default_target,
      parse_options,
      lower_options,
      target_options,
      ..ReplConfig::default()
    };

    #[cfg(feature = "target-runtimes")]
    let config = config.with_target_factory(std::sync::Arc::new(pactbox_repl_targets::DefaultTargetFactory::new()));

    config
  }
}

#[derive(Clone, Copy, ValueEnum)]
enum PrivacyAuditArg {
  /// Disable automatic privacy audit on load.
  Off,
  /// Report privacy findings without failing load.
  Report,
  /// Fail load when privacy/taint violations are detected.
  Fail,
}

#[derive(Clone, Copy, ValueEnum)]
enum GasModelArg {
  /// Nothing is charged.
  Free,
  /// The on-chain cost table.
  Table,
}

#[derive(Args)]
struct RunArgs {
  /// Files to run, in order.
  #[arg(required = true)]
  files: Vec<PathBuf>,

  /// Show every top-level result, each line prefixed with its location.
  #[arg(short, long)]
  trace: bool,

  /// Write each file's line, branch and function coverage to
  /// `coverage/lcov.info` in the file's directory.
  #[arg(short, long)]
  coverage: bool,

  #[command(flatten)]
  session: SessionArgs,
}

/// Where a coverage report goes, relative to the directory it covers.
pub(crate) const COVERAGE_FILE: &str = "coverage/lcov.info";

/// Writes `report` to `path`, creating its directory.
pub(crate) fn write_coverage(path: &Path, report: &pactbox_repl::LcovReport) -> std::io::Result<()> {
  let with_path = |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", path.display()));
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir).map_err(with_path)?;
  }
  std::fs::write(path, report.to_string()).map_err(with_path)
}

/// A config the server cannot load is reported on standard output with a
/// zero exit status, as the reference does.
fn server(config: &Path) -> ExitCode {
  let config = match pactbox_server::ServerConfig::load(config) {
    Ok(c) => c,
    Err(e) => {
      outln!("{e}");
      return ExitCode::SUCCESS;
    },
  };
  match pactbox_server::serve_blocking(config) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact server: {e}");
      ExitCode::FAILURE
    },
  }
}

fn node(config: &NodeConfig) -> ExitCode {
  match pactbox_server::serve_node_blocking(config) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact server: {e}");
      ExitCode::FAILURE
    },
  }
}

/// Runs the `pact` CLI with `args` (where `args[0]` is `"pact"`), returning
/// the numeric exit code without terminating the host process. Used by both
/// the standalone `pact` binary and `@pactbox/toolchain`'s `pact` bin.
pub fn run_cli<I, T>(args: I) -> i32
where
  I: IntoIterator<Item = T>,
  T: Into<OsString> + Clone,
{
  let cli = match Cli::try_parse_from(args) {
    Ok(c) => c,
    Err(e) => {
      let _ = e.print();
      return e.exit_code();
    },
  };
  #[cfg(unix)]
  let _signals = signals::lend();
  let code = dispatch(cli);
  if code == ExitCode::SUCCESS {
    0
  } else if code == ExitCode::from(2) {
    2
  } else {
    1
  }
}

fn dispatch(cli: Cli) -> ExitCode {
  ui::init(cli.color, cli.quiet);
  let style = Style::detect();
  match cli.command {
    Command::Repl(session) => interactive::run(session.config(false), style),
    Command::Run(args) => run(&args.files, args.trace, &args.session.config(args.coverage), style),
    Command::Test(args) => test::run(&args, style),
    Command::Check(args) => check::run(&args, style),
    Command::Fmt(args) => fmt::run(&args, style),
    Command::Verify(args) => verify::run(&args, style),
    Command::Builtins => {
      builtins::print();
      ExitCode::SUCCESS
    },
    Command::Doc { native } => builtins::doc(&native),
    Command::Keygen(args) => keygen::run(&args),
    Command::New(args) => new::run(&args),
    Command::Dev(args) => dev::run(&args, style),
    Command::Devnet(command) => devnet::run(&command, style),
    Command::Deploy(args) => deploy::run(&args, style),
    Command::Codegen(args) => codegen::run(&args),
    Command::Build(args) => build::run(&args, style),
    Command::Zk(command) => zk::run(&command, style),
    Command::Add(args) => package::add(&args),
    Command::Remove(args) => package::remove(&args),
    Command::Update(args) => package::update(&args),
    Command::Vendor => package::vendor(),
    Command::Send(args) => node::send(&args),
    Command::Local(args) => node::local(&args),
    Command::Poll(args) => node::poll(&args),
    Command::Key(command) => key::run(&command),
    Command::Account(command) => account::run(&command),
    Command::Sign(args) => offline::sign(&args),
    Command::CombineSigs(args) => offline::combine(&args),
    Command::Request(args) => request::run(&args),
    Command::Server(args) => match (&args.config, args.chains.clone()) {
      (Some(config), _) => server(config),
      (None, Some(graph)) => node(&NodeConfig {
        port: args.port,
        graph,
        network_id: args.network_id,
        genesis: args.genesis,
        mining: args.mining,
        miner: args
          .miner_account
          .map_or_else(Miner::none, |account| Miner::new(account, args.miner_key)),
        packages: if args.genesis {
          pactbox_network::prelude()
        } else {
          Vec::new()
        },
        indexer: args
          .indexer
          .map(|database| pactbox_server::NodeIndex { database, rest: true }),
        header_stream: !args.no_header_stream,
        persist_dir: args.persist_dir,
        post_quantum: args.post_quantum,
      }),
      (None, None) => ExitCode::FAILURE,
    },
    Command::Lsp => match pactbox_lsp::run_stdio(Some(std::sync::Arc::new(package::EditorPackages))) {
      Ok(()) => ExitCode::SUCCESS,
      Err(e) => {
        eprintln!("pact lsp: {e}");
        ExitCode::FAILURE
      },
    },
  }
}

/// Each file as the reference's `pact FILE`: `Load successful` on stdout;
/// or each failed result on stdout and `Load failed` on stderr; or the
/// uncaught error and `Load failed` on stderr. An abort ends the run, as
/// it ends the reference's process.
fn run(files: &[PathBuf], trace: bool, config: &ReplConfig, style: Style) -> ExitCode {
  let console = if trace { Console::Traced } else { Console::Script };
  let mut ok = true;
  for file in files {
    let mut repl = Repl::new(config.clone(), console);
    let result = repl.run_file(&file.to_string_lossy());
    if let (Ok(()) | Err(pactbox_repl::ReplError::Pact { .. }), Some(report)) = (&result, repl.coverage())
      && let Err(e) = write_coverage(&file.parent().unwrap_or(Path::new("")).join(COVERAGE_FILE), &report)
    {
      eprintln!("pact: {e}");
      ok = false;
    }
    match result {
      Ok(()) => {
        let failures = repl.failures();
        if failures.is_empty() {
          outln!("Load successful");
        } else {
          for f in &failures {
            outln!("{f}");
          }
          eprintln!("{}", style.error("Load failed"));
          ok = false;
        }
      },
      Err(e @ pactbox_repl::ReplError::Io { .. }) => {
        eprintln!("pact: {e}");
        ok = false;
      },
      Err(e @ pactbox_repl::ReplError::Abort(_)) => {
        // GHC's top-level handler ends the abort's message with a blank line.
        eprintln!("pact: {e}\n");
        return ExitCode::FAILURE;
      },
      Err(e) => {
        eprintln!("{}\n{}", style.error_block(&e.to_string()), style.error("Load failed"));
        ok = false;
      },
    }
  }
  if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
