//! `kda-pact-bench`: runs the workloads through our pipeline and the
//! reference binary and prints what each took.
//!
//! ```text
//! kda-pact-bench ours        [WORKLOAD...] [--ops N] [--backend sqlite|memory] [--gas free|table]
//! kda-pact-bench server      [WORKLOAD...] [--ops N] [--batch B]
//! kda-pact-bench ours-server [WORKLOAD...] [--ops N] [--batch B]
//! kda-pact-bench repl        [WORKLOAD...] [--ops N] [--runs R]
//! kda-pact-bench frontend
//! kda-pact-bench profile     WORKLOAD [--seconds S] [--backend ...] [--gas ...]
//! ```
//!
//! Build with `--features count-allocations` for allocation counts in
//! `ours`; timings from that build are not comparable.

use std::fmt::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use kda_pact_bench::fixtures;
use kda_pact_bench::node::{Backend, Gas, Node};
use kda_pact_bench::reference::{self, Server};
use kda_pact_bench::request::{Endpoint, Request, repl_script};
use kda_pact_bench::stats::{Samples, Summary, micros, ratio};
use kda_pact_bench::workload::{Prepared, Workload};

// The allocator the `pact` binary uses, so timings match it; the counting
// build installs its own.
#[cfg(not(feature = "count-allocations"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct Args {
  command: String,
  workloads: Vec<Workload>,
  ops: Option<usize>,
  backend: Backend,
  gas: Gas,
  batch: usize,
  runs: usize,
  seconds: u64,
}

fn parse_args() -> Result<Args, String> {
  let mut it = std::env::args().skip(1);
  let command = it
    .next()
    .ok_or("usage: kda-pact-bench ours|server|repl|frontend|profile ...")?;
  let mut a = Args {
    command,
    workloads: Vec::new(),
    ops: None,
    backend: Backend::Sqlite,
    gas: Gas::Free,
    batch: 100,
    runs: 5,
    seconds: 20,
  };
  while let Some(arg) = it.next() {
    let mut value = || it.next().ok_or(format!("{arg} needs a value"));
    let number = |v: String| v.parse::<usize>().map_err(|e| format!("{v}: {e}"));
    match arg.as_str() {
      "--ops" => a.ops = Some(number(value()?)?),
      "--batch" => a.batch = number(value()?)?.max(1),
      "--runs" => a.runs = number(value()?)?.max(1),
      "--seconds" => a.seconds = number(value()?)? as u64,
      "--backend" => {
        a.backend = match value()?.as_str() {
          "sqlite" => Backend::Sqlite,
          "memory" => Backend::Memory,
          v => return Err(format!("backend {v}")),
        }
      },
      "--gas" => {
        a.gas = match value()?.as_str() {
          "free" => Gas::Free,
          "table" => Gas::Table,
          v => return Err(format!("gas {v}")),
        }
      },
      name => a
        .workloads
        .push(Workload::by_name(name).ok_or(format!("unknown workload {name}"))?),
    }
  }
  if a.workloads.is_empty() {
    a.workloads = Workload::ALL.to_vec();
  }
  Ok(a)
}

fn main() -> ExitCode {
  let result = parse_args().and_then(|a| match a.command.as_str() {
    "ours" => ours(&a),
    "server" => server(&a, false),
    "ours-server" => server(&a, true),
    "repl" => repl(&a),
    "frontend" => {
      frontend();
      Ok(())
    },
    "profile" => profile(&a),
    c => Err(format!("unknown command {c}")),
  });
  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("kda-pact-bench: {e}");
      ExitCode::FAILURE
    },
  }
}

fn run_id() -> String {
  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .unwrap_or_default();
  format!("r{}", now.as_millis())
}

fn prepare(w: Workload, a: &Args) -> Result<Prepared, String> {
  w.prepare(a.ops.unwrap_or(w.default_ops()), &run_id())
}

/// Operations excluded from the statistics while caches and the allocator
/// warm up.
fn warmup(n: usize) -> usize {
  (n / 10).min(50)
}

fn row(name: &str, s: &Summary, extra: &str) {
  println!(
    "| {name} | {} | {} | {} | {} | {} | {} | {}{extra} |",
    s.count,
    s.ops_per_sec(),
    micros(s.mean_ns),
    micros(s.p50_ns),
    micros(s.p90_ns),
    micros(s.p99_ns),
    micros(s.max_ns),
  );
}

fn header(extra: &str) {
  println!("| workload | ops | ops/s | mean us | p50 us | p90 us | p99 us | max us{extra} |");
  println!(
    "|---|---|---|---|---|---|---|---|{}",
    if extra.is_empty() { "" } else { "---|" }
  );
}

fn ours(a: &Args) -> Result<(), String> {
  println!(
    "ours: backend {:?}, gas {:?}{}",
    a.backend,
    a.gas,
    if cfg!(feature = "count-allocations") {
      ", counting allocations"
    } else {
      ""
    }
  );
  let extra = if cfg!(feature = "count-allocations") {
    " | allocs/op | KiB/op | peak KiB"
  } else {
    ""
  };
  header(extra);
  for &w in &a.workloads {
    let p = prepare(w, a)?;
    let mut node = p.node(a.backend, a.gas)?;
    let skip = warmup(p.ops.len());
    let mut samples = Samples::default();
    let mut allocs = Allocs::default();
    for i in 0..p.ops.len() {
      let start = Instant::now();
      let (result, counted) = counting(|| p.run_op(&mut node, i));
      result?;
      if i >= skip {
        samples.push(start.elapsed());
        allocs.add(counted);
      }
    }
    let s = samples.summary();
    row(w.name(), &s, &allocs.render(s.count));
  }
  Ok(())
}

#[derive(Default)]
struct Allocs {
  count: u64,
  bytes: u64,
  peak: u64,
}

/// Runs `f`, with the allocations it made when they are counted.
#[cfg(feature = "count-allocations")]
fn counting(f: impl FnOnce() -> Result<(), String>) -> (Result<(), String>, Option<Allocs>) {
  let mut r = Ok(());
  let info = allocation_counter::measure(|| r = f());
  let allocs = Allocs {
    count: info.count_total,
    bytes: info.bytes_total,
    peak: info.bytes_max,
  };
  (r, Some(allocs))
}

#[cfg(not(feature = "count-allocations"))]
fn counting(f: impl FnOnce() -> Result<(), String>) -> (Result<(), String>, Option<Allocs>) {
  (f(), None)
}

impl Allocs {
  fn add(&mut self, other: Option<Self>) {
    if let Some(o) = other {
      self.count += o.count;
      self.bytes += o.bytes;
      self.peak = self.peak.max(o.peak);
    }
  }

  fn render(&self, ops: u64) -> String {
    if !cfg!(feature = "count-allocations") || ops == 0 {
      return String::new();
    }
    format!(
      " | {} | {} | {}",
      self.count / ops,
      self.bytes / ops / 1024,
      self.peak / 1024
    )
  }
}

fn scratch() -> Result<PathBuf, String> {
  let dir = std::env::temp_dir().join("kda-pact-bench");
  std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
  Ok(dir)
}

/// Each workload against a fresh server, the reference's or ours: every operation's
/// commands as separate requests, timed end to end, then (for `/send`
/// workloads) all operations again as batches of `--batch` commands.
fn server(a: &Args, ours: bool) -> Result<(), String> {
  let binary = fixtures::reference_binary();
  let dir = scratch()?;
  let start = |port: u16| {
    if ours {
      Server::start_ours(port, &dir)
    } else {
      Server::start(&binary, port, &dir)
    }
  };
  if ours {
    println!("our server (kda-pact-server, in process): one request per command");
  } else {
    println!("reference server {}: one request per command", binary.display());
  }
  header(" | batched ops/s");
  let mut port = if ours { 18_590 } else { 18_190 };
  for &w in &a.workloads {
    port += 1;
    let p = prepare(w, a)?;
    let mut srv = start(port)?;
    for r in &p.setup {
      srv.submit(r)?;
    }
    check_sent(&mut srv, &p.setup.iter().collect::<Vec<_>>(), "setup")?;
    let skip = warmup(p.ops.len());
    let mut samples = Samples::default();
    for (i, op) in p.ops.iter().enumerate() {
      let start = Instant::now();
      for r in op {
        let out = srv.submit(r)?;
        if r.tx.endpoint == Endpoint::Local && !local_ok(&out) {
          return Err(format!("{} op {i}: {out}", w.name()));
        }
      }
      if i >= skip {
        samples.push(start.elapsed());
      }
    }
    let sent: Vec<&Request> = p
      .ops
      .iter()
      .flatten()
      .filter(|r| r.tx.endpoint == Endpoint::Send)
      .collect();
    check_sent(&mut srv, &sent, "op")?;
    let batched = if sent.is_empty() || w == Workload::Defpact {
      "-".to_owned()
    } else {
      let q = prepare(w, a)?;
      let mut srv = start(port + 1000)?;
      for r in &q.setup {
        srv.submit(r)?;
      }
      let cmds: Vec<Request> = q.ops.into_iter().flatten().collect();
      let start = Instant::now();
      for chunk in cmds.chunks(a.batch) {
        srv.send(chunk)?;
      }
      let took = start.elapsed();
      check_sent(&mut srv, &cmds.iter().collect::<Vec<_>>(), "batched op")?;
      per_sec(cmds.len(), took).to_string()
    };
    row(w.name(), &samples.summary(), &format!(" | {batched}"));
  }
  Ok(())
}

fn per_sec(n: usize, took: Duration) -> u64 {
  u64::try_from(n as u128 * 1_000_000_000 / took.as_nanos().max(1)).unwrap_or(u64::MAX)
}

fn local_ok(out: &str) -> bool {
  kda_pact_value::json::Json::parse(out).is_some_and(|j| reference::succeeded(&j))
}

fn check_sent(srv: &mut Server, sent: &[&Request], what: &str) -> Result<(), String> {
  for chunk in sent.chunks(500) {
    let ok = srv.succeeded(chunk)?;
    if let Some(i) = ok.iter().position(|b| !b) {
      return Err(format!(
        "reference {what} failed: {}",
        chunk[i].json.chars().take(300).collect::<String>()
      ));
    }
  }
  Ok(())
}

/// The same commands as REPL scripts, run by both binaries: setup alone,
/// then setup and every operation; the difference over the operation
/// count is the cost of one operation with process start and setup
/// amortised.
fn repl(args: &Args) -> Result<(), String> {
  let ours_bin = std::env::var_os("PACT_OURS").map_or_else(
    || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/release/pact"),
    PathBuf::from,
  );
  let reference_bin = fixtures::reference_binary();
  let dir = scratch()?;
  println!(
    "REPL scripts, best of {} runs; per-op = (full - setup) / ops",
    args.runs
  );
  println!(
    "| workload | ops | ours per-op us | reference per-op us | speed-up | ours setup ms | reference setup ms | ours peak RSS MiB | reference peak RSS MiB |"
  );
  println!("|---|---|---|---|---|---|---|---|---|");
  for &w in &args.workloads {
    if w == Workload::DeployCorpus {
      // Both REPLs refuse modules that shadow a native, which the chain
      // deploys, so the corpus has no REPL rendition.
      continue;
    }
    let prepared = prepare(w, args)?;
    let setup = dir.join(format!("{}-setup.repl", w.name()));
    let full = dir.join(format!("{}-full.repl", w.name()));
    std::fs::write(&setup, repl_script(&prepared.setup)).map_err(|e| e.to_string())?;
    std::fs::write(
      &full,
      repl_script(prepared.setup.iter().chain(prepared.ops.iter().flatten())),
    )
    .map_err(|e| e.to_string())?;
    let best = |bin: &PathBuf, script: &PathBuf| -> Result<(Duration, u64), String> {
      let mut wall = Duration::MAX;
      let mut rss = 0;
      for _ in 0..args.runs {
        let r = reference::run_script(bin, script)?;
        wall = wall.min(r.wall);
        rss = rss.max(r.peak_rss);
      }
      Ok((wall, rss))
    };
    let (os, _) = best(&ours_bin, &setup)?;
    let (of, orss) = best(&ours_bin, &full)?;
    let (rs, _) = best(&reference_bin, &setup)?;
    let (rf, rrss) = best(&reference_bin, &full)?;
    let n = prepared.ops.len().max(1) as u128;
    let per =
      |full: Duration, setup: Duration| u64::try_from(full.saturating_sub(setup).as_nanos() / n).unwrap_or(u64::MAX);
    let (ours, theirs) = (per(of, os), per(rf, rs));
    println!(
      "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
      w.name(),
      prepared.ops.len(),
      micros(ours),
      micros(theirs),
      ratio(theirs, ours),
      os.as_millis(),
      rs.as_millis(),
      orss >> 20,
      rrss >> 20
    );
  }
  Ok(())
}

/// Parsing every corpus file, then lowering and type checking each latest
/// chain-0 module after a preamble that loads the interfaces mainnet
/// modules use; the preamble's own cost (best of 20) is subtracted from
/// each module's best of 3.
fn frontend() {
  let files = fixtures::pact_files(&fixtures::corpus());
  let sources: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
  let bytes: usize = sources.iter().map(String::len).sum();
  let start = Instant::now();
  let mut errors = 0;
  for s in &sources {
    errors += usize::from(
      !kda_pact_syntax::parse(s, kda_pact_syntax::Entry::Program)
        .errors
        .is_empty(),
    );
  }
  let took = start.elapsed();
  println!(
    "parse: {} files, {} KiB in {} ms: {} files/s, {} MiB/s ({errors} with syntax errors)",
    sources.len(),
    bytes >> 10,
    took.as_millis(),
    per_sec(sources.len(), took),
    per_sec(bytes, took) >> 20
  );

  let root = fixtures::pact_tests().join("marmalade/pact");
  let name = root.join("bench.repl").to_string_lossy().into_owned();
  let preamble = [
    "root/fungible-v2.pact",
    "root/fungible-xchain-v1.pact",
    "root/coin.pact",
    "kip/account-protocols-v1.pact",
    "kip/token-policy-v2.pact",
    "kip/poly-fungible-v3.pact",
    "util/fungible-util.pact",
  ]
  .iter()
  .fold(String::new(), |mut out, f| {
    let _ = writeln!(out, "(load \"{f}\")");
    out
  });
  let latest = fixtures::pact_files(&fixtures::corpus().join("0/latest"));
  let modules: Vec<String> = latest.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
  let time = |text: &str| {
    (0..3)
      .map(|_| {
        let start = Instant::now();
        std::hint::black_box(kda_pact_repl::check::check(&name, text));
        start.elapsed()
      })
      .min()
      .unwrap_or_default()
  };
  let base = (0..20).map(|_| time(&preamble)).min().unwrap_or_default();
  let mut took = Duration::ZERO;
  let mut clean = 0;
  for m in &modules {
    let text = format!("{preamble}{m}");
    took += time(&text).saturating_sub(base);
    clean += usize::from(kda_pact_repl::check::check(&name, &text).is_empty());
  }
  let kib: usize = modules.iter().map(String::len).sum::<usize>() >> 10;
  println!(
    "parse+lower+typecheck: {} chain-0 modules, {kib} KiB in {} us net of the preamble ({} us each run): {} modules/s ({clean} without diagnostics)",
    modules.len(),
    took.as_micros(),
    base.as_micros(),
    per_sec(modules.len(), took)
  );
}

/// Repeats a workload's operations for `--seconds`, for a sampling
/// profiler to attach to. Our node keeps no request history, so `/send`
/// operations replay, except defpacts, whose ids must be new.
fn profile(args: &Args) -> Result<(), String> {
  let w = *args.workloads.first().ok_or("profile needs a workload")?;
  let prepared = prepare(w, args)?;
  let mut node: Node = prepared.node(args.backend, args.gas)?;
  let deadline = Instant::now() + Duration::from_secs(args.seconds);
  let mut n = 0u64;
  let mut round = 0;
  while Instant::now() < deadline {
    if w == Workload::Defpact {
      round += 1;
      let fresh = w.prepare(prepared.ops.len(), &format!("{}-{round}", run_id()))?;
      for i in 0..fresh.ops.len() {
        fresh.run_op(&mut node, i)?;
        n += 1;
      }
    } else {
      for i in 0..prepared.ops.len() {
        prepared.run_op(&mut node, i)?;
        n += 1;
      }
    }
  }
  println!("{}: {n} ops in {} s", w.name(), args.seconds);
  Ok(())
}
