//! Differential tests against the reference `pact` binary.
//!
//! ```text
//! kda-pact-conformance lex-fuzz|parse-fuzz [--cases N] [--seed S] [--jobs J]
//! kda-pact-conformance corpus --dir PATH [--jobs J]
//! kda-pact-conformance num-fuzz [--cases N] [--seed S]
//! ```
//!
//! Each runs the full front end (lexer and parser) over different inputs:
//! character soup, mutated grammar derivations, or every `.pact` file under
//! a directory such as the mainnet module corpus.
//!
//! The binary comes from `--oracle` or `PACT_ORACLE`.

mod fuzz;
mod generate;
mod num_fuzz;
mod oracle;

use std::path::PathBuf;
use std::process::ExitCode;

use oracle::Oracle;

struct Args {
  command: String,
  oracle: PathBuf,
  cases: usize,
  seed: u64,
  jobs: usize,
  dir: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
  let mut argv = std::env::args().skip(1);
  let command = argv.next().ok_or("missing command: lex-fuzz or parse-fuzz")?;
  let mut oracle = std::env::var_os("PACT_ORACLE").map(PathBuf::from);
  let mut cases = 2000;
  let mut seed = 0;
  let mut jobs = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
  let mut dir = None;
  while let Some(flag) = argv.next() {
    let value = argv.next().ok_or_else(|| format!("{flag} needs a value"))?;
    let bad = |e: std::num::ParseIntError| format!("{flag}: {e}");
    match flag.as_str() {
      "--oracle" => oracle = Some(PathBuf::from(value)),
      "--dir" => dir = Some(PathBuf::from(value)),
      "--cases" => cases = value.parse().map_err(bad)?,
      "--seed" => seed = value.parse().map_err(bad)?,
      "--jobs" => jobs = value.parse().map_err(bad)?,
      _ => return Err(format!("unknown flag {flag}")),
    }
  }
  let oracle = oracle.ok_or("set --oracle or PACT_ORACLE to the reference pact binary")?;
  Ok(Args {
    command,
    oracle,
    cases,
    seed,
    jobs,
    dir,
  })
}

fn main() -> ExitCode {
  let args = match parse_args() {
    Ok(a) => a,
    Err(e) => {
      eprintln!("{e}");
      return ExitCode::from(2);
    },
  };
  let work = std::env::temp_dir().join(format!("kda-pact-conformance-{}", std::process::id()));
  let oracle = match Oracle::new(args.oracle.clone(), work) {
    Ok(o) => o,
    Err(e) => {
      eprintln!("work directory: {e}");
      return ExitCode::from(2);
    },
  };
  let code = match args.command.as_str() {
    "lex-fuzz" => generated(&oracle, &args, &generate::chars),
    "parse-fuzz" => generated(&oracle, &args, &generate::grammar),
    "corpus" => corpus(&oracle, &args),
    "num-fuzz" => num_fuzz(&oracle, &args),
    other => {
      eprintln!("unknown command {other}");
      ExitCode::from(2)
    },
  };
  // Best effort: the directory only holds generated cases.
  let _ = std::fs::remove_dir_all(oracle.work_dir());
  code
}

fn generated(oracle: &Oracle, args: &Args, generate: &(dyn Fn(&mut fastrand::Rng) -> String + Sync)) -> ExitCode {
  let seed = args.seed;
  let source = |i: usize| generate(&mut fastrand::Rng::with_seed(seed.wrapping_add(i as u64)));
  report(&args.command, fuzz::run(oracle, args.cases, args.jobs, &source))
}

fn num_fuzz(oracle: &Oracle, args: &Args) -> ExitCode {
  let report = match num_fuzz::run(oracle, args.cases, args.seed) {
    Ok(r) => r,
    Err(e) => {
      eprintln!("oracle failed: {e}");
      return ExitCode::from(2);
    },
  };
  for (expr, ours, theirs) in report.mismatches.iter().take(20) {
    println!("--- {expr}\n    ours:   {ours}\n    oracle: {theirs}");
  }
  println!(
    "num-fuzz: {} cases, {} mismatches",
    report.cases,
    report.mismatches.len()
  );
  if report.mismatches.is_empty() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}

fn corpus(oracle: &Oracle, args: &Args) -> ExitCode {
  let Some(dir) = &args.dir else {
    eprintln!("corpus needs --dir");
    return ExitCode::from(2);
  };
  let mut files = Vec::new();
  if let Err(e) = collect_pact_files(dir, &mut files) {
    eprintln!("{}: {e}", dir.display());
    return ExitCode::from(2);
  }
  files.sort();
  let sources: Vec<String> = match files.iter().map(std::fs::read_to_string).collect() {
    Ok(s) => s,
    Err(e) => {
      eprintln!("reading corpus: {e}");
      return ExitCode::from(2);
    },
  };
  let source = |i: usize| sources[i].clone();
  report("corpus", fuzz::run(oracle, sources.len(), args.jobs, &source))
}

fn collect_pact_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
  for entry in std::fs::read_dir(dir)? {
    let entry = entry?;
    let path = entry.path();
    let kind = entry.file_type()?;
    if kind.is_dir() {
      collect_pact_files(&path, out)?;
    } else if kind.is_file() && path.extension().is_some_and(|e| e == "pact") {
      out.push(path);
    }
  }
  Ok(())
}

fn report(name: &str, result: std::io::Result<fuzz::Report>) -> ExitCode {
  let report = match result {
    Ok(r) => r,
    Err(e) => {
      eprintln!("oracle failed: {e}");
      return ExitCode::from(2);
    },
  };
  for m in report.mismatches.iter().take(20) {
    let shown: String = m.source.chars().take(300).collect();
    println!("--- source: {shown:?}");
    println!("    ours:   {:?}", m.expected);
    println!("    oracle: {:?}", m.oracle.lines().next().unwrap_or(""));
  }
  println!(
    "{name}: {} cases, {} front-end errors, {} mismatches",
    report.cases,
    report.errors,
    report.mismatches.len()
  );
  if report.mismatches.is_empty() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}
