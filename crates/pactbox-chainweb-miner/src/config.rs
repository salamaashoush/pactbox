//! The miner's configuration, as chainweb-mining-client reads it: its
//! defaults, then each `--config-file` (YAML or JSON, the keys camelCase)
//! in the order given, then the command line. `--print-config` prints the
//! result.

use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::str::FromStr;

use clap::Parser;
use pactbox_api::parse_yaml;
use pactbox_value::json::{Json, string};

use crate::log::Level;
use crate::stratum::Difficulty;
use crate::ui::{self, ColorMode};

#[derive(Parser, Debug, Default)]
#[command(
  name = "pactbox-chainweb-miner",
  version,
  about = "A mining client for Chainweb nodes",
  styles = ui::clap_styles(),
  max_term_width = 100
)]
pub struct Cli {
  /// Configuration file in YAML or JSON format; files are read in the
  /// order given.
  #[arg(long = "config-file", value_name = "FILE", help_heading = "Connection")]
  pub config_files: Vec<PathBuf>,
  /// Print the configuration and exit.
  #[arg(long, help_heading = "Utilities")]
  pub print_config: bool,
  /// List detected CPU and GPU mining devices and exit.
  #[arg(long, help_heading = "Utilities")]
  pub list_devices: bool,
  /// Benchmark local CPU and GPU Blake2s hash rates and exit.
  #[arg(long, help_heading = "Utilities")]
  pub benchmark: bool,
  /// Hashes per second (only relevant for mining simulation, ignored by
  /// the cpu worker), with an SI or binary unit prefix: 100K, 2.5G, 1Mi.
  #[arg(short = 'r', long, help_heading = "Miner")]
  pub hash_rate: Option<String>,
  /// Node to which to connect.
  #[arg(short = 'n', long, value_name = "DOMAIN:PORT", help_heading = "Connection")]
  pub node: Option<String>,
  #[command(flatten)]
  pub tls: Tls,
  #[command(flatten)]
  pub insecure: Insecure,
  /// Public key for the mining rewards account.
  #[arg(short = 'k', long, help_heading = "Miner")]
  pub public_key: Option<String>,
  /// Account for the mining rewards (default: public key prefixed with
  /// `k:`).
  #[arg(short = 'a', long, help_heading = "Miner")]
  pub account: Option<String>,
  /// Number of concurrent mining threads, each on its own work.
  #[arg(short = 'c', long, help_heading = "Miner")]
  pub thread_count: Option<u64>,
  /// Threads the cpu worker hashes on, shared among the mining threads;
  /// by default one per core.
  #[arg(long, help_heading = "Miner")]
  pub threads: Option<usize>,
  /// A GPU the gpu worker mines on, by its number in `--list-devices`;
  /// may be repeated. By default every GPU.
  #[arg(long = "gpu-device", help_heading = "Miner")]
  pub gpu_devices: Vec<usize>,
  #[command(flatten)]
  pub generate_key: GenerateKey,
  /// Level at which log messages are written to the console.
  #[arg(short = 'l', long, value_name = "error|warn|info|debug", help_heading = "Output")]
  pub log_level: Option<String>,
  #[command(flatten)]
  pub output: OutputOptions,
  /// The type of mining worker that is used.
  #[arg(
    short = 'w',
    long,
    value_name = "cpu|gpu|cpu+gpu|external|simulation|stratum|constant-delay|on-demand",
    help_heading = "Miner"
  )]
  pub worker: Option<String>,
  /// Command that is used to call an external worker. When the command is
  /// called the target value is added as last parameter to the command
  /// line.
  #[arg(long = "external-worker-cmd", help_heading = "Miner")]
  pub external_worker_command: Option<String>,
  /// The port on which the stratum server listens.
  #[arg(long, help_heading = "Stratum & On-Demand")]
  pub stratum_port: Option<u16>,
  /// Network interface that the stratum server binds to.
  #[arg(long, help_heading = "Stratum & On-Demand")]
  pub stratum_interface: Option<String>,
  /// How the difficulty for stratum mining shares is chosen: "block" for
  /// the target of the most recent job, or a number between 0 and 256, a
  /// fixed difficulty as logarithm of base 2 (number of leading zeros).
  #[arg(long, help_heading = "Stratum & On-Demand")]
  pub stratum_difficulty: Option<String>,
  /// Rate (in milliseconds) at which a stratum worker thread emits jobs.
  #[arg(short = 's', long, help_heading = "Stratum & On-Demand")]
  pub stratum_rate: Option<u64>,
  /// Time (in seconds) at which a constant-delay worker emits blocks.
  #[arg(long, help_heading = "Miner")]
  pub constant_delay_block_time: Option<u64>,
  /// Network interface that the on-demand mining server binds to.
  #[arg(long, help_heading = "Stratum & On-Demand")]
  pub on_demand_interface: Option<String>,
  /// Port on which the on-demand mining server listens.
  #[arg(long, help_heading = "Stratum & On-Demand")]
  pub on_demand_port: Option<u16>,
  /// The default timeout (in microseconds) of HTTP requests made by the
  /// miner, for example to the node.
  #[arg(long = "default-http-timeout", help_heading = "Connection")]
  pub default_http_timeout: Option<u64>,
}

/// Terminal output presentation options (`--color`, `--quiet`, `--json`).
#[derive(clap::Args, Debug, Default)]
pub struct OutputOptions {
  /// When to use terminal colours: auto, always, or never.
  #[arg(long, value_enum, default_value_t = ColorMode::Auto, help_heading = "Output")]
  pub color: ColorMode,
  /// Suppress startup banner and incidental info logs.
  #[arg(short = 'q', long, help_heading = "Output")]
  pub quiet: bool,
  /// Emit machine-readable JSON for utility flags (`--list-devices`,
  /// `--benchmark`, `--generate-key`, `--print-config`).
  #[arg(long, help_heading = "Output")]
  pub json: bool,
}

/// `--tls` and `--no-tls`, the last given winning.
#[derive(clap::Args, Debug, Default)]
pub struct Tls {
  /// Use TLS to connect to node.
  #[arg(short = 't', long, overrides_with = "no_tls", help_heading = "Connection")]
  pub tls: bool,
  /// Disable TLS (overrides `--tls`).
  #[arg(long, overrides_with = "tls", help_heading = "Connection")]
  pub no_tls: bool,
}

/// `--insecure` and `--no-insecure`.
#[derive(clap::Args, Debug, Default)]
pub struct Insecure {
  /// Accept self-signed TLS certificates.
  #[arg(short = 'x', long, overrides_with = "no_insecure", help_heading = "Connection")]
  pub insecure: bool,
  /// Verify TLS certificates (overrides `--insecure`).
  #[arg(long, overrides_with = "insecure", help_heading = "Connection")]
  pub no_insecure: bool,
}

/// `--generate-key` and `--no-generate-key`.
#[derive(clap::Args, Debug, Default)]
pub struct GenerateKey {
  /// Generate a new key pair and exit.
  #[arg(long, overrides_with = "no_generate_key", help_heading = "Utilities")]
  pub generate_key: bool,
  /// Do not generate a key pair (overrides `--generate-key`).
  #[arg(long, overrides_with = "generate_key", help_heading = "Utilities")]
  pub no_generate_key: bool,
}

/// A flag pair's word, if either was given.
fn either(yes: bool, no: bool) -> Option<bool> {
  (yes || no).then_some(yes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerKind {
  Cpu,
  Gpu,
  CpuGpu,
  External,
  Stratum,
  OnDemand,
  Simulation,
  ConstantDelay,
}

impl FromStr for WorkerKind {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    Ok(match s.to_lowercase().as_str() {
      "cpu" => Self::Cpu,
      "gpu" => Self::Gpu,
      "cpu+gpu" => Self::CpuGpu,
      "external" => Self::External,
      "stratum" => Self::Stratum,
      "simulation" => Self::Simulation,
      "constant-delay" => Self::ConstantDelay,
      "on-demand" => Self::OnDemand,
      _ => return Err(format!("unknown worker configuraton: {s}")),
    })
  }
}

impl WorkerKind {
  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Cpu => "cpu",
      Self::Gpu => "gpu",
      Self::CpuGpu => "cpu+gpu",
      Self::External => "external",
      Self::Stratum => "stratum",
      Self::Simulation => "simulation",
      Self::ConstantDelay => "constant-delay",
      Self::OnDemand => "on-demand",
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
  /// Hashes per second.
  pub hash_rate: u128,
  /// `host:port`.
  pub node: String,
  pub use_tls: bool,
  pub insecure: bool,
  pub public_key: String,
  pub account: Option<String>,
  pub thread_count: u64,
  /// The cpu worker's hashing threads; `None` for one per core.
  pub threads: Option<usize>,
  /// The GPUs the gpu worker uses; empty for all.
  pub gpu_devices: Vec<usize>,
  pub generate_key: bool,
  pub log_level: Level,
  pub worker: WorkerKind,
  pub external_worker_command: String,
  pub stratum_port: u16,
  pub stratum_interface: String,
  pub stratum_difficulty: Difficulty,
  /// Milliseconds.
  pub stratum_rate: u64,
  pub on_demand_port: u16,
  pub on_demand_interface: String,
  /// Seconds.
  pub constant_delay_block_time: u64,
  /// Microseconds.
  pub default_http_timeout: u64,
}

impl Default for Config {
  fn default() -> Self {
    Self {
      hash_rate: 1_000_000,
      node: "localhost:1848".to_owned(),
      use_tls: false,
      insecure: false,
      public_key: String::new(),
      account: None,
      thread_count: 2,
      threads: None,
      gpu_devices: Vec::new(),
      generate_key: false,
      log_level: Level::Info,
      worker: WorkerKind::Stratum,
      external_worker_command: "echo 'no external worker command configured' && /bin/false".to_owned(),
      stratum_port: 1917,
      stratum_interface: "*".to_owned(),
      stratum_difficulty: Difficulty::Block,
      stratum_rate: 1000,
      on_demand_port: 1917,
      on_demand_interface: "*".to_owned(),
      constant_delay_block_time: 30,
      default_http_timeout: 1_000_000,
    }
  }
}

impl Config {
  /// The defaults, the files and then the command line.
  ///
  /// # Errors
  ///
  /// A file that cannot be read or a value that is not one.
  pub fn load(cli: &Cli) -> Result<Self, String> {
    let mut c = Self::default();
    for path in &cli.config_files {
      let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
      let json = parse_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))?;
      c.apply_file(&json).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    c.apply_cli(cli)?;
    Ok(c)
  }

  fn apply_file(&mut self, json: &Json) -> Result<(), String> {
    let Json::Object(o) = json else {
      return Err("expected an object".to_owned());
    };
    let text = |key: &str| -> Result<Option<String>, String> {
      match o.get(key) {
        None => Ok(None),
        Some(Json::String(s)) => Ok(Some(s.clone())),
        Some(Json::Number(n)) => Ok(Some(n.clone())),
        Some(_) => Err(format!("{key}: expected a string")),
      }
    };
    let flag = |key: &str| -> Result<Option<bool>, String> {
      match o.get(key) {
        None => Ok(None),
        Some(Json::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{key}: expected a boolean")),
      }
    };
    let number = |key: &str| -> Result<Option<u64>, String> {
      text(key)?
        .map(|n| n.parse().map_err(|_| format!("{key}: expected a natural number")))
        .transpose()
    };
    let port = |key: &str| -> Result<Option<u16>, String> {
      number(key)?
        .map(|n| u16::try_from(n).map_err(|_| format!("{key}: not a port")))
        .transpose()
    };
    if let Some(r) = text("hashRate")? {
      self.hash_rate = parse_hash_rate(&r)?;
    }
    set(&mut self.node, text("node")?);
    set(&mut self.use_tls, flag("useTls")?);
    set(&mut self.insecure, flag("insecure")?);
    set(&mut self.public_key, text("publicKey")?);
    if o.contains_key("account") {
      self.account = match o.get("account") {
        Some(Json::Null) => None,
        _ => text("account")?,
      };
    }
    set(&mut self.thread_count, number("threadCount")?);
    if let Some(n) = number("threads")? {
      self.threads = Some(usize::try_from(n).map_err(|_| "threads: too many".to_owned())?);
    }
    if let Some(devices) = o.get("gpuDevices") {
      self.gpu_devices = devices
        .as_array()
        .and_then(|d| {
          d.iter()
            .map(|n| match n {
              Json::Number(n) => n.parse().ok(),
              _ => None,
            })
            .collect()
        })
        .ok_or("gpuDevices: expected a list of device numbers")?;
    }
    set(&mut self.generate_key, flag("generateKey")?);
    if let Some(l) = text("logLevel")? {
      self.log_level = l.parse()?;
    }
    if let Some(w) = text("worker")? {
      self.worker = w.parse()?;
    }
    set(&mut self.external_worker_command, text("externalWorkerCommand")?);
    set(&mut self.stratum_port, port("stratumPort")?);
    set(&mut self.stratum_interface, text("stratumInterface")?);
    if let Some(d) = text("stratumDifficulty")? {
      self.stratum_difficulty = d.parse()?;
    }
    set(&mut self.stratum_rate, number("stratumRate")?);
    set(&mut self.on_demand_port, port("onDemandPort")?);
    set(&mut self.on_demand_interface, text("onDemandInterface")?);
    set(&mut self.constant_delay_block_time, number("constantDelayBlockTime")?);
    set(&mut self.default_http_timeout, number("defaultHTTPTimeout")?);
    Ok(())
  }

  fn apply_cli(&mut self, cli: &Cli) -> Result<(), String> {
    if let Some(r) = &cli.hash_rate {
      self.hash_rate = parse_hash_rate(r)?;
    }
    set(&mut self.node, cli.node.clone());
    set(&mut self.use_tls, either(cli.tls.tls, cli.tls.no_tls));
    set(
      &mut self.insecure,
      either(cli.insecure.insecure, cli.insecure.no_insecure),
    );
    set(&mut self.public_key, cli.public_key.clone());
    if cli.account.is_some() {
      self.account.clone_from(&cli.account);
    }
    set(&mut self.thread_count, cli.thread_count);
    if cli.threads.is_some() {
      self.threads = cli.threads;
    }
    if !cli.gpu_devices.is_empty() {
      self.gpu_devices.clone_from(&cli.gpu_devices);
    }
    set(
      &mut self.generate_key,
      either(cli.generate_key.generate_key, cli.generate_key.no_generate_key),
    );
    if let Some(l) = &cli.log_level {
      self.log_level = l.parse()?;
    }
    if let Some(w) = &cli.worker {
      self.worker = w.parse()?;
    }
    set(&mut self.external_worker_command, cli.external_worker_command.clone());
    set(&mut self.stratum_port, cli.stratum_port);
    set(&mut self.stratum_interface, cli.stratum_interface.clone());
    if let Some(d) = &cli.stratum_difficulty {
      self.stratum_difficulty = d.parse()?;
    }
    set(&mut self.stratum_rate, cli.stratum_rate);
    set(&mut self.on_demand_port, cli.on_demand_port);
    set(&mut self.on_demand_interface, cli.on_demand_interface.clone());
    set(&mut self.constant_delay_block_time, cli.constant_delay_block_time);
    set(&mut self.default_http_timeout, cli.default_http_timeout);
    Ok(())
  }

  /// The configuration as YAML, its keys in order, as a configuration file
  /// takes it.
  #[must_use]
  pub fn to_yaml(&self) -> String {
    let quoted = |s: &str| {
      let mut out = String::new();
      string(&mut out, s);
      out
    };
    let mut out = String::new();
    let mut line = |key: &str, value: String| {
      let _ = writeln!(out, "{key}: {value}");
    };
    line(
      "account",
      self.account.as_deref().map_or_else(|| "null".to_owned(), quoted),
    );
    line("constantDelayBlockTime", self.constant_delay_block_time.to_string());
    line("defaultHTTPTimeout", self.default_http_timeout.to_string());
    line("externalWorkerCommand", quoted(&self.external_worker_command));
    line("generateKey", self.generate_key.to_string());
    let devices: Vec<String> = self.gpu_devices.iter().map(ToString::to_string).collect();
    line("gpuDevices", format!("[{}]", devices.join(", ")));
    line("hashRate", self.hash_rate.to_string());
    line("insecure", self.insecure.to_string());
    line("logLevel", self.log_level.to_string());
    line("node", quoted(&self.node));
    line("onDemandInterface", quoted(&self.on_demand_interface));
    line("onDemandPort", self.on_demand_port.to_string());
    line("publicKey", quoted(&self.public_key));
    line(
      "stratumDifficulty",
      match self.stratum_difficulty {
        Difficulty::Block => quoted("block"),
        Difficulty::Level(l) => l.to_string(),
      },
    );
    line("stratumInterface", quoted(&self.stratum_interface));
    line("stratumPort", self.stratum_port.to_string());
    line("stratumRate", self.stratum_rate.to_string());
    line("threadCount", self.thread_count.to_string());
    line(
      "threads",
      self.threads.map_or_else(|| "null".to_owned(), |t| t.to_string()),
    );
    line("useTls", self.use_tls.to_string());
    line("worker", self.worker.name().to_owned());
    out
  }

  /// The configuration as compact JSON, matching the YAML keys in order.
  #[must_use]
  pub fn to_json(&self) -> String {
    let quoted = |s: &str| {
      let mut out = String::new();
      string(&mut out, s);
      out
    };
    let devices: Vec<String> = self.gpu_devices.iter().map(ToString::to_string).collect();
    let fields: [(&str, String); 21] = [
      (
        "account",
        self.account.as_deref().map_or_else(|| "null".to_owned(), quoted),
      ),
      ("constantDelayBlockTime", self.constant_delay_block_time.to_string()),
      ("defaultHTTPTimeout", self.default_http_timeout.to_string()),
      ("externalWorkerCommand", quoted(&self.external_worker_command)),
      ("generateKey", self.generate_key.to_string()),
      ("gpuDevices", format!("[{}]", devices.join(","))),
      ("hashRate", self.hash_rate.to_string()),
      ("insecure", self.insecure.to_string()),
      ("logLevel", quoted(&self.log_level.to_string())),
      ("node", quoted(&self.node)),
      ("onDemandInterface", quoted(&self.on_demand_interface)),
      ("onDemandPort", self.on_demand_port.to_string()),
      ("publicKey", quoted(&self.public_key)),
      (
        "stratumDifficulty",
        match self.stratum_difficulty {
          Difficulty::Block => quoted("block"),
          Difficulty::Level(l) => l.to_string(),
        },
      ),
      ("stratumInterface", quoted(&self.stratum_interface)),
      ("stratumPort", self.stratum_port.to_string()),
      ("stratumRate", self.stratum_rate.to_string()),
      ("threadCount", self.thread_count.to_string()),
      (
        "threads",
        self.threads.map_or_else(|| "null".to_owned(), |t| t.to_string()),
      ),
      ("useTls", self.use_tls.to_string()),
      ("worker", quoted(self.worker.name())),
    ];
    let body: Vec<String> = fields.into_iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
    format!("{{{}}}", body.join(","))
  }
}

fn set<T>(slot: &mut T, value: Option<T>) {
  if let Some(v) = value {
    *slot = v;
  }
}

/// A number with an optional SI or binary unit prefix, as
/// chainweb-mining-client reads one: `100K`, `2.5G`, `1Mi`, `1da`.
///
/// # Errors
///
/// Text that is not one.
pub fn parse_hash_rate(text: &str) -> Result<u128, String> {
  let bad = || format!("not a hash rate: {text}");
  let split = text
    .find(|c: char| !(c.is_ascii_digit() || c == '.'))
    .unwrap_or(text.len());
  let (number, prefix) = text.split_at(split);
  let si = |e: u32| 10u128.pow(e);
  let bin = |e: u32| 1024u128.pow(e);
  let scale = match prefix {
    "" => 1,
    "da" => si(1),
    "h" => si(2),
    "K" | "k" => si(3),
    "M" => si(6),
    "G" => si(9),
    "T" => si(12),
    "P" => si(15),
    "E" => si(18),
    "Z" => si(21),
    "Y" => si(24),
    "Ki" | "ki" => bin(1),
    "Mi" => bin(2),
    "Gi" => bin(3),
    "Ti" => bin(4),
    "Pi" => bin(5),
    "Ei" => bin(6),
    "Zi" => bin(7),
    "Yi" => bin(8),
    _ => return Err(bad()),
  };
  let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
  if whole.is_empty() || (number.contains('.') && fraction.is_empty()) {
    return Err(bad());
  }
  let whole: u128 = whole.parse().map_err(|_| bad())?;
  let mut rate = whole.checked_mul(scale).ok_or_else(bad)?;
  if !fraction.is_empty() {
    let places = u32::try_from(fraction.len()).map_err(|_| bad())?;
    let digits: u128 = fraction.parse().map_err(|_| bad())?;
    let ten = 10u128.checked_pow(places).ok_or_else(bad)?;
    rate = rate.saturating_add(digits.saturating_mul(scale) / ten);
  }
  Ok(rate)
}

/// The address an interface name and port bind: `*`, `*4` and `!4` any
/// IPv4 address, `*6` and `!6` any IPv6 address, otherwise an address or
/// a host name.
///
/// # Errors
///
/// A host name that does not resolve.
pub fn bind_address(interface: &str, port: u16) -> Result<SocketAddr, String> {
  let ip = match interface {
    "*" | "*4" | "!4" => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    "*6" | "!6" => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    host => match host.parse::<IpAddr>() {
      Ok(ip) => ip,
      Err(_) => {
        return (host, port)
          .to_socket_addrs()
          .ok()
          .and_then(|mut a| a.next())
          .ok_or_else(|| format!("cannot resolve {host}"));
      },
    },
  };
  Ok(SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hash_rates_take_unit_prefixes() {
    assert_eq!(parse_hash_rate("1000"), Ok(1000));
    assert_eq!(parse_hash_rate("100K"), Ok(100_000));
    assert_eq!(parse_hash_rate("2.5G"), Ok(2_500_000_000));
    assert_eq!(parse_hash_rate("1Mi"), Ok(1_048_576));
    assert_eq!(parse_hash_rate("3da"), Ok(30));
    assert!(parse_hash_rate("1X").is_err());
    assert!(parse_hash_rate("K").is_err());
  }

  #[test]
  fn files_then_the_command_line() {
    let mut c = Config::default();
    let file =
      parse_yaml("worker: cpu\nthreadCount: 4\nuseTls: true\nstratumDifficulty: 20\nhashRate: 2M\n").expect("yaml");
    c.apply_file(&file).expect("a configuration");
    assert_eq!(c.worker, WorkerKind::Cpu);
    assert_eq!(c.thread_count, 4);
    assert!(c.use_tls);
    assert_eq!(c.stratum_difficulty, Difficulty::Level(20));
    assert_eq!(c.hash_rate, 2_000_000);
    let cli = Cli::parse_from([
      "pactbox-chainweb-miner",
      "--no-tls",
      "-c",
      "8",
      "--stratum-difficulty",
      "block",
    ]);
    c.apply_cli(&cli).expect("flags");
    assert!(!c.use_tls);
    assert_eq!(c.thread_count, 8);
    assert_eq!(c.stratum_difficulty, Difficulty::Block);
    assert!(c.to_yaml().contains("worker: cpu\n"));
    assert!(Json::parse(&c.to_json()).is_some());
    assert!("300".parse::<Difficulty>().is_err());
  }

  #[test]
  fn cli_parses_ui_and_utility_flags_without_collision() {
    let cli = Cli::parse_from([
      "pactbox-chainweb-miner",
      "--color",
      "never",
      "-q",
      "--json",
      "--list-devices",
      "--benchmark",
      "-w",
      "cpu",
      "-c",
      "4",
      "-n",
      "localhost:1848",
    ]);
    assert_eq!(cli.output.color, ColorMode::Never);
    assert!(cli.output.quiet);
    assert!(cli.output.json);
    assert!(cli.list_devices);
    assert!(cli.benchmark);
    assert_eq!(cli.worker.as_deref(), Some("cpu"));
    assert_eq!(cli.thread_count, Some(4));
  }
}
