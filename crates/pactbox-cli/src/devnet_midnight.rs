//! `pact devnet midnight`: local Midnight devnet Docker Compose lifecycle
//! (`midnightntwrk/midnight-node`, `midnightntwrk/indexer-standalone`,
//! `midnightntwrk/proof-server`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::style::Style;
use crate::ui;

const DEFAULT_INSTANCE: &str = "default";
const DEFAULT_NODE_PORT: u16 = 9944;
const DEFAULT_INDEXER_PORT: u16 = 8088;
const DEFAULT_PROOF_SERVER_PORT: u16 = 6300;
const DEFAULT_NODE_IMAGE: &str = "midnightntwrk/midnight-node:latest";
const DEFAULT_INDEXER_IMAGE: &str = "midnightntwrk/indexer-standalone:latest";
const DEFAULT_PROOF_SERVER_IMAGE: &str = "midnightntwrk/proof-server:latest";

#[derive(Subcommand)]
pub(crate) enum MidnightCommand {
  /// Start the local Midnight devnet Docker Compose stack (midnight-node,
  /// indexer-standalone, and proof-server).
  Start(StartArgs),
  /// Stop the local Midnight devnet containers (preserving persisted volumes).
  Stop(InstanceArgs),
  /// Show running status and endpoints (`ws://127.0.0.1:9944`, indexer,
  /// `http://127.0.0.1:6300`).
  Status(StatusArgs),
  /// Print or follow container logs for the Midnight devnet stack.
  Logs(LogsArgs),
  /// Stop containers and remove persisted volumes and compose state.
  Reset(InstanceArgs),
}

#[derive(Args, Clone)]
pub(crate) struct InstanceArgs {
  /// Midnight devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,
}

#[derive(Args)]
pub(crate) struct StartArgs {
  /// Midnight devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Local port for `midnight-node` WebSocket RPC (defaults to 9944).
  #[arg(long, value_name = "PORT", default_value_t = DEFAULT_NODE_PORT)]
  node_port: u16,

  /// Local port for `indexer-standalone` HTTP/GraphQL API (defaults to 8088).
  #[arg(long, value_name = "PORT", default_value_t = DEFAULT_INDEXER_PORT)]
  indexer_port: u16,

  /// Local port for `proof-server` HTTP API (defaults to 6300).
  #[arg(long, value_name = "PORT", default_value_t = DEFAULT_PROOF_SERVER_PORT)]
  proof_server_port: u16,

  /// Docker image for `midnight-node`.
  #[arg(long, value_name = "IMAGE", default_value = DEFAULT_NODE_IMAGE)]
  node_image: String,

  /// Docker image for `indexer-standalone`.
  #[arg(long, value_name = "IMAGE", default_value = DEFAULT_INDEXER_IMAGE)]
  indexer_image: String,

  /// Docker image for `proof-server`.
  #[arg(long, value_name = "IMAGE", default_value = DEFAULT_PROOF_SERVER_IMAGE)]
  proof_server_image: String,

  /// Run Docker Compose in the foreground instead of detached (`-d`).
  #[arg(long)]
  foreground: bool,
}

#[derive(Args)]
pub(crate) struct StatusArgs {
  /// Midnight devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Output machine-readable JSON.
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct LogsArgs {
  /// Midnight devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Optional service name (`midnight-node`, `indexer`, or `proof-server`).
  #[arg(value_name = "SERVICE")]
  service: Option<String>,

  /// Number of trailing lines to show.
  #[arg(short = 'n', long, default_value_t = 100)]
  lines: usize,

  /// Follow log output until interrupted.
  #[arg(short, long)]
  follow: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StackConfig {
  name: String,
  node_port: u16,
  indexer_port: u16,
  proof_server_port: u16,
  node_image: String,
  indexer_image: String,
  proof_server_image: String,
}

impl Default for StackConfig {
  fn default() -> Self {
    Self {
      name: DEFAULT_INSTANCE.to_owned(),
      node_port: DEFAULT_NODE_PORT,
      indexer_port: DEFAULT_INDEXER_PORT,
      proof_server_port: DEFAULT_PROOF_SERVER_PORT,
      node_image: DEFAULT_NODE_IMAGE.to_owned(),
      indexer_image: DEFAULT_INDEXER_IMAGE.to_owned(),
      proof_server_image: DEFAULT_PROOF_SERVER_IMAGE.to_owned(),
    }
  }
}

#[derive(Clone, Copy)]
enum ComposeFlavor {
  DockerPlugin,
  Standalone,
}

impl ComposeFlavor {
  fn command(self, project: &str, compose_file: &Path) -> Command {
    let mut cmd = match self {
      Self::DockerPlugin => {
        let mut c = Command::new("docker");
        c.arg("compose");
        c
      },
      Self::Standalone => Command::new("docker-compose"),
    };
    cmd.arg("-p").arg(project).arg("-f").arg(compose_file);
    cmd
  }
}

pub(crate) fn run(command: &MidnightCommand, style: Style) -> Result<(), String> {
  match command {
    MidnightCommand::Start(args) => start(args, style),
    MidnightCommand::Stop(args) => stop(args, style),
    MidnightCommand::Status(args) => status(args, style),
    MidnightCommand::Logs(args) => logs(args),
    MidnightCommand::Reset(args) => reset(args, style),
  }
}

fn validate_instance_name(name: &str) -> Result<(), String> {
  if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
    return Err(format!(
      "invalid Midnight devnet name `{name}`: use ASCII letters, digits, `-` or `_`"
    ));
  }
  Ok(())
}

fn instance_dir(name: &str) -> Result<PathBuf, String> {
  validate_instance_name(name)?;
  let root = if let Some(home) = std::env::var_os("PACT_HOME").filter(|v| !v.is_empty()) {
    PathBuf::from(home).join("devnet")
  } else if let Some(home) = dirs::home_dir() {
    home.join(".pact").join("devnet")
  } else if let Some(cfg) = dirs::config_dir() {
    cfg.join("pact").join("devnet")
  } else {
    return Err("cannot determine home directory; set PACT_HOME".to_owned());
  };
  Ok(root.join("midnight").join(name))
}

fn project_name(name: &str) -> String {
  format!("pact-midnight-{name}")
}

fn check_docker_daemon() -> Result<(), String> {
  let output = Command::new("docker")
    .arg("info")
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .output()
    .map_err(|e| {
      if e.kind() == std::io::ErrorKind::NotFound {
        "Docker CLI (`docker`) was not found on PATH; install Docker Desktop or Docker Engine to use `pact devnet midnight`"
          .to_owned()
      } else {
        format!("failed to invoke `docker info`: {e}")
      }
    })?;
  if !output.status.success() {
    let detail = String::from_utf8_lossy(&output.stderr);
    let first_line = detail.lines().next().map_or_default(str::trim);
    if first_line.is_empty() {
      return Err("Docker daemon is not running; start Docker and retry `pact devnet midnight`".to_owned());
    }
    return Err(format!(
      "Docker daemon is not reachable ({first_line}); start Docker and retry `pact devnet midnight`"
    ));
  }
  Ok(())
}

fn detect_compose() -> Result<ComposeFlavor, String> {
  let plugin_ok = Command::new("docker")
    .args(["compose", "version"])
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status()
    .is_ok_and(|s| s.success());
  if plugin_ok {
    return Ok(ComposeFlavor::DockerPlugin);
  }
  let standalone_ok = Command::new("docker-compose")
    .arg("version")
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status()
    .is_ok_and(|s| s.success());
  if standalone_ok {
    return Ok(ComposeFlavor::Standalone);
  }
  Err("Docker Compose (`docker compose`) was not found; install the Docker Compose plugin and retry".to_owned())
}

fn render_compose_yaml(cfg: &StackConfig) -> String {
  let mut yaml = String::new();
  let _ = writeln!(
    yaml,
    "# Generated by `pact devnet midnight start` (instance: {})",
    cfg.name
  );
  let _ = writeln!(yaml, "services:");
  let _ = writeln!(yaml, "  midnight-node:");
  let _ = writeln!(yaml, "    image: \"{}\"", cfg.node_image);
  let _ = writeln!(yaml, "    restart: unless-stopped");
  let _ = writeln!(yaml, "    environment:");
  let _ = writeln!(yaml, "      CFG_PRESET: \"dev\"");
  let _ = writeln!(yaml, "    ports:");
  let _ = writeln!(yaml, "      - \"127.0.0.1:{}:9944\"", cfg.node_port);
  let _ = writeln!(yaml, "    volumes:");
  let _ = writeln!(yaml, "      - midnight-node-data:/node");
  let _ = writeln!(yaml, "  indexer:");
  let _ = writeln!(yaml, "    image: \"{}\"", cfg.indexer_image);
  let _ = writeln!(yaml, "    restart: unless-stopped");
  let _ = writeln!(yaml, "    depends_on:");
  let _ = writeln!(yaml, "      - midnight-node");
  let _ = writeln!(yaml, "    environment:");
  let _ = writeln!(yaml, "      APP__INFRA__NODE__URL: \"ws://midnight-node:9944\"");
  let _ = writeln!(yaml, "      APP__INFRA__STORAGE__CNN_URL: \"/data/indexer.sqlite\"");
  let _ = writeln!(yaml, "    ports:");
  let _ = writeln!(yaml, "      - \"127.0.0.1:{}:8088\"", cfg.indexer_port);
  let _ = writeln!(yaml, "    volumes:");
  let _ = writeln!(yaml, "      - midnight-indexer-data:/data");
  let _ = writeln!(yaml, "  proof-server:");
  let _ = writeln!(yaml, "    image: \"{}\"", cfg.proof_server_image);
  let _ = writeln!(yaml, "    restart: unless-stopped");
  let _ = writeln!(
    yaml,
    "    command: [\"midnight-proof-server\", \"--network\", \"undeployed\"]"
  );
  let _ = writeln!(yaml, "    ports:");
  let _ = writeln!(yaml, "      - \"127.0.0.1:{}:6300\"", cfg.proof_server_port);
  let _ = writeln!(yaml, "volumes:");
  let _ = writeln!(yaml, "  midnight-node-data:");
  let _ = writeln!(yaml, "  midnight-indexer-data:");
  yaml
}

fn load_config(dir: &Path, name: &str) -> StackConfig {
  let path = dir.join("config.json");
  std::fs::read_to_string(&path)
    .ok()
    .and_then(|t| serde_json::from_str::<StackConfig>(&t).ok())
    .unwrap_or_else(|| StackConfig {
      name: name.to_owned(),
      ..StackConfig::default()
    })
}

fn start(args: &StartArgs, style: Style) -> Result<(), String> {
  check_docker_daemon()?;
  let compose = detect_compose()?;
  let dir = instance_dir(&args.name)?;
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

  let cfg = StackConfig {
    name: args.name.clone(),
    node_port: args.node_port,
    indexer_port: args.indexer_port,
    proof_server_port: args.proof_server_port,
    node_image: args.node_image.clone(),
    indexer_image: args.indexer_image.clone(),
    proof_server_image: args.proof_server_image.clone(),
  };

  let compose_path = dir.join("docker-compose.yml");
  std::fs::write(&compose_path, render_compose_yaml(&cfg)).map_err(|e| format!("{}: {e}", compose_path.display()))?;
  let config_path = dir.join("config.json");
  let config_json = serde_json::to_string_pretty(&cfg).map_err(|e| format!("failed to serialize config: {e}"))?;
  std::fs::write(&config_path, config_json).map_err(|e| format!("{}: {e}", config_path.display()))?;

  let project = project_name(&args.name);
  let mut cmd = compose.command(&project, &compose_path);
  cmd.arg("up");
  if !args.foreground {
    cmd.arg("-d");
  }
  let status = cmd
    .status()
    .map_err(|e| format!("failed to run docker compose up: {e}"))?;
  if !status.success() {
    return Err(format!(
      "docker compose up exited with status {}; run `pact devnet midnight logs --name {}` for details",
      status, args.name
    ));
  }

  if style.is_rich_tty() {
    ui::print_header(&format!(
      "Midnight Devnet {}  {}",
      ui::cyan(&args.name),
      ui::badge_ok("running")
    ));
    let kw = 13;
    ui::print_kv("Node WS", &ui::url(&format!("ws://127.0.0.1:{}", cfg.node_port)), kw);
    ui::print_kv(
      "Indexer",
      &ui::url(&format!("http://127.0.0.1:{}", cfg.indexer_port)),
      kw,
    );
    ui::print_kv(
      "Proof server",
      &ui::url(&format!("http://127.0.0.1:{}", cfg.proof_server_port)),
      kw,
    );
    ui::print_kv("Compose file", &ui::path(&ui::rel_path(&compose_path)), kw);
    if !args.foreground {
      let suffix = if args.name == DEFAULT_INSTANCE {
        String::new()
      } else {
        format!(" --name {}", args.name)
      };
      let status_cmd = format!("pact devnet midnight status{suffix}");
      let logs_cmd = format!("pact devnet midnight logs -f{suffix}");
      let stop_cmd = format!("pact devnet midnight stop{suffix}");
      ui::print_next_steps(&[("status", &status_cmd), ("logs", &logs_cmd), ("stop", &stop_cmd)]);
    }
  } else {
    crate::outln!("{} Midnight devnet running: {}", style.pass("ok"), args.name);
    crate::outln!("  Node WS:      ws://127.0.0.1:{}", cfg.node_port);
    crate::outln!("  Indexer:      http://127.0.0.1:{}", cfg.indexer_port);
    crate::outln!("  Proof server: http://127.0.0.1:{}", cfg.proof_server_port);
    crate::outln!("  Compose file: {}", compose_path.display());
  }
  Ok(())
}

fn stop(args: &InstanceArgs, style: Style) -> Result<(), String> {
  check_docker_daemon()?;
  let compose = detect_compose()?;
  let dir = instance_dir(&args.name)?;
  let compose_path = dir.join("docker-compose.yml");
  if !compose_path.is_file() {
    if style.is_rich_tty() {
      crate::outln!(
        "{}",
        ui::info(&format!(
          "Midnight devnet {} is not configured (nothing to stop)",
          ui::cyan(&args.name)
        ))
      );
    } else {
      crate::outln!("Midnight devnet `{}` is not configured (nothing to stop)", args.name);
    }
    return Ok(());
  }

  let project = project_name(&args.name);
  let status = compose
    .command(&project, &compose_path)
    .arg("down")
    .status()
    .map_err(|e| format!("failed to run docker compose down: {e}"))?;
  if !status.success() {
    return Err(format!("docker compose down exited with status {status}"));
  }
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!("Midnight devnet stopped: {}", ui::cyan(&args.name)))
    );
  } else {
    crate::outln!("{} Midnight devnet stopped: {}", style.pass("ok"), args.name);
  }
  Ok(())
}

struct Endpoints {
  node_ws: String,
  indexer: String,
  proof_server: String,
}

impl Endpoints {
  fn from_config(cfg: &StackConfig) -> Self {
    Self {
      node_ws: format!("ws://127.0.0.1:{}", cfg.node_port),
      indexer: format!("http://127.0.0.1:{}", cfg.indexer_port),
      proof_server: format!("http://127.0.0.1:{}", cfg.proof_server_port),
    }
  }

  fn to_json(&self) -> serde_json::Value {
    json!({
      "node_ws": self.node_ws,
      "indexer": self.indexer,
      "proof_server": self.proof_server,
    })
  }
}

fn status(args: &StatusArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let compose_path = dir.join("docker-compose.yml");
  let endpoints = Endpoints::from_config(&load_config(&dir, &args.name));

  if !compose_path.is_file() {
    if args.json {
      crate::outln!(
        "{}",
        json!({
          "name": args.name,
          "configured": false,
          "running": false,
          "endpoints": endpoints.to_json(),
          "services": [],
        })
      );
    } else if style.is_rich_tty() {
      ui::print_header(&format!(
        "Midnight Devnet {}  {}",
        ui::cyan(&args.name),
        ui::badge_fail("stopped")
      ));
      crate::outln!("  {}", ui::info("not initialized"));
      let start_cmd = if args.name == DEFAULT_INSTANCE {
        "pact devnet midnight start".to_owned()
      } else {
        format!("pact devnet midnight start --name {}", args.name)
      };
      ui::print_next_steps(&[("start", &start_cmd)]);
    } else {
      crate::outln!(
        "Midnight devnet `{}`: {} (not initialized; run `pact devnet midnight start`)",
        args.name,
        style.dim("stopped")
      );
    }
    return Ok(());
  }

  if let Err(docker_err) = check_docker_daemon() {
    if args.json {
      crate::outln!(
        "{}",
        json!({
          "name": args.name,
          "configured": true,
          "running": false,
          "docker_error": docker_err,
          "endpoints": endpoints.to_json(),
          "services": [],
        })
      );
      return Ok(());
    }
    return Err(docker_err);
  }

  let (services, any_running) = query_compose_services(&args.name, &compose_path)?;
  render_status(args, &endpoints, &services, any_running, style);
  Ok(())
}

struct ServiceStatus {
  service: String,
  state: String,
  detail: String,
}

fn query_compose_services(name: &str, compose_path: &Path) -> Result<(Vec<ServiceStatus>, bool), String> {
  let compose = detect_compose()?;
  let project = project_name(name);
  let output = compose
    .command(&project, compose_path)
    .args(["ps", "--format", "{{.Service}}\t{{.State}}\t{{.Status}}"])
    .output()
    .map_err(|e| format!("failed to run docker compose ps: {e}"))?;

  let stdout = String::from_utf8_lossy(&output.stdout);
  let mut services = Vec::new();
  let mut any_running = false;
  for line in stdout.lines() {
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }
    let mut parts = trimmed.split('\t');
    let service = parts.next().unwrap_or_default().to_owned();
    let state = parts.next().unwrap_or_default().to_owned();
    let detail = parts.next().unwrap_or_default().to_owned();
    if state.eq_ignore_ascii_case("running") {
      any_running = true;
    }
    services.push(ServiceStatus { service, state, detail });
  }
  Ok((services, any_running))
}

fn render_status(
  args: &StatusArgs,
  endpoints: &Endpoints,
  services: &[ServiceStatus],
  any_running: bool,
  style: Style,
) {
  if args.json {
    let svc_json: Vec<serde_json::Value> = services
      .iter()
      .map(|svc| {
        json!({
          "service": svc.service,
          "state": svc.state,
          "status": svc.detail,
        })
      })
      .collect();
    crate::outln!(
      "{}",
      json!({
        "name": args.name,
        "configured": true,
        "running": any_running,
        "endpoints": endpoints.to_json(),
        "services": svc_json,
      })
    );
    return;
  }

  if style.is_rich_tty() {
    let badge = if any_running {
      ui::badge_ok("running")
    } else {
      ui::badge_fail("stopped")
    };
    ui::print_header(&format!("Midnight Devnet {}  {badge}", ui::cyan(&args.name)));
    let kw = 13;
    ui::print_kv("Node WS", &ui::url(&endpoints.node_ws), kw);
    ui::print_kv("Indexer", &ui::url(&endpoints.indexer), kw);
    ui::print_kv("Proof server", &ui::url(&endpoints.proof_server), kw);
    if services.is_empty() {
      ui::print_kv("Services", &ui::dim("none active"), kw);
    } else {
      ui::print_section("Services");
      let mut table = ui::Table::new(&["Service", "State", "Status"]).flex(2);
      for svc in services {
        let state_cell = if svc.state.eq_ignore_ascii_case("running") {
          ui::green(&svc.state)
        } else {
          ui::dim(&svc.state)
        };
        table.row([ui::bold(&svc.service), state_cell, ui::dim(&svc.detail)]);
      }
      table.print();
    }
    return;
  }

  let badge = if any_running {
    style.pass("running")
  } else {
    style.dim("stopped")
  };
  crate::outln!("Midnight devnet `{}`: {badge}", args.name);
  crate::outln!("  Node WS:      {}", endpoints.node_ws);
  crate::outln!("  Indexer:      {}", endpoints.indexer);
  crate::outln!("  Proof server: {}", endpoints.proof_server);
  if services.is_empty() {
    crate::outln!("  Services:     none active");
  } else {
    for svc in services {
      crate::outln!("  - {}: {} ({})", svc.service, svc.state, svc.detail);
    }
  }
}

fn logs(args: &LogsArgs) -> Result<(), String> {
  check_docker_daemon()?;
  let compose = detect_compose()?;
  let dir = instance_dir(&args.name)?;
  let compose_path = dir.join("docker-compose.yml");
  if !compose_path.is_file() {
    return Err(format!(
      "Midnight devnet `{}` is not initialized; start it with `pact devnet midnight start`",
      args.name
    ));
  }

  let project = project_name(&args.name);
  let mut cmd = compose.command(&project, &compose_path);
  cmd.args(["logs", "--tail", &args.lines.to_string()]);
  if args.follow {
    cmd.arg("-f");
  }
  if let Some(service) = &args.service {
    cmd.arg(service);
  }
  let status = cmd
    .status()
    .map_err(|e| format!("failed to run docker compose logs: {e}"))?;
  if !status.success() {
    return Err(format!("docker compose logs exited with status {status}"));
  }
  Ok(())
}

fn reset(args: &InstanceArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let compose_path = dir.join("docker-compose.yml");
  if compose_path.is_file() {
    check_docker_daemon()?;
    let compose = detect_compose()?;
    let project = project_name(&args.name);
    let status = compose
      .command(&project, &compose_path)
      .args(["down", "-v", "--remove-orphans"])
      .status()
      .map_err(|e| format!("failed to run docker compose down -v: {e}"))?;
    if !status.success() {
      return Err(format!("docker compose down -v exited with status {status}"));
    }
  }

  if dir.exists() {
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  }
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!("Midnight devnet reset: {}", ui::cyan(&args.name)))
    );
  } else {
    crate::outln!("{} Midnight devnet reset: {}", style.pass("ok"), args.name);
  }
  Ok(())
}
