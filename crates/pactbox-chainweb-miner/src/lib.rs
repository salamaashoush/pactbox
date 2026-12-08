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
pub mod worker;

use std::sync::Arc;
use std::time::Duration;

use crate::client::{Client, Connection};
use crate::config::{Config, WorkerKind, bind_address};
use crate::log::Logger;
use crate::stratum::Stratum;
use crate::worker::gpu::{Gpu, adapters, describe};
use crate::worker::{ConstantDelay, Cpu, External, OnDemand, Race, Simulation, Worker};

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
  log.info(format!(
    "node {} on {} with {} chains",
    config.node, info.version, info.chains
  ));
  let worker = start_worker(config, info.chains, log)?;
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

fn start_worker(config: &Config, chains: u64, log: &Logger) -> Result<Box<dyn Worker>, String> {
  let threads = config.thread_count.max(1);
  let cpu = || {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let total = config.threads.unwrap_or(cores);
    let each = total.div_ceil(usize::try_from(threads).unwrap_or(1)).max(1);
    log.info(format!("cpu worker: {each} hashing threads per mining thread"));
    Box::new(Cpu::new(log.tagged("cpu"), each)) as Box<dyn Worker>
  };
  let gpus = || -> Result<Vec<Box<dyn Worker>>, String> {
    let found = adapters();
    for (i, a) in found.iter().enumerate() {
      log.info(format!("GPU {i}: {}", describe(a)));
    }
    let chosen: Vec<usize> = if config.gpu_devices.is_empty() {
      (0..found.len()).collect()
    } else {
      config.gpu_devices.clone()
    };
    if chosen.is_empty() {
      return Err("no GPU found".to_owned());
    }
    chosen
      .iter()
      .map(|&i| {
        let adapter = found.get(i).ok_or_else(|| format!("no GPU {i}"))?;
        // Each device searches its own part of the nonces, above the CPU's.
        let start = (u64::try_from(i).unwrap_or(0) + 1) << 56;
        let gpu = Gpu::new(&log.tagged(format!("GPU {i}")), adapter, start).map_err(|e| e.to_string())?;
        Ok(Box::new(gpu) as Box<dyn Worker>)
      })
      .collect()
  };
  let one_or_race = |mut ws: Vec<Box<dyn Worker>>| {
    if ws.len() == 1 {
      ws.remove(0)
    } else {
      Box::new(Race(ws))
    }
  };
  Ok(match config.worker {
    WorkerKind::Cpu => cpu(),
    WorkerKind::Gpu => one_or_race(gpus()?),
    WorkerKind::CpuGpu => {
      let mut all = vec![cpu()];
      all.extend(gpus()?);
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
      Box::new(OnDemand::start(log.clone(), address).map_err(|e| format!("on-demand server: {e}"))?)
    },
    WorkerKind::External => Box::new(External::new(
      log.tagged("Worker"),
      config.external_worker_command.clone(),
    )),
    WorkerKind::Stratum => {
      let address = bind_address(&config.stratum_interface, config.stratum_port)?;
      let rate = Duration::from_millis(config.stratum_rate);
      Box::new(
        Stratum::start(log, address, config.stratum_difficulty, rate).map_err(|e| format!("stratum server: {e}"))?,
      )
    },
  })
}
