//! A worker that is another program, as chainweb-mining-client runs one:
//! the configured shell command with the target appended (hex, its words
//! least significant first), the work's bytes on its standard input. It
//! prints the nonce, eight bytes in hex most significant first, and exits
//! with success; its standard error is logged. A job gone stale kills it.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use pactbox_chainweb_header::Work;
use pactbox_crypto::decode_base16;

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;
use crate::target::hex_le;

/// How often a running program is looked at.
const LOOK: Duration = Duration::from_millis(50);

pub struct External {
  log: Logger,
  command: String,
}

impl External {
  #[must_use]
  pub fn new(log: Logger, command: String) -> Self {
    Self { log, command }
  }
}

fn failed(e: impl std::fmt::Display) -> WorkerError {
  WorkerError(e.to_string())
}

impl Worker for External {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let command = format!("{} {}", self.command, hex_le(&job.target));
    self.log.info("send command to external worker");
    self.log.debug(format!("external worker command: {command}"));
    let mut child = Command::new("sh")
      .arg("-c")
      .arg(&command)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()
      .map_err(failed)?;
    let (Some(mut stdin), Some(mut stdout), Some(stderr)) =
      (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
      return Err(WorkerError("the external worker's pipes did not open".to_owned()));
    };
    let bytes = job.work.as_bytes().to_vec();
    let output = std::thread::scope(|s| {
      s.spawn(move || {
        // A program that exits without reading its input fails below.
        let _ = stdin.write_all(&bytes);
      });
      let errors = self.log.clone();
      s.spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
          errors.debug(line);
        }
      });
      let out = s.spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
      });
      let status = wait(&mut child, stop)?;
      let out = out
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        .map_err(failed)?;
      Ok::<_, WorkerError>(status.map(|s| (s, out)))
    })?;
    let Some((status, out)) = output else {
      return Ok(None);
    };
    self.log.info("received nonce for solved work from external worker");
    if !status.success() {
      return Err(WorkerError(format!("External worker failed with code: {status}")));
    }
    let text = String::from_utf8_lossy(&out);
    let first = text
      .split_whitespace()
      .next()
      .ok_or_else(|| WorkerError(format!("expected nonce from miner, got: {text}")))?;
    let nonce = decode_base16(first.as_bytes()).map_err(|e| failed(format!("failed to decode nonce bytes: {e}")))?;
    let nonce: [u8; 8] = nonce
      .try_into()
      .map_err(|_| WorkerError("process returned short nonce".to_owned()))?;
    let mut work = job.work.clone();
    work.set_nonce(u64::from_be_bytes(nonce));
    Ok(Some(work))
  }
}

/// The program's exit, or `None` when `stop` was raised and it was killed.
fn wait(child: &mut Child, stop: &Stop) -> Result<Option<std::process::ExitStatus>, WorkerError> {
  loop {
    if let Some(status) = child.try_wait().map_err(failed)? {
      return Ok(Some(status));
    }
    if stop.wait(LOOK) {
      // Already gone if it exited meanwhile; either way it is reaped.
      let _ = child.kill();
      let _ = child.wait();
      return Ok(None);
    }
  }
}
