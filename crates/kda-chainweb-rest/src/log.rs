//! The access log: one Apache-style line per request, or compact human-readable
//! devnet lines, written to stdout, a file, or both.

use std::fs::{File, OpenOptions};
use std::io::{self, LineWriter, Write};
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// Where compact pretty logs are written.
#[derive(Debug)]
pub enum PrettySink {
  Stdout,
  File(Mutex<LineWriter<File>>),
  Tee(Mutex<LineWriter<File>>),
}

#[derive(Debug)]
pub enum AccessLog {
  Off,
  Stdout,
  File(Mutex<LineWriter<File>>),
  /// Compact human-readable devnet log lines.
  Pretty {
    sink: PrettySink,
    color: bool,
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
  pub duration_ms: Option<u64>,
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
    Self::Pretty {
      sink: PrettySink::Stdout,
      color,
    }
  }

  /// Appends compact devnet log lines to `path`.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn pretty_file(path: &Path) -> io::Result<Self> {
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Self::Pretty {
      sink: PrettySink::File(Mutex::new(LineWriter::new(f))),
      color: false,
    })
  }

  /// Writes compact devnet log lines to stdout and appends plain lines to `path`.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn pretty_tee(path: &Path, color: bool) -> io::Result<Self> {
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Self::Pretty {
      sink: PrettySink::Tee(Mutex::new(LineWriter::new(f))),
      color,
    })
  }

  pub fn write(&self, e: &Entry<'_>) {
    match self {
      Self::Off => {},
      Self::Stdout | Self::File(_) => {
        let time = jiff::ZonedDateTime::now().strftime("%d/%b/%Y:%H:%M:%S %z");
        let target = sanitize_log_text(e.target);
        let referer = sanitize_log_text(&String::from_utf8_lossy(e.referer));
        let ua = sanitize_log_text(&String::from_utf8_lossy(e.user_agent));
        let line = format!(
          "{} - - [{time}] \"{} {target} {}\" {} {} \"{referer}\" \"{ua}\"\n",
          e.peer.map_or_else(|| "-".to_owned(), |p| p.to_string()),
          e.method,
          e.version,
          e.status,
          e.size.map_or_else(|| "-".to_owned(), |s| s.to_string()),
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
      Self::Pretty { sink, color } => {
        if skip_pretty(e) {
          return;
        }
        // Sample the clock once so stdout and file timestamps always match.
        let time = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
        let route = truncate_route(&shorten_target(e.target), 30);
        let bytes = format_bytes(e.size);
        let dur = e.duration_ms.map_or_else(String::new, |ms| format!("  {ms}ms"));
        let plain = format_pretty_line(&time, e.method, &route, e.status, &bytes, &dur, false);
        match sink {
          PrettySink::Stdout => {
            let line = if *color {
              format_pretty_line(&time, e.method, &route, e.status, &bytes, &dur, true)
            } else {
              plain
            };
            let _ = io::stdout().lock().write_all(line.as_bytes());
          },
          PrettySink::File(f) => {
            let _ = f
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .write_all(plain.as_bytes());
          },
          PrettySink::Tee(f) => {
            let term = if *color {
              format_pretty_line(&time, e.method, &route, e.status, &bytes, &dur, true)
            } else {
              plain.clone()
            };
            let _ = io::stdout().lock().write_all(term.as_bytes());
            let _ = f
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .write_all(plain.as_bytes());
          },
        }
      },
    }
  }
}

fn skip_pretty(e: &Entry<'_>) -> bool {
  if e.status >= 400 {
    return false;
  }
  e.method == "OPTIONS" || (e.method == "GET" && (e.target == "/health-check" || e.target == "/dev/ready"))
}

/// Strips ASCII control characters (`\r`, `\n`, `\x1b`, etc.) to prevent
/// terminal/log injection from untrusted request targets or headers.
fn sanitize_log_text(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  for ch in input.chars() {
    if !ch.is_control() {
      out.push(ch);
    }
  }
  out
}

fn shorten_target(target: &str) -> String {
  let clean = sanitize_log_text(target);
  let (path, query) = clean.split_once('?').unwrap_or((&clean, ""));
  let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
  let base = match segs.as_slice() {
    ["chainweb", "0.0", _net, "chain", ch, "pact", "api", "v1", op] => format!("ch {ch:<2} /{op}"),
    ["chainweb", "0.0", _net, "chain", ch, rest @ ..] if !rest.is_empty() => {
      format!("ch {ch:<2} /{}", rest.join("/"))
    },
    ["chainweb", "0.0", _net, rest @ ..] if !rest.is_empty() => format!("/{}", rest.join("/")),
    _ => path.to_owned(),
  };
  if query.contains("preflight=true") {
    format!("{base}?preflight")
  } else {
    base
  }
}

fn truncate_route(route: &str, max_chars: usize) -> String {
  let count = route.chars().count();
  if count <= max_chars {
    return route.to_owned();
  }
  let keep = max_chars.saturating_sub(1);
  let mut out: String = route.chars().take(keep).collect();
  out.push('…');
  out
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

fn format_pretty_line(
  time: &str,
  method: &str,
  route: &str,
  status: u16,
  bytes: &str,
  dur: &str,
  color: bool,
) -> String {
  if !color {
    return format!("{time}  {method:<6}  {route:<30}  {status:>3}  {bytes}{dur}\n");
  }
  let status_color = match status {
    200..=299 => "\x1b[32m",
    300..=399 => "\x1b[36m",
    400..=499 => "\x1b[33m",
    _ => "\x1b[1;31m",
  };
  format!(
    "\x1b[2m{time}\x1b[0m  \x1b[1m{method:<6}\x1b[0m  {route:<30}  {status_color}{status:>3}\x1b[0m  \x1b[2m{bytes}{dur}\x1b[0m\n"
  )
}

#[cfg(test)]
mod tests {
  use super::{format_bytes, sanitize_log_text, shorten_target, truncate_route};

  #[test]
  fn shortens_chainweb_and_pact_routes() {
    assert_eq!(
      shorten_target("/chainweb/0.0/development/chain/0/pact/api/v1/local?preflight=true"),
      "ch 0  /local?preflight"
    );
    assert_eq!(
      shorten_target("/chainweb/0.0/development/chain/12/pact/api/v1/send"),
      "ch 12 /send"
    );
    assert_eq!(shorten_target("/chainweb/0.0/development/cut"), "/cut");
    assert_eq!(shorten_target("/graphql"), "/graphql");
  }

  #[test]
  fn sanitizes_control_chars_and_truncates_long_routes() {
    assert_eq!(sanitize_log_text("/ok\r\n\x1b[31mfake"), "/ok[31mfake");
    let long = "/txs/account/k:0123456789abcdef0123456789abcdef";
    let t = truncate_route(long, 30);
    assert_eq!(t.chars().count(), 30);
    assert!(t.ends_with('…'));
  }

  #[test]
  fn formats_sizes() {
    assert_eq!(format_bytes(None), "-");
    assert_eq!(format_bytes(Some(412)), "412B");
    assert_eq!(format_bytes(Some(1536)), "1.5KB");
  }
}
