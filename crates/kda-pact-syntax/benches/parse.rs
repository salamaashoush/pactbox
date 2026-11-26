//! Lexes and parses every `.pact` file under `PACT_CORPUS` (default
//! `../kadena-refs/pact-corpus`) and reports throughput.

use std::path::{Path, PathBuf};
use std::time::Instant;

use kda_pact_syntax::{Entry, lex, parse};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
  let Ok(entries) = std::fs::read_dir(dir) else { return };
  for entry in entries.flatten() {
    let Ok(kind) = entry.file_type() else { continue };
    let path = entry.path();
    if kind.is_dir() {
      collect(&path, out);
    } else if kind.is_file() && path.extension().is_some_and(|e| e == "pact") {
      out.push(path);
    }
  }
}

fn main() {
  let root =
    std::env::var_os("PACT_CORPUS").map_or_else(|| PathBuf::from("../../../kadena-refs/pact-corpus"), PathBuf::from);
  let mut files = Vec::new();
  collect(&root, &mut files);
  let sources: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
  let bytes: usize = sources.iter().map(String::len).sum();
  if sources.is_empty() {
    eprintln!("no .pact files under {}", root.display());
    return;
  }
  let rounds: u32 = 5;
  let mib = |b: usize| u128::try_from(b).unwrap_or(u128::MAX) >> 20;
  for (name, f) in [
    ("lex", &(|s: &str| lex(s).0.len()) as &dyn Fn(&str) -> usize),
    ("lex+parse", &|s: &str| parse(s, Entry::Program).errors.len()),
  ] {
    let start = Instant::now();
    let mut sink = 0;
    for _ in 0..rounds {
      for s in &sources {
        sink += f(s);
      }
    }
    let nanos = (start.elapsed() / rounds).as_nanos().max(1);
    let per_sec = u128::try_from(bytes).unwrap_or(u128::MAX) * 1_000_000_000 / nanos;
    println!(
      "{name:>10}: {} files, {} MiB in {} ms, {} MiB/s ({sink})",
      sources.len(),
      mib(bytes),
      nanos / 1_000_000,
      per_sec >> 20
    );
  }
}
