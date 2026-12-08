//! Proof of work on a GPU, through wgpu (Metal, Vulkan, DX12).
//!
//! The kernel (`blake2s.wgsl`) runs the final Blake2s compression of the
//! work from the midstate the host computes, as the CPU worker does, each
//! invocation trying a run of nonces. The host dispatches runs of nonces
//! until one meets the target, sizing each dispatch to take about
//! [`DISPATCH_TARGET`] so that a stale job stops promptly. Every adapter
//! is a worker of its own; [`adapters`] lists them in the order
//! `--gpu-device` numbers them.

use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::HashTarget;
use pactbox_crypto::{BLAKE2S_SIGMA, Blake2sMidstate, block_words};
use wgpu::BufferUsages as U;

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;
use crate::ui;

/// How long a dispatch should take.
const DISPATCH_TARGET: Duration = Duration::from_millis(40);
/// The workgroup sizes and nonces per invocation tried on each adapter.
const WORKGROUPS: [u32; 3] = [64, 128, 256];
const PER_INVOCATION: [u32; 3] = [8, 32, 128];
/// How long each candidate runs while tuning.
const TRIAL: Duration = Duration::from_millis(150);
/// How long the creation time stands before the clock is read again.
const ROUND: Duration = Duration::from_secs(1);
/// How often live hashrate stats are reported during a long solve.
const REPORT_INTERVAL: Duration = Duration::from_secs(15);
/// The parameters' size: ten 16-byte rows.
const PARAMS: u64 = 160;

/// The kernel's source, its rounds unrolled.
#[must_use]
pub fn kernel() -> String {
  const COLUMNS: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
  ];
  let mut rounds = String::new();
  for s in &BLAKE2S_SIGMA {
    for (i, [a, b, c, d]) in COLUMNS.iter().enumerate() {
      let (x, y) = (s[2 * i], s[2 * i + 1]);
      let _ = write!(
        rounds,
        "  v{a} = v{a} + v{b} + m{x}; v{d} = rotr(v{d} ^ v{a}, 16u); v{c} = v{c} + v{d}; v{b} = rotr(v{b} ^ v{c}, 12u);\n  \
         v{a} = v{a} + v{b} + m{y}; v{d} = rotr(v{d} ^ v{a}, 8u); v{c} = v{c} + v{d}; v{b} = rotr(v{b} ^ v{c}, 7u);\n"
      );
    }
  }
  include_str!("blake2s.wgsl").replace("ROUNDS\n", &rounds)
}

/// Every GPU adapter wgpu finds, the way `--gpu-device` numbers them.
#[must_use]
pub fn adapters() -> Vec<wgpu::Adapter> {
  let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
  pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
    .into_iter()
    .filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)
    .collect()
}

/// Structured summary of a detected GPU adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
  pub index: usize,
  pub name: String,
  pub backend: String,
  pub device_type: String,
}

/// Structured info for `adapter` at `index`.
#[must_use]
pub fn adapter_info(index: usize, adapter: &wgpu::Adapter) -> AdapterInfo {
  let info = adapter.get_info();
  AdapterInfo {
    index,
    name: info.name,
    backend: format!("{:?}", info.backend),
    device_type: format!("{:?}", info.device_type),
  }
}

/// An adapter's name and backend, for the log.
#[must_use]
pub fn describe(adapter: &wgpu::Adapter) -> String {
  let info = adapter.get_info();
  format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type)
}

/// A GPU's device, kernel and buffers.
struct Device {
  gpu: wgpu::Device,
  queue: wgpu::Queue,
  search: wgpu::ComputePipeline,
  digest: wgpu::ComputePipeline,
  params: wgpu::Buffer,
  found: wgpu::Buffer,
  readback: wgpu::Buffer,
  workgroup: u32,
  per_invocation: u32,
  /// Workgroups per dispatch, as tuned so far.
  groups: u32,
  /// Best tuned hashes/s observed at startup.
  tuned_rate: u128,
}

#[derive(Debug)]
pub struct GpuError(pub String);

impl std::fmt::Display for GpuError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for GpuError {}

pub struct Gpu {
  log: Logger,
  name: String,
  /// The first nonce tried, so that devices on one job search apart.
  start: u64,
  device: Mutex<Device>,
}

impl Gpu {
  /// A worker on `adapter`, its nonces from `start` up.
  ///
  /// # Errors
  ///
  /// No device on the adapter.
  pub fn new(log: &Logger, adapter: &wgpu::Adapter, start: u64) -> Result<Self, GpuError> {
    let name = describe(adapter);
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
      label: Some("pactbox-chainweb-miner"),
      required_limits: wgpu::Limits {
        max_compute_invocations_per_workgroup: limits.max_compute_invocations_per_workgroup,
        max_compute_workgroup_size_x: limits.max_compute_workgroup_size_x,
        ..wgpu::Limits::downlevel_defaults()
      },
      ..wgpu::DeviceDescriptor::default()
    }))
    .map_err(|e| GpuError(format!("{name}: {e}")))?;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
      label: Some("blake2s"),
      source: wgpu::ShaderSource::Wgsl(kernel().into()),
    });
    let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
      device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
      })
    };
    let params = buffer("params", PARAMS, U::UNIFORM | U::COPY_DST);
    let found = buffer("found", 16, U::STORAGE | U::COPY_SRC | U::COPY_DST);
    let readback = buffer("readback", 16, U::MAP_READ | U::COPY_DST);
    let most = limits
      .max_compute_invocations_per_workgroup
      .min(limits.max_compute_workgroup_size_x);
    let sizes: Vec<u32> = WORKGROUPS.iter().copied().filter(|w| *w <= most).collect();
    let first = *sizes.first().unwrap_or(&most.min(64));
    let (search, digest) = pipelines(&device, &module, first);
    let mut d = Device {
      gpu: device,
      queue,
      search,
      digest,
      params,
      found,
      readback,
      workgroup: first,
      per_invocation: PER_INVOCATION[0],
      groups: 64,
      tuned_rate: 0,
    };
    let log = log.tagged(name.clone());
    d.tune_kernel(&module, &sizes, &log)?;
    Ok(Self {
      log,
      name,
      start,
      device: Mutex::new(d),
    })
  }

  #[must_use]
  pub fn name(&self) -> &str {
    &self.name
  }

  /// Hashes per second measured while tuning the compute kernel at startup.
  #[must_use]
  pub fn tuned_rate(&self) -> u128 {
    self.device.lock().unwrap_or_else(PoisonError::into_inner).tuned_rate
  }

  /// Tuned compute workgroup size.
  #[must_use]
  pub fn workgroup(&self) -> u32 {
    self.device.lock().unwrap_or_else(PoisonError::into_inner).workgroup
  }

  /// Tuned nonces per GPU invocation.
  #[must_use]
  pub fn per_invocation(&self) -> u32 {
    self
      .device
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .per_invocation
  }

  /// Searches `work` from `base` for `count` dispatches at most; the
  /// solving nonce and the nonces tried.
  ///
  /// # Errors
  ///
  /// The device failing.
  pub fn search(
    &self,
    work: &Work,
    target: &HashTarget,
    base: u64,
    until: Instant,
    stop: &Stop,
  ) -> Result<(Option<u64>, u64), GpuError> {
    let mut d = self.device.lock().unwrap_or_else(PoisonError::into_inner);
    let params = Params::of(work, target)?;
    let mut next = base;
    let mut tried = 0u64;
    while Instant::now() < until && !stop.raised() {
      let per_dispatch = u64::from(d.groups) * u64::from(d.workgroup) * u64::from(d.per_invocation);
      let began = Instant::now();
      if let Some(nonce) = d.dispatch(&params, next)? {
        return Ok((Some(nonce), tried.saturating_add(per_dispatch)));
      }
      d.tune(began.elapsed());
      next = next.wrapping_add(per_dispatch);
      tried = tried.saturating_add(per_dispatch);
    }
    Ok((None, tried))
  }

  /// The digests' words of `work` with nonces `base`, `base + 1`, ... for
  /// `count` nonces, computed by the kernel.
  ///
  /// # Errors
  ///
  /// The device failing.
  pub fn digests(&self, work: &Work, base: u64, count: u32) -> Result<Vec<[u32; 8]>, GpuError> {
    let d = self.device.lock().unwrap_or_else(PoisonError::into_inner);
    d.digests(&Params::of(work, &[0; 32])?, base, count)
  }
}

impl Worker for Gpu {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let mut work = job.work.clone();
    let mut base = self.start;
    let began = Instant::now();
    let mut last_report = began;
    let mut last_tried = 0u64;
    let mut tried = 0u64;
    while !stop.raised() {
      work.set_creation_time(now_micros());
      let (found, n) = self
        .search(&work, &job.target, base, Instant::now() + ROUND, stop)
        .map_err(|e| WorkerError(e.to_string()))?;
      tried = tried.saturating_add(n);
      base = base.wrapping_add(n);
      if let Some(nonce) = found {
        work.set_nonce(nonce);
        let elapsed = began.elapsed();
        let ms = elapsed.as_millis().max(1);
        let rate = u128::from(tried) * 1000 / ms;
        let dur = ui::format_duration(elapsed);
        let hr = ui::format_hashrate(rate);
        if ui::is_rich_tty() {
          self.log.solved(format!(
            "Solved header for {} in {} {} {} hashes ({})",
            ui::cyan(&format!("chain {}", job.chain)),
            ui::number(&dur),
            ui::dim("·"),
            ui::format_int(tried),
            ui::green(&hr),
          ));
        } else {
          self.log.solved(format!(
            "Solved header for chain {} in {dur} ({tried} hashes, {hr})",
            job.chain
          ));
        }
        return Ok(Some(work));
      }
      if !stop.raised() && last_report.elapsed() >= REPORT_INTERVAL {
        let delta = tried.saturating_sub(last_tried);
        let span = last_report.elapsed();
        let rate = u128::from(delta) * 1000 / span.as_millis().max(1);
        let dur = ui::format_duration(began.elapsed());
        let hr = ui::format_hashrate(rate);
        if ui::is_rich_tty() {
          self.log.info(format!(
            "{} {} {} {} {} hashes ({})",
            ui::cyan(&format!("chain {}", job.chain)),
            ui::dim("·"),
            ui::number(&hr),
            ui::dim("·"),
            ui::format_int(tried),
            ui::dim(&dur),
          ));
        } else {
          self.log.info(format!(
            "hashrate chain={} rate={hr} hashes={tried} elapsed={dur}",
            job.chain
          ));
        }
        last_report = Instant::now();
        last_tried = tried;
      }
    }
    Ok(None)
  }
}

/// The kernel's parameters for a piece of work, the dispatch's base nonce
/// still to be set.
struct Params([u32; 40]);

impl Params {
  fn of(work: &Work, target: &HashTarget) -> Result<Self, GpuError> {
    let bytes = work.as_bytes();
    let leading = (bytes.len() - 1) / 64 * 64;
    let at = work.nonce_offset();
    if at < leading {
      return Err(GpuError("the nonce is not in the final block".to_owned()));
    }
    let mid = Blake2sMidstate::new(&bytes[..leading]).ok_or_else(|| GpuError("no midstate".to_owned()))?;
    let mut block = block_words(&bytes[leading..]);
    let offset = at - leading;
    for p in offset..offset + 8 {
      block[p / 4] &= !(0xff << (8 * (p % 4)));
    }
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let mut p = [0u32; 40];
    p[..8].copy_from_slice(&mid.words());
    p[8..24].copy_from_slice(&block);
    for (i, w) in p[24..32].iter_mut().enumerate() {
      *w = u32::from_le_bytes([target[4 * i], target[4 * i + 1], target[4 * i + 2], target[4 * i + 3]]);
    }
    p[36] = u32::try_from(length & 0xffff_ffff).unwrap_or(0);
    p[37] = u32::try_from(length >> 32).unwrap_or(0);
    p[38] = u32::try_from(offset / 4).unwrap_or(0);
    p[39] = u32::try_from(8 * (offset % 4)).unwrap_or(0);
    Ok(Self(p))
  }

  fn with_base(&self, base: u64, per_invocation: u32) -> Vec<u8> {
    let mut p = self.0;
    p[32] = u32::try_from(base & 0xffff_ffff).unwrap_or(0);
    p[33] = u32::try_from(base >> 32).unwrap_or(0);
    p[34] = per_invocation;
    p.iter().flat_map(|w| w.to_le_bytes()).collect()
  }
}

/// The kernel's `search` and `digest` for workgroups of `size`.
fn pipelines(
  device: &wgpu::Device,
  module: &wgpu::ShaderModule,
  size: u32,
) -> (wgpu::ComputePipeline, wgpu::ComputePipeline) {
  let constants = [("WORKGROUP", f64::from(size))];
  let pipeline = |entry: &str| {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
      label: Some(entry),
      layout: None,
      module,
      entry_point: Some(entry),
      compilation_options: wgpu::PipelineCompilationOptions {
        constants: &constants,
        ..wgpu::PipelineCompilationOptions::default()
      },
      cache: None,
    })
  };
  (pipeline("search"), pipeline("digest"))
}

impl Device {
  /// Tries each workgroup size with each run of nonces per invocation on
  /// work no nonce solves, and keeps the fastest.
  fn tune_kernel(&mut self, module: &wgpu::ShaderModule, sizes: &[u32], log: &Logger) -> Result<(), GpuError> {
    let work = Work::new(vec![0; 286]).ok_or_else(|| GpuError("no work to tune on".to_owned()))?;
    let params = Params::of(&work, &[0; 32])?;
    let mut best = (0u128, self.workgroup, self.per_invocation);
    for &size in sizes {
      let (search, digest) = pipelines(&self.gpu, module, size);
      (self.search, self.digest, self.workgroup) = (search, digest, size);
      for per in PER_INVOCATION {
        self.per_invocation = per;
        self.groups = 64;
        let mut tried = 0u64;
        let mut timed = Duration::ZERO;
        let began = Instant::now();
        while began.elapsed() < 2 * TRIAL {
          let nonces = u64::from(self.groups) * u64::from(size) * u64::from(per);
          let at = Instant::now();
          self.dispatch(&params, tried)?;
          let took = at.elapsed();
          self.tune(took);
          if began.elapsed() > TRIAL {
            tried += nonces;
            timed += took;
          }
        }
        let rate = u128::from(tried) * 1_000_000 / timed.as_micros().max(1);
        log.debug(format!("workgroup {size}, {per} nonces an invocation: {rate} hashes/s"));
        if rate > best.0 {
          best = (rate, size, per);
        }
      }
    }
    let (rate, size, per) = best;
    let (search, digest) = pipelines(&self.gpu, module, size);
    (
      self.search,
      self.digest,
      self.workgroup,
      self.per_invocation,
      self.tuned_rate,
    ) = (search, digest, size, per, rate);
    self.groups = 64;
    log.debug(format!(
      "tuned kernel: workgroup {size}, {per} nonces/invocation ({})",
      ui::format_hashrate(rate)
    ));
    Ok(())
  }

  /// Workgroups as two dimensions, for counts past one dimension's limit.
  fn grid(groups: u32) -> (u32, u32) {
    const MAX: u32 = 65_535;
    if groups <= MAX {
      (groups, 1)
    } else {
      (MAX, groups.div_ceil(MAX))
    }
  }

  fn dispatch(&self, params: &Params, base: u64) -> Result<Option<u64>, GpuError> {
    self
      .queue
      .write_buffer(&self.params, 0, &params.with_base(base, self.per_invocation));
    self.queue.write_buffer(&self.found, 0, &[0; 16]);
    let bind = self.bind(&self.search, None);
    let mut encoder = self
      .gpu
      .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
      let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
      pass.set_pipeline(&self.search);
      pass.set_bind_group(0, &bind, &[]);
      let (x, y) = Self::grid(self.groups);
      pass.dispatch_workgroups(x, y, 1);
    }
    encoder.copy_buffer_to_buffer(&self.found, 0, &self.readback, 0, 16);
    self.queue.submit([encoder.finish()]);
    let words = self.read(&self.readback, 16)?;
    Ok((words[0] != 0).then(|| u64::from(words[1]) | (u64::from(words[2]) << 32)))
  }

  fn digests(&self, params: &Params, base: u64, count: u32) -> Result<Vec<[u32; 8]>, GpuError> {
    let size = u64::from(count) * 32;
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
    let out = self.gpu.create_buffer(&wgpu::BufferDescriptor {
      label: Some("digests"),
      size,
      usage,
      mapped_at_creation: false,
    });
    let readback = self.gpu.create_buffer(&wgpu::BufferDescriptor {
      label: Some("digests readback"),
      size,
      usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
      mapped_at_creation: false,
    });
    self.queue.write_buffer(&self.params, 0, &params.with_base(base, 1));
    let bind = self.bind(&self.digest, Some(&out));
    let mut encoder = self
      .gpu
      .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
      let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
      pass.set_pipeline(&self.digest);
      pass.set_bind_group(0, &bind, &[]);
      pass.dispatch_workgroups(count.div_ceil(self.workgroup), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, size);
    self.queue.submit([encoder.finish()]);
    let words = self.read(&readback, size)?;
    Ok(words.as_chunks::<8>().0.to_vec())
  }

  /// The bind group of `pipeline`: the parameters, then where `search`
  /// reports a solution or `digest` writes its digests.
  fn bind(&self, pipeline: &wgpu::ComputePipeline, digests: Option<&wgpu::Buffer>) -> wgpu::BindGroup {
    let layout = pipeline.get_bind_group_layout(0);
    let out = match digests {
      Some(d) => wgpu::BindGroupEntry {
        binding: 2,
        resource: d.as_entire_binding(),
      },
      None => wgpu::BindGroupEntry {
        binding: 1,
        resource: self.found.as_entire_binding(),
      },
    };
    self.gpu.create_bind_group(&wgpu::BindGroupDescriptor {
      label: None,
      layout: &layout,
      entries: &[
        wgpu::BindGroupEntry {
          binding: 0,
          resource: self.params.as_entire_binding(),
        },
        out,
      ],
    })
  }

  fn read(&self, buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u32>, GpuError> {
    let (tx, rx) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, ..size, move |r| {
      // The receiver waits below; it is gone only if this call returned.
      let _ = tx.send(r);
    });
    self
      .gpu
      .poll(wgpu::PollType::wait_indefinitely())
      .map_err(|e| GpuError(e.to_string()))?;
    rx.recv()
      .map_err(|e| GpuError(e.to_string()))?
      .map_err(|e| GpuError(e.to_string()))?;
    let words = {
      let view = buffer.get_mapped_range(..size).map_err(|e| GpuError(e.to_string()))?;
      view.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
    };
    buffer.unmap();
    Ok(words)
  }

  /// Scales the dispatch toward [`DISPATCH_TARGET`] by the time the last
  /// one took.
  fn tune(&mut self, took: Duration) {
    let took = took.as_micros().max(1);
    let target = DISPATCH_TARGET.as_micros();
    let scaled = u128::from(self.groups) * target / took;
    let bounded = scaled.clamp(u128::from(self.groups) / 2, u128::from(self.groups) * 2);
    // A dispatch's nonce offsets are 32-bit in the kernel.
    let most = (1u32 << 31) / (self.workgroup * self.per_invocation);
    self.groups = u32::try_from(bounded).unwrap_or(u32::MAX).clamp(1, most);
  }
}

fn now_micros() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
  use pactbox_crypto::{blake2s_256, digest_bytes};

  use super::*;
  use crate::log::Level;

  /// A pseudo-random sequence (`SplitMix64`), so failures repeat.
  fn random(seed: u64) -> impl FnMut() -> u64 {
    let mut s = seed;
    move || {
      s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
      let mut z = s;
      z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
      z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
      z ^ (z >> 31)
    }
  }

  fn first_gpu() -> Option<Gpu> {
    let Some(adapter) = adapters().into_iter().next() else {
      println!("no GPU adapter: the kernel is not run");
      return None;
    };
    Some(Gpu::new(&Logger::new(Level::Error), &adapter, 0).expect("a device"))
  }

  #[test]
  fn the_kernel_hashes_as_blake2s() {
    let Some(gpu) = first_gpu() else {
      return;
    };
    let mut next = random(7);
    for len in [178, 200, 201, 203, 250, 286, 330] {
      let bytes: Vec<u8> = (0..len).map(|_| next().to_le_bytes()[0]).collect();
      let work = Work::new(bytes).expect("work");
      let base = next();
      let digests = gpu.digests(&work, base, 300).expect("digests");
      for (i, d) in digests.iter().enumerate() {
        let mut w = work.clone();
        w.set_nonce(base.wrapping_add(u64::try_from(i).unwrap_or(0)));
        assert_eq!(digest_bytes(d), blake2s_256(w.as_bytes()), "length {len}, nonce {i}");
      }
    }
  }

  #[test]
  fn the_kernel_finds_a_solution() {
    let Some(gpu) = first_gpu() else {
      return;
    };
    let work = Work::new(vec![5; 286]).expect("work");
    let mut target = [0xff; 32];
    target[31] = 0;
    target[30] = 0;
    let (found, _) = gpu
      .search(
        &work,
        &target,
        0,
        Instant::now() + Duration::from_secs(30),
        &Stop::new(),
      )
      .expect("a search");
    let mut solved = work.clone();
    solved.set_nonce(found.expect("a solution within thirty seconds"));
    assert!(solved.meets(&target));
  }
}
