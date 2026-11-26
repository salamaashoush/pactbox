//! `pact`: the interactive REPL, a script runner, a parallel test runner, a
//! static checker, a formatter and a key generator over the kadena-rs
//! crates.

mod builtins;
mod check;
mod fmt;
mod interactive;
mod keygen;
mod style;
mod test;
mod verify;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use clap::{Args, Parser, Subcommand, ValueEnum};
use kda_pact_network::ChainGraph;
use kda_pact_repl::{ChainsConfig, Console, Repl, ReplConfig};
use kda_pact_vm::{GasModel, PACT_VERSION};

use crate::style::Style;

// Measured against the system allocator: 5 to 23 per cent faster on
// every workload in `kda-pact-bench` (see `docs/performance.md`).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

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
  args_conflicts_with_subcommands = true,
  after_help = "With no command and no files, starts the interactive REPL. `pact FILE...` is `pact run FILE...`."
)]
struct Cli {
  #[command(subcommand)]
  command: Option<Command>,

  /// Scripts to run, as with `pact run`.
  files: Vec<PathBuf>,

  /// As with `pact run --coverage`.
  #[arg(short, long)]
  coverage: bool,

  /// As with `pact server`, spelled as the reference spells it.
  #[arg(short = 's', long = "server", value_name = "CONFIG", conflicts_with_all = ["files", "coverage"])]
  server: Option<PathBuf>,

  #[command(flatten)]
  session: SessionArgs,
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
  /// Run the language server on standard input and output.
  Lsp,
  /// Serve the Pact HTTP API (`/send`, `/local`, `/poll`, `/listen`) with
  /// the settings in a YAML config file.
  Server {
    /// The config file: `port`, `persistDir`, `logDir`, `gasLimit`.
    config: PathBuf,
  },
}

#[derive(Args, Clone, Default)]
pub(crate) struct SessionArgs {
  /// Charge gas with this model.
  #[arg(long, value_enum)]
  gas_model: Option<GasModelArg>,

  /// Fail once this much gas is used. Without a limit nothing is metered.
  #[arg(long, value_name = "GAS")]
  gas_limit: Option<u64>,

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
}

fn parse_graph(spec: &str) -> Result<ChainGraph, String> {
  ChainGraph::parse(spec)
    .ok_or_else(|| "expected 1, 2, 3, 10 or 20, or singleton, pair, triangle, petersen or twenty".to_owned())
}

impl SessionArgs {
  pub(crate) fn has_gas_model(&self) -> bool {
    self.gas_model.is_some()
  }

  pub(crate) fn config(&self, coverage: bool) -> ReplConfig {
    ReplConfig {
      gas_model: match self.gas_model {
        Some(GasModelArg::Table) => GasModel::Table,
        Some(GasModelArg::Free) | None => GasModel::Free,
      },
      gas_limit: self.gas_limit,
      coverage,
      chains: self.chains.clone().map(|graph| {
        let mut chains = ChainsConfig::new(graph);
        chains.genesis = self.genesis;
        if let Some(id) = &self.network_id {
          chains.network_id.clone_from(id);
        }
        chains
      }),
    }
  }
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
pub(crate) fn write_coverage(path: &Path, report: &kda_pact_repl::LcovReport) -> std::io::Result<()> {
  let with_path = |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", path.display()));
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir).map_err(with_path)?;
  }
  std::fs::write(path, report.to_string()).map_err(with_path)
}

/// A config the server cannot load is reported on standard output with a
/// zero exit status, as the reference does.
fn server(config: &Path) -> ExitCode {
  let config = match kda_pact_server::ServerConfig::load(config) {
    Ok(c) => c,
    Err(e) => {
      outln!("{e}");
      return ExitCode::SUCCESS;
    },
  };
  match kda_pact_server::serve_blocking(config) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact server: {e}");
      ExitCode::FAILURE
    },
  }
}

fn main() -> ExitCode {
  let cli = Cli::parse();
  let style = Style::detect();
  if let Some(config) = &cli.server {
    return server(config);
  }
  match cli.command {
    None if cli.files.is_empty() => interactive::run(cli.session.config(false), style),
    None => run(&cli.files, false, &cli.session.config(cli.coverage), style),
    Some(Command::Repl(session)) => interactive::run(session.config(false), style),
    Some(Command::Run(args)) => run(&args.files, args.trace, &args.session.config(args.coverage), style),
    Some(Command::Test(args)) => test::run(&args, style),
    Some(Command::Check(args)) => check::run(&args, style),
    Some(Command::Fmt(args)) => fmt::run(&args, style),
    Some(Command::Verify(args)) => verify::run(&args, style),
    Some(Command::Builtins) => {
      builtins::print();
      ExitCode::SUCCESS
    },
    Some(Command::Doc { native }) => builtins::doc(&native),
    Some(Command::Keygen(args)) => keygen::run(&args),
    Some(Command::Server { config }) => server(&config),
    Some(Command::Lsp) => match kda_pact_lsp::run_stdio() {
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
    if let (Ok(()) | Err(kda_pact_repl::ReplError::Pact { .. }), Some(report)) = (&result, repl.coverage())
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
      Err(e @ kda_pact_repl::ReplError::Io { .. }) => {
        eprintln!("pact: {e}");
        ok = false;
      },
      Err(e @ kda_pact_repl::ReplError::Abort(_)) => {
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
