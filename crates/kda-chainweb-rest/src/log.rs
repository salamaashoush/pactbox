//! The access log: one Apache-style line per request, to stdout or to
//! `pact-server.log` in the log directory, as the reference's wai-logger
//! writes it.

use std::fs::{File, OpenOptions};
use std::io::{self, LineWriter, Write};
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

#[derive(Debug)]
pub enum AccessLog {
  Off,
  Stdout,
  File(Mutex<LineWriter<File>>),
}

/// What a line records about one request.
pub struct Entry<'a> {
  pub peer: Option<IpAddr>,
  pub method: &'a str,
  pub target: &'a str,
  pub version: &'a str,
  pub status: u16,
  pub size: Option<u64>,
  pub referer: &'a [u8],
  pub user_agent: &'a [u8],
}

impl AccessLog {
  /// Appends to `pact-server.log` in `dir`.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn file(dir: &Path) -> io::Result<Self> {
    let f = OpenOptions::new()
      .create(true)
      .append(true)
      .open(dir.join("pact-server.log"))?;
    Ok(Self::File(Mutex::new(LineWriter::new(f))))
  }

  pub fn write(&self, e: &Entry<'_>) {
    if matches!(self, Self::Off) {
      return;
    }
    let time = jiff::Zoned::now().strftime("%d/%b/%Y:%H:%M:%S %z");
    let line = format!(
      "{} - - [{time}] \"{} {} {}\" {} {} \"{}\" \"{}\"\n",
      e.peer.map_or_else(|| "-".to_owned(), |p| p.to_string()),
      e.method,
      e.target,
      e.version,
      e.status,
      e.size.map_or_else(|| "-".to_owned(), |s| s.to_string()),
      String::from_utf8_lossy(e.referer),
      String::from_utf8_lossy(e.user_agent),
    );
    // A failed log write never fails the request it records.
    let _ = match self {
      Self::Off => Ok(()),
      Self::Stdout => io::stdout().lock().write_all(line.as_bytes()),
      Self::File(f) => f
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .write_all(line.as_bytes()),
    };
  }
}
