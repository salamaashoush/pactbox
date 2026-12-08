//! A mining client for Chainweb nodes, as chainweb-mining-client 0.8 is
//! one: it asks a node's mining API for work, has a worker solve it, and
//! posts the solution, dropping work the node's update stream says went
//! stale. Workers: proof of work on the CPU's cores and on GPUs, a
//! Stratum server for ASICs, an external program, and workers that do no
//! work for test networks (on demand, at a constant delay, or simulating a
//! hash rate).

pub mod client;
pub mod config;
pub mod log;
pub mod mine;
pub mod stratum;
pub mod target;
pub mod ui;
pub mod worker;

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pactbox_chainweb_header::Work;
use pactbox_crypto::BLAKE2S_LANES;
use pactbox_value::json::string as json_string;

use crate::client::{Client, Connection, Info};
use crate::config::{Config, WorkerKind, bind_address};
use crate::log::{Level, Logger};
use crate::stratum::Stratum;
use crate::ui::Table;
use crate::worker::gpu::{AdapterInfo, Gpu, adapter_info, adapters};
use crate::worker::{ConstantDelay, Cpu, External, OnDemand, Race, Search, Simulation, Stop, Worker};

/// Summary of the active worker(s) for the startup banner.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorkerSummary {
  pub cpu: Option<(usize, usize)>,
  pub gpus: Vec<GpuSummary>,
  pub stratum_addr: Option<SocketAddr>,
  pub on_demand_addr: Option<SocketAddr>,
}

/// Summary of one initialized GPU worker.
#[derive(Clone, Debug)]
pub(crate) struct GpuSummary {
  pub info: AdapterInfo,
  pub workgroup: u32,
  pub per_invocation: u32,
  pub tuned_rate: u128,
}

/// Mines with `config` until the process ends.
///
/// # Errors
///
/// The node not answering `/info`, or a worker that cannot start.
pub fn run(config: &Config, log: &Logger) -> Result<(), String> {
  let mut client = Client::new(&Connection {
    node: config.node.clone(),
    tls: config.use_tls,
    insecure: config.insecure,
    timeout: Duration::from_micros(config.default_http_timeout),
  });
  let info = client.info().map_err(|e| e.to_string())?;
  let (worker, summary) = start_worker(config, info.chains, log)?;
  if !ui::is_quiet() {
    print_startup_banner(config, &info, &summary);
  }
  let miner = if info.revolution {
    String::new()
  } else {
    mine::miner_json(&config.public_key, config.account.as_deref())
  };
  mine::run(
    &Arc::new(client),
    worker.as_ref(),
    &miner,
    config.thread_count.max(1),
    log,
  );
  Ok(())
}

fn start_worker(config: &Config, chains: u64, log: &Logger) -> Result<(Box<dyn Worker>, WorkerSummary), String> {
  let threads = config.thread_count.max(1);
  let mut summary = WorkerSummary::default();
  let mut start_cpu = || -> Box<dyn Worker> {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let total = config.threads.unwrap_or(cores);
    let each = total.div_ceil(usize::try_from(threads).unwrap_or(1)).max(1);
    summary.cpu = Some((each, cores));
    log.debug(format!("cpu worker: {each} hashing threads per mining thread"));
    Box::new(Cpu::new(log.tagged("cpu"), each))
  };
  let mut start_gpus = || -> Result<Vec<Box<dyn Worker>>, String> {
    let found = adapters();
    let chosen: Vec<usize> = if config.gpu_devices.is_empty() {
      (0..found.len()).collect()
    } else {
      config.gpu_devices.clone()
    };
    if chosen.is_empty() {
      return Err("no GPU found".to_owned());
    }
    let mut workers = Vec::with_capacity(chosen.len());
    for i in chosen {
      let adapter = found.get(i).ok_or_else(|| format!("no GPU {i}"))?;
      let info = adapter_info(i, adapter);
      // Each device searches its own part of the nonces, above the CPU's.
      let start = (u64::try_from(i).unwrap_or(0) + 1) << 56;
      let gpu = Gpu::new(&log.tagged(format!("GPU {i}")), adapter, start).map_err(|e| e.to_string())?;
      summary.gpus.push(GpuSummary {
        info,
        workgroup: gpu.workgroup(),
        per_invocation: gpu.per_invocation(),
        tuned_rate: gpu.tuned_rate(),
      });
      workers.push(Box::new(gpu) as Box<dyn Worker>);
    }
    Ok(workers)
  };
  let one_or_race = |mut ws: Vec<Box<dyn Worker>>| {
    if ws.len() == 1 {
      ws.remove(0)
    } else {
      Box::new(Race(ws))
    }
  };
  let worker: Box<dyn Worker> = match config.worker {
    WorkerKind::Cpu => start_cpu(),
    WorkerKind::Gpu => one_or_race(start_gpus()?),
    WorkerKind::CpuGpu => {
      let mut all = vec![start_cpu()];
      all.extend(start_gpus()?);
      one_or_race(all)
    },
    WorkerKind::Simulation => {
      let rate = config.hash_rate / u128::from(threads);
      Box::new(Simulation::new(log.clone(), rate))
    },
    WorkerKind::ConstantDelay => Box::new(ConstantDelay::new(
      log.clone(),
      Duration::from_secs(config.constant_delay_block_time),
      threads,
      chains,
    )),
    WorkerKind::OnDemand => {
      let address = bind_address(&config.on_demand_interface, config.on_demand_port)?;
      let on_demand = OnDemand::start(log.clone(), address).map_err(|e| format!("on-demand server: {e}"))?;
      summary.on_demand_addr = Some(on_demand.address());
      Box::new(on_demand)
    },
    WorkerKind::External => Box::new(External::new(
      log.tagged("Worker"),
      config.external_worker_command.clone(),
    )),
    WorkerKind::Stratum => {
      let address = bind_address(&config.stratum_interface, config.stratum_port)?;
      let rate = Duration::from_millis(config.stratum_rate);
      let stratum =
        Stratum::start(log, address, config.stratum_difficulty, rate).map_err(|e| format!("stratum server: {e}"))?;
      summary.stratum_addr = Some(stratum.address());
      Box::new(stratum)
    },
  };
  Ok((worker, summary))
}

fn print_startup_banner(config: &Config, info: &Info, summary: &WorkerSummary) {
  let lines = format_startup_banner(config, info, summary, ui::is_rich_tty());
  for line in lines {
    outln!("{line}");
  }
  if ui::is_rich_tty() {
    outln!();
  }
}

struct BannerContext {
  endpoint: String,
  chain_word: &'static str,
  loops: u64,
  loop_word: &'static str,
  account: Option<String>,
}

impl BannerContext {
  fn from_inputs(config: &Config, info: &Info) -> Self {
    let scheme = if config.use_tls { "https" } else { "http" };
    let loops = config.thread_count.max(1);
    let account = if info.revolution {
      None
    } else if let Some(a) = config.account.as_deref() {
      Some(a.to_owned())
    } else if !config.public_key.is_empty() {
      Some(format!("k:{}", config.public_key))
    } else {
      None
    };
    Self {
      endpoint: format!("{scheme}://{}", config.node),
      chain_word: if info.chains == 1 { "chain" } else { "chains" },
      loops,
      loop_word: if loops == 1 { "loop" } else { "loops" },
      account,
    }
  }
}

pub(crate) fn format_startup_banner(config: &Config, info: &Info, summary: &WorkerSummary, rich: bool) -> Vec<String> {
  let ctx = BannerContext::from_inputs(config, info);
  if rich {
    format_startup_banner_rich(config, info, summary, &ctx)
  } else {
    format_startup_banner_plain(config, info, summary, &ctx)
  }
}

fn format_startup_banner_rich(
  config: &Config,
  info: &Info,
  summary: &WorkerSummary,
  ctx: &BannerContext,
) -> Vec<String> {
  let kw = 10;
  let kv = |key: &str, val: &str| {
    let label = format!("{key}:");
    format!("  {} {val}", ui::dim(&format!("{label:<kw$}")))
  };
  let mut lines = Vec::new();
  lines.push(format!(
    "{} {}  {}  {}  {}",
    ui::glyph_arrow(),
    ui::bold("Chainweb Miner"),
    ui::cyan(config.worker.name()),
    ui::badge_ok("mining"),
    ui::dim(&format!("{} · {} {}", info.version, info.chains, ctx.chain_word)),
  ));
  let mut node_val = ui::url(&ctx.endpoint);
  if config.use_tls && config.insecure {
    let _ = write!(node_val, "  {}", ui::dim("(insecure TLS)"));
  }
  if info.revolution {
    let _ = write!(node_val, "  {}", ui::dim("(revolution)"));
  }
  lines.push(kv("Node", &node_val));
  let acct_val = if info.revolution {
    ui::dim("node-configured (revolution)")
  } else if let Some(a) = ctx.account.as_deref() {
    ui::code(&ui::short_hex(a, 12, 8))
  } else {
    ui::yellow("(none configured)")
  };
  lines.push(kv("Account", &acct_val));
  lines.push(kv(
    "Workers",
    &worker_desc_rich(config, summary, ctx.loops, ctx.loop_word),
  ));
  if summary.gpus.len() == 1 {
    let g = &summary.gpus[0];
    let dev = format!(
      "{}  {}",
      ui::cyan(&g.info.name),
      ui::dim(&format!(
        "{}, {} · {} (wg {}×{})",
        g.info.backend,
        g.info.device_type,
        ui::format_hashrate(g.tuned_rate),
        g.workgroup,
        g.per_invocation
      )),
    );
    lines.push(kv("Device", &dev));
  } else if summary.gpus.len() > 1 {
    lines.push(String::new());
    let mut table = Table::new(&["Index", "Device", "Backend", "Type", "Tuned"])
      .flex(1)
      .right_align(4);
    for g in &summary.gpus {
      table.row([
        ui::number(&g.info.index.to_string()),
        ui::cyan(&g.info.name),
        g.info.backend.clone(),
        ui::dim(&g.info.device_type),
        ui::green(&ui::format_hashrate(g.tuned_rate)),
      ]);
    }
    lines.extend(table.render());
  }
  if let Some(addr) = summary.stratum_addr {
    lines.push(kv(
      "Stratum",
      &format!(
        "{}  {}",
        ui::url(&format!("stratum+tcp://{addr}")),
        ui::dim(&format!(
          "(difficulty {} · {} ms)",
          config.stratum_difficulty, config.stratum_rate
        )),
      ),
    ));
  }
  if let Some(addr) = summary.on_demand_addr {
    lines.push(kv("Endpoint", &ui::url(&format!("http://{addr}/make-blocks"))));
  }
  lines
}

fn worker_desc_rich(config: &Config, summary: &WorkerSummary, loops: u64, loop_word: &str) -> String {
  let prefix = format!("{} mining {loop_word}", ui::number(&loops.to_string()));
  let sep = ui::dim(" · ");
  match config.worker {
    WorkerKind::Cpu => {
      if let Some((each, cores)) = summary.cpu {
        format!(
          "{prefix}{sep}{} hashing threads/loop {}",
          ui::number(&each.to_string()),
          ui::dim(&format!("({cores} cores, {BLAKE2S_LANES}-lane SIMD)")),
        )
      } else {
        prefix
      }
    },
    WorkerKind::Gpu => format!("{prefix}{sep}{} GPU(s)", ui::number(&summary.gpus.len().to_string())),
    WorkerKind::CpuGpu => {
      let each = summary.cpu.map_or(1, |(e, _)| e);
      format!(
        "{prefix}{sep}{} CPU threads/loop + {} GPU(s)",
        ui::number(&each.to_string()),
        ui::number(&summary.gpus.len().to_string()),
      )
    },
    WorkerKind::Stratum => format!("{prefix}{sep}{}", ui::code("stratum")),
    WorkerKind::Simulation => format!(
      "{prefix}{sep}simulated {}",
      ui::number(&ui::format_hashrate(config.hash_rate))
    ),
    WorkerKind::ConstantDelay => format!(
      "{prefix}{sep}block time {}",
      ui::number(&format!("{}s", config.constant_delay_block_time))
    ),
    WorkerKind::OnDemand => format!("{prefix}{sep}{}", ui::code("on-demand")),
    WorkerKind::External => format!("{prefix}{sep}{}", ui::code(&config.external_worker_command)),
  }
}

fn format_startup_banner_plain(
  config: &Config,
  info: &Info,
  summary: &WorkerSummary,
  ctx: &BannerContext,
) -> Vec<String> {
  let mut lines = Vec::new();
  lines.push(format!("Chainweb Miner ({})", config.worker.name()));
  lines.push(format!(
    "  Node:      {} ({}, {} {})",
    ctx.endpoint, info.version, info.chains, ctx.chain_word
  ));
  let acct = if info.revolution {
    "node-configured (revolution)"
  } else {
    ctx.account.as_deref().unwrap_or("(none)")
  };
  lines.push(format!("  Account:   {acct}"));
  let loops = ctx.loops;
  let loop_word = ctx.loop_word;
  let workers = match config.worker {
    WorkerKind::Cpu => {
      if let Some((each, cores)) = summary.cpu {
        format!("{loops} mining {loop_word}, {each} hashing threads/loop ({cores} cores)")
      } else {
        format!("{loops} mining {loop_word}")
      }
    },
    WorkerKind::Gpu => format!("{loops} mining {loop_word}, {} GPU(s)", summary.gpus.len()),
    WorkerKind::CpuGpu => {
      let each = summary.cpu.map_or(1, |(e, _)| e);
      format!(
        "{loops} mining {loop_word}, {each} CPU threads/loop + {} GPU(s)",
        summary.gpus.len()
      )
    },
    WorkerKind::Stratum => format!(
      "{loops} mining {loop_word}, difficulty {}, rate {} ms",
      config.stratum_difficulty, config.stratum_rate
    ),
    WorkerKind::Simulation => format!(
      "{loops} mining {loop_word}, simulated {}",
      ui::format_hashrate(config.hash_rate)
    ),
    WorkerKind::ConstantDelay => format!(
      "{loops} mining {loop_word}, block time {}s",
      config.constant_delay_block_time
    ),
    WorkerKind::OnDemand => format!("{loops} mining {loop_word}, on-demand HTTP"),
    WorkerKind::External => format!("{loops} mining {loop_word}, {}", config.external_worker_command),
  };
  lines.push(format!("  Workers:   {workers}"));
  for g in &summary.gpus {
    lines.push(format!(
      "  GPU {}:     {} ({}, {}, {}, wg {}x{})",
      g.info.index,
      g.info.name,
      g.info.backend,
      g.info.device_type,
      ui::format_hashrate(g.tuned_rate),
      g.workgroup,
      g.per_invocation
    ));
  }
  if let Some(addr) = summary.stratum_addr {
    lines.push(format!("  Stratum:   stratum+tcp://{addr}"));
  }
  if let Some(addr) = summary.on_demand_addr {
    lines.push(format!("  Endpoint:  http://{addr}/make-blocks"));
  }
  lines
}

/// Lists detected CPU capabilities and GPU adapters (`--list-devices`).
pub fn list_devices(json: bool) {
  let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
  let gpus: Vec<AdapterInfo> = adapters().iter().enumerate().map(|(i, a)| adapter_info(i, a)).collect();
  if json {
    outln!("{}", format_devices_json(cores, BLAKE2S_LANES, &gpus));
  } else if ui::is_rich_tty() {
    ui::print_header("Mining Devices");
    ui::print_kv(
      "CPU",
      &format!(
        "{} cores {} {}-lane SIMD Blake2s",
        ui::number(&cores.to_string()),
        ui::dim("·"),
        ui::number(&BLAKE2S_LANES.to_string()),
      ),
      6,
    );
    if gpus.is_empty() {
      outln!(
        "  {}",
        ui::info(&format!("No GPU adapters detected {}", ui::dim("(use --worker cpu)")))
      );
    } else {
      outln!();
      let mut table = Table::new(&["Index", "Device", "Backend", "Type"]).flex(1);
      for g in &gpus {
        table.row([
          ui::number(&g.index.to_string()),
          ui::cyan(&g.name),
          g.backend.clone(),
          ui::dim(&g.device_type),
        ]);
      }
      table.print();
    }
  } else {
    for line in format_devices_plain(cores, BLAKE2S_LANES, &gpus) {
      outln!("{line}");
    }
  }
}

pub(crate) fn format_devices_json(cores: usize, simd_lanes: usize, gpus: &[AdapterInfo]) -> String {
  let quoted = |s: &str| {
    let mut out = String::new();
    json_string(&mut out, s);
    out
  };
  let gpu_items: Vec<String> = gpus
    .iter()
    .map(|g| {
      format!(
        "{{\"index\":{},\"name\":{},\"backend\":{},\"deviceType\":{}}}",
        g.index,
        quoted(&g.name),
        quoted(&g.backend),
        quoted(&g.device_type)
      )
    })
    .collect();
  format!(
    "{{\"cpu\":{{\"cores\":{cores},\"simdLanes\":{simd_lanes}}},\"gpus\":[{}]}}",
    gpu_items.join(",")
  )
}

pub(crate) fn format_devices_plain(cores: usize, simd_lanes: usize, gpus: &[AdapterInfo]) -> Vec<String> {
  let mut lines = vec![format!("CPU: {cores} cores ({simd_lanes}-lane SIMD Blake2s)")];
  if gpus.is_empty() {
    lines.push("GPU: none".to_owned());
  } else {
    for g in gpus {
      lines.push(format!(
        "GPU {}: {} ({}, {})",
        g.index, g.name, g.backend, g.device_type
      ));
    }
  }
  lines
}

/// Runs a short local Blake2s proof-of-work benchmark on CPU and detected GPUs (`--benchmark`).
pub fn run_benchmark(json: bool) {
  const NEVER: [u8; 32] = [0; 32];
  const SPAN: Duration = Duration::from_secs(1);

  let Some(work) = Work::new((0..286u32).map(|i| u8::try_from(i * 31 % 256).unwrap_or(0)).collect()) else {
    return;
  };
  let round = Search::new(&work, &NEVER).with(&work);
  let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);

  let mut results: Vec<(String, &'static str, u128)> = Vec::new();

  // 1-thread SIMD benchmark
  let began = Instant::now();
  let mut start = 0u64;
  let mut hashes = 0u64;
  while began.elapsed() < SPAN {
    let _ = std::hint::black_box(round.batch(start, 1 << 14));
    start = start.wrapping_add(1 << 14);
    hashes = hashes.saturating_add(1 << 14);
  }
  let single_rate = u128::from(hashes) * 1_000_000 / began.elapsed().as_micros().max(1);
  results.push((format!("CPU (1 thread, {BLAKE2S_LANES}-lane SIMD)"), "cpu", single_rate));

  // All-core SIMD benchmark
  if cores > 1 {
    let began = Instant::now();
    let total: u64 = std::thread::scope(|s| {
      let handles: Vec<_> = (0..cores)
        .map(|i| {
          let round = &round;
          s.spawn(move || {
            let mut offset = u64::try_from(i).unwrap_or(0) << 40;
            let mut n = 0u64;
            while began.elapsed() < SPAN {
              let _ = std::hint::black_box(round.batch(offset, 1 << 14));
              offset = offset.wrapping_add(1 << 14);
              n = n.saturating_add(1 << 14);
            }
            n
          })
        })
        .collect();
      handles.into_iter().map(|h| h.join().unwrap_or(0)).sum()
    });
    let all_rate = u128::from(total) * 1_000_000 / began.elapsed().as_micros().max(1);
    results.push((
      format!("CPU ({cores} threads, {BLAKE2S_LANES}-lane SIMD)"),
      "cpu",
      all_rate,
    ));
  }

  // GPU benchmarks
  let silent = Logger::new(Level::Error);
  for (i, adapter) in adapters().iter().enumerate() {
    let info = adapter_info(i, adapter);
    if let Ok(gpu) = Gpu::new(&silent, adapter, 0) {
      let began = Instant::now();
      if let Ok((_, tried)) = gpu.search(&work, &NEVER, 1 << 40, began + SPAN, &Stop::new()) {
        let rate = u128::from(tried) * 1_000_000 / began.elapsed().as_micros().max(1);
        results.push((format!("GPU {i}: {} ({})", info.name, info.backend), "gpu", rate));
      }
    }
  }

  print_benchmark_results(&results, json);
}

fn print_benchmark_results(results: &[(String, &'static str, u128)], json: bool) {
  if json {
    let quoted = |s: &str| {
      let mut out = String::new();
      json_string(&mut out, s);
      out
    };
    let items: Vec<String> = results
      .iter()
      .map(|(name, kind, rate)| {
        format!(
          "{{\"name\":{},\"kind\":{},\"hashesPerSecond\":{rate},\"formatted\":{}}}",
          quoted(name),
          quoted(kind),
          quoted(&ui::format_hashrate(*rate)),
        )
      })
      .collect();
    outln!("{{\"benchmarks\":[{}]}}", items.join(","));
  } else if ui::is_rich_tty() {
    ui::print_header("Hashrate Benchmark");
    let mut table = Table::new(&["Target", "Hashrate"]).flex(0).right_align(1);
    for (name, _, rate) in results {
      table.row([name.clone(), ui::green(&ui::format_hashrate(*rate))]);
    }
    table.print();
  } else {
    for (name, _, rate) in results {
      outln!("{name}: {}", ui::format_hashrate(*rate));
    }
  }
}

#[cfg(test)]
mod tests {
  use pactbox_value::json::Json;

  use super::*;

  #[test]
  fn startup_banner_plain_has_no_ansi_and_full_account() {
    let config = Config {
      worker: WorkerKind::Cpu,
      public_key: "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca".to_owned(),
      ..Config::default()
    };
    let info = Info {
      version: "development".to_owned(),
      chains: 20,
      revolution: false,
    };
    let summary = WorkerSummary {
      cpu: Some((4, 8)),
      ..WorkerSummary::default()
    };
    let lines = format_startup_banner(&config, &info, &summary, false);
    assert!(lines[0].contains("Chainweb Miner (cpu)"));
    assert!(lines.iter().any(|l| l.contains(&config.public_key)));
    assert!(lines.iter().any(|l| l.contains("http://localhost:1848")));
    for line in &lines {
      assert!(!line.contains('\x1b'), "unexpected ANSI escape: {line}");
    }
  }

  #[test]
  fn startup_banner_rich_has_header_and_aligned_rows() {
    console::set_colors_enabled(false);
    let config = Config {
      worker: WorkerKind::Stratum,
      public_key: "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca".to_owned(),
      ..Config::default()
    };
    let info = Info {
      version: "mainnet01".to_owned(),
      chains: 20,
      revolution: false,
    };
    let summary = WorkerSummary {
      stratum_addr: Some("0.0.0.0:1917".parse().expect("addr")),
      ..WorkerSummary::default()
    };
    let lines = format_startup_banner(&config, &info, &summary, true);
    assert!(lines[0].starts_with("▸ Chainweb Miner"));
    assert!(lines[0].contains("stratum"));
    assert!(lines.iter().any(|l| l.contains("Node:")));
    assert!(lines.iter().any(|l| l.contains("Account:")));
    assert!(lines.iter().any(|l| l.contains("Workers:")));
    assert!(lines.iter().any(|l| l.contains("Stratum:")));
    assert!(lines.iter().any(|l| l.contains("stratum+tcp://0.0.0.0:1917")));
  }

  #[test]
  fn devices_json_and_plain_format_cleanly() {
    let gpus = vec![AdapterInfo {
      index: 0,
      name: "Apple M5 Max".to_owned(),
      backend: "Metal".to_owned(),
      device_type: "IntegratedGpu".to_owned(),
    }];
    let json = format_devices_json(18, 16, &gpus);
    assert!(Json::parse(&json).is_some(), "invalid JSON: {json}");
    assert!(json.contains("\"cores\":18"));
    assert!(json.contains("Apple M5 Max"));

    let plain = format_devices_plain(18, 16, &gpus);
    assert_eq!(plain.len(), 2);
    assert_eq!(plain[0], "CPU: 18 cores (16-lane SIMD Blake2s)");
    assert_eq!(plain[1], "GPU 0: Apple M5 Max (Metal, IntegratedGpu)");
    for line in &plain {
      assert!(!line.contains('\x1b'));
    }
  }
}
