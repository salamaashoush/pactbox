//! Formats every `.pact` and `.repl` file under the given paths and checks
//! that formatting keeps the significant tokens and the comments, in order,
//! and is idempotent.
//!
//! cargo run --release -p kda-pact-fmt --example corpus -- [--width N] PATH...

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use kda_pact_fmt::{FormatOptions, format};
use kda_pact_syntax::{Entry, SyntaxKind, lex};

fn main() -> ExitCode {
  let mut files = Vec::new();
  let mut width = FormatOptions::default().width;
  let mut args = std::env::args().skip(1);
  while let Some(arg) = args.next() {
    if arg == "--width" {
      let Some(w) = args.next().and_then(|w| w.parse().ok()) else {
        eprintln!("--width needs a number");
        return ExitCode::from(2);
      };
      width = w;
      continue;
    }
    if let Err(e) = collect(Path::new(&arg), &mut files) {
      eprintln!("{arg}: {e}");
      return ExitCode::from(2);
    }
  }
  files.sort();
  let mut formatted = 0usize;
  let mut rejected = 0usize;
  let mut failures = Vec::new();
  let mut elapsed = Duration::ZERO;
  let mut bytes = 0usize;
  for path in &files {
    let Ok(src) = std::fs::read_to_string(path) else {
      failures.push((path.clone(), "not UTF-8".to_owned()));
      continue;
    };
    let options = FormatOptions {
      entry: if path.extension().is_some_and(|e| e == "repl") {
        Entry::Repl
      } else {
        Entry::Program
      },
      width,
      ..FormatOptions::default()
    };
    let start = Instant::now();
    let result = format(&src, &options);
    elapsed += start.elapsed();
    bytes += src.len();
    let Ok(out) = result else {
      rejected += 1;
      continue;
    };
    formatted += 1;
    if let Some(problem) = check(&src, &out, &options) {
      failures.push((path.clone(), problem));
    }
  }
  for (path, problem) in &failures {
    println!("FAIL {}: {problem}", path.display());
  }
  println!(
    "{} files: {formatted} formatted, {rejected} rejected with syntax errors, {} failed",
    files.len(),
    failures.len()
  );
  println!("formatting took {elapsed:.3?} for {} KiB", bytes / 1024);
  if failures.is_empty() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}

fn check(src: &str, out: &str, options: &FormatOptions) -> Option<String> {
  let (before, after) = (significant(src), significant(out));
  if before != after {
    let at = before
      .iter()
      .zip(&after)
      .position(|(a, b)| a != b)
      .unwrap_or(before.len().min(after.len()));
    return Some(format!(
      "tokens differ at {at}: {:?} became {:?}",
      before.get(at),
      after.get(at)
    ));
  }
  if comments(src) != comments(out) {
    return Some("comments differ".to_owned());
  }
  if out.lines().any(|l| l.ends_with([' ', '\t'])) && !has_string_gap(out) {
    return Some("trailing whitespace".to_owned());
  }
  match format(out, options) {
    Ok(again) if again == out => None,
    Ok(again) => {
      let line = out.lines().zip(again.lines()).position(|(a, b)| a != b).unwrap_or(0);
      Some(format!(
        "not idempotent at line {}: {:?} became {:?}",
        line + 1,
        out.lines().nth(line).unwrap_or(""),
        again.lines().nth(line).unwrap_or("")
      ))
    },
    Err(e) => Some(format!("output does not parse: {e}")),
  }
}

fn significant(src: &str) -> Vec<(SyntaxKind, &str)> {
  let (tokens, _) = lex(src);
  (0..tokens.len())
    .filter(|&i| !tokens.kinds[i].is_trivia())
    .map(|i| (tokens.kinds[i], tokens.text(src, i)))
    .collect()
}

fn comments(src: &str) -> Vec<&str> {
  let (tokens, _) = lex(src);
  (0..tokens.len())
    .filter(|&i| tokens.kinds[i] == SyntaxKind::Comment)
    .map(|i| tokens.text(src, i).trim_end())
    .collect()
}

/// A string continued across lines keeps whatever whitespace its author put
/// before the line break.
fn has_string_gap(src: &str) -> bool {
  src.lines().any(|l| l.trim_end().ends_with('\\'))
}

fn collect(path: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
  let meta = std::fs::metadata(path)?;
  if meta.is_dir() {
    for entry in std::fs::read_dir(path)? {
      collect(&entry?.path(), out)?;
    }
  } else if path.extension().is_some_and(|e| e == "pact" || e == "repl") {
    out.push(path.to_path_buf());
  }
  Ok(())
}
