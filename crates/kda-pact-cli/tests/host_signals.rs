//! `pact dev` run through `run_cli` on the main thread, as
//! `@pact-toolbox/toolchain`'s `pact` bin runs it in Node, under a SIGINT
//! and SIGTERM handler like Node's, stops on SIGTERM and removes its lock.
//! The libtest harness would run the CLI off the main thread, where the
//! signal does not land, so this test brings its own `main`.

#![cfg_attr(
  unix,
  expect(
    unsafe_code,
    reason = "installing a signal handler like Node's and sending SIGTERM are FFI calls"
  )
)]

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
  unix::main()
}

#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
mod unix {
  use std::error::Error;
  use std::io::{BufRead, BufReader};
  use std::mem::MaybeUninit;
  use std::path::{Path, PathBuf};
  use std::process::{Command, Stdio};
  use std::ptr;
  use std::time::{Duration, Instant};

  const HOST_PROJECT: &str = "PACT_SIGNAL_HOST_PROJECT";

  // Node's handler, less restoring the terminal.
  extern "C" fn reraise(signal: libc::c_int) {
    unsafe { libc::raise(signal) };
  }

  pub(crate) fn main() -> Result<(), Box<dyn Error>> {
    if let Some(project) = std::env::var_os(HOST_PROJECT) {
      host(Path::new(&project))?;
    }
    dev_stops_on_sigterm_under_nodes_signal_handler()?;
    println!("test dev_stops_on_sigterm_under_nodes_signal_handler ... ok");
    Ok(())
  }

  fn host(project: &Path) -> Result<(), Box<dyn Error>> {
    for signal in [libc::SIGINT, libc::SIGTERM] {
      let mut action: libc::sigaction = unsafe { MaybeUninit::zeroed().assume_init() };
      action.sa_sigaction = reraise as *const () as libc::sighandler_t;
      action.sa_flags = libc::SA_RESETHAND;
      if unsafe { libc::sigaction(signal, &raw const action, ptr::null_mut()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
      }
    }
    std::env::set_current_dir(project)?;
    std::process::exit(kda_pact_cli::run_cli(["pact", "dev"]));
  }

  fn project() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("pact-signal-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("pact"))?;
    std::fs::write(
      dir.join("pact.toml"),
      r#"[project]
name = "counter"
namespace = "counter"
contracts = ["pact/**/*.pact"]

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = 1
port = 0
genesis = "development"
accounts = ["alice"]
namespace = "counter"

[networks.local.signers]
deployer = { dev = "alice" }
"#,
    )?;
    std::fs::write(
      dir.join("pact/counter.pact"),
      "(namespace \"counter\")\n(module counter \"counter.admin\"\n  (defun one:integer () 1))\n",
    )?;
    Ok(dir)
  }

  fn dev_stops_on_sigterm_under_nodes_signal_handler() -> Result<(), Box<dyn Error>> {
    let dir = project()?;
    let mut child = Command::new(std::env::current_exe()?)
      .env(HOST_PROJECT, &dir)
      .env("PACT_HOME", dir.join(".pact-home"))
      .env("NO_COLOR", "1")
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::inherit())
      .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let watching = BufReader::new(stdout)
      .lines()
      .any(|l| l.is_ok_and(|l| l.contains("Watching for changes")));
    assert!(watching, "pact dev did not start");
    assert!(dir.join(".pact/dev.lock").is_file());

    assert_eq!(unsafe { libc::kill(child.id().cast_signed(), libc::SIGTERM) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
      if let Some(status) = child.try_wait()? {
        break Some(status);
      }
      if Instant::now() > deadline {
        let _ = child.kill();
        let _ = child.wait();
        break None;
      }
      std::thread::sleep(Duration::from_millis(50));
    };
    let status = status.ok_or("pact dev ignored SIGTERM")?;
    assert!(status.success(), "pact dev did not stop cleanly: {status}");
    assert!(!dir.join(".pact/dev.lock").exists(), "dev.lock outlived pact dev");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
  }
}
