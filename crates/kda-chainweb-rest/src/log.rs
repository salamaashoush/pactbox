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
  /// Compact human-readable devnet log lines on standard output.
  PrettyStdout {
    color: bool,
  },
  /// Compact human-readable devnet log lines appended to a file.
  PrettyFile(Mutex<LineWriter<File>>),
  /// Compact human-readable devnet log lines written to both stdout and a file.
  PrettyTee {
    color: bool,
    file: Mutex<LineWriter<File>>,
  },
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

  /// Compact devnet log lines on standard output.
  #[must_use]
  pub const fn pretty_stdout(color: bool) -> Self {
    Self::PrettyStdout { color }
  }

  /// Appends compact devnet log lines to `path`.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn pretty_file(path: &Path) -> io::Result<Self> {
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Self::PrettyFile(Mutex::new(LineWriter::new(f))))
  }

  /// Writes compact devnet log lines to stdout and appends plain lines to `path`.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn pretty_tee(path: &Path, color: bool) -> io::Result<Self> {
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Self::PrettyTee {
      color,
      file: Mutex::new(LineWriter::new(f)),
    })
  }

  pub fn write(&self, e: &Entry<'_>) {
    match self {
      Self::Off => {},
      Self::Stdout | Self::File(_) => {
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
          Self::Stdout => io::stdout().lock().write_all(line.as_bytes()),
          Self::File(f) => f
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write_all(line.as_bytes()),
          _ => Ok(()),
        };
      },
      Self::PrettyStdout { color } => {
        if skip_pretty(e) {
          return;
        }
        let line = format_pretty(e, *color);
        let _ = io::stdout().lock().write_all(line.as_bytes());
      },
      Self::PrettyFile(f) => {
        if skip_pretty(e) {
          return;
        }
        let line = format_pretty(e, false);
        let _ = f
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .write_all(line.as_bytes());
      },
      Self::PrettyTee { color, file } => {
        if skip_pretty(e) {
          return;
        }
        let plain = format_pretty(e, false);
        let term = if *color { format_pretty(e, true) } else { plain.clone() };
        let _ = io::stdout().lock().write_all(term.as_bytes());
        let _ = file
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .write_all(plain.as_bytes());
      },
    }
  }
}

fn skip_pretty(e: &Entry<'_>) -> bool {
  if e.status >= 400 {
    return false;
  }
  e.method == "OPTIONS" || (e.method == "GET" && e.target == "/health-check")
}

fn shorten_target(target: &str) -> String {
  let (path, _query) = target.split_once('?').unwrap_or((target, ""));
  let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
  match segs.as_slice() {
    ["chainweb", "0.0", _net, "chain", ch, "pact", "api", "v1", op] => format!("ch {ch:<2} /{op}"),
    ["chainweb", "0.0", _net, "chain", ch, rest @ ..] if !rest.is_empty() => {
      format!("ch {ch:<2} /{}", rest.join("/"))
    },
    ["chainweb", "0.0", _net, rest @ ..] if !rest.is_empty() => format!("/{}", rest.join("/")),
    _ => path.to_owned(),
  }
}

fn format_bytes(size: Option<u64>) -> String {
  match size {
    None => "-".to_owned(),
    Some(n) if n < 1024 => format!("{n}B"),
    Some(n) if n < 1024 * 1024 => {
      let tenths = (n * 10) / 1024;
      format!("{}.{}KB", tenths / 10, tenths % 10)
    },
    Some(n) => {
      let tenths = (n * 10) / (1024 * 1024);
      format!("{}.{}MB", tenths / 10, tenths % 10)
    },
  }
}

fn format_pretty(e: &Entry<'_>, color: bool) -> String {
  let time = jiff::Zoned::now().strftime("%H:%M:%S");
  let route = shorten_target(e.target);
  let bytes = format_bytes(e.size);
  if !color {
    return format!("{time}  {:<4}  {route:<26}  {:>3}  {bytes}\n", e.method, e.status);
  }
  let status_color = match e.status {
    200..=299 => "\x1b[32m",
    300..=399 => "\x1b[36m",
    400..=499 => "\x1b[33m",
    _ => "\x1b[1;31m",
  };
  format!(
    "\x1b[2m{time}\x1b[0m  \x1b[1m{:<4}\x1b[0m  {route:<26}  {status_color}{:>3}\x1b[0m  \x1b[2m{bytes}\x1b[0m\n",
    e.method, e.status
  )
}

#[cfg(test)]
mod tests {
  use super::{format_bytes, shorten_target};

  #[test]
  fn shortens_chainweb_and_pact_routes() {
    assert_eq!(
      shorten_target("/chainweb/0.0/development/chain/0/pact/api/v1/local?preflight=true"),
      "ch 0  /local"
    );
    assert_eq!(
      shorten_target("/chainweb/0.0/development/chain/12/pact/api/v1/send"),
      "ch 12 /send"
    );
    assert_eq!(shorten_target("/chainweb/0.0/development/cut"), "/cut");
    assert_eq!(shorten_target("/graphql"), "/graphql");
  }

  #[test]
  fn formats_sizes() {
    assert_eq!(format_bytes(None), "-");
    assert_eq!(format_bytes(Some(412)), "412B");
    assert_eq!(format_bytes(Some(1536)), "1.5KB");
  }
}
