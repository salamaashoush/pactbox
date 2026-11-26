//! Pact servers over HTTP/1.1 on one kept-alive connection (the reference
//! binary's `pact -s`, or ours from `kda-pact-server` in this process), and
//! both REPLs on generated scripts.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kda_pact_server::ServerConfig;
use kda_pact_value::json::Json;

use crate::request::{Endpoint, Request};

/// A running server with an in-memory database. The reference's process
/// is stopped on drop; ours serves on a thread until this process ends.
pub struct Server {
  child: Option<Child>,
  conn: Connection,
  _config: TempFile,
}

impl Server {
  /// Starts `binary -s` on `port` and waits until it answers.
  ///
  /// # Errors
  ///
  /// The binary fails to start or never answers.
  pub fn start(binary: &Path, port: u16, scratch: &Path) -> Result<Self, String> {
    let config = TempFile(scratch.join(format!("server-{port}.yaml")));
    std::fs::write(&config.0, format!("port: {port}\nverbose: false\n")).map_err(|e| e.to_string())?;
    let child = Command::new(binary)
      .arg("-s")
      .arg(&config.0)
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn()
      .map_err(|e| format!("{}: {e}", binary.display()))?;
    Self::connect(Some(child), port, config)
  }

  /// Starts our server on `port` on a thread of this process, logging to
  /// `scratch`, and waits until it answers.
  ///
  /// # Errors
  ///
  /// The server never answers.
  pub fn start_ours(port: u16, scratch: &Path) -> Result<Self, String> {
    let config = ServerConfig {
      port: i64::from(port),
      persist_dir: None,
      log_dir: Some(scratch.join(format!("ours-{port}"))),
      verbose: false,
      gas_limit: None,
    };
    std::thread::spawn(move || kda_pact_server::serve_blocking(config));
    Self::connect(None, port, TempFile(PathBuf::new()))
  }

  fn connect(child: Option<Child>, port: u16, config: TempFile) -> Result<Self, String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      if let Ok(conn) = Connection::open(port) {
        let mut server = Self {
          child,
          conn,
          _config: config,
        };
        if server.conn.request("GET", "/version", "").is_ok() {
          return Ok(server);
        }
        return Err("server did not answer /version".to_owned());
      }
      if Instant::now() > deadline {
        return Err("server did not start".to_owned());
      }
      std::thread::park_timeout(Duration::from_millis(20));
    }
  }

  /// Submits one command to its endpoint: `/local` returns the result,
  /// `/send` the request keys.
  ///
  /// # Errors
  ///
  /// The connection fails or the server answers with an error status.
  pub fn submit(&mut self, r: &Request) -> Result<String, String> {
    match r.tx.endpoint {
      Endpoint::Local => self.conn.request("POST", "/api/v1/local", &r.json),
      Endpoint::Send => self.send(std::slice::from_ref(r)),
    }
  }

  /// `/send` of a batch, which the server runs one command after another.
  ///
  /// # Errors
  ///
  /// The connection fails or the server answers with an error status.
  pub fn send(&mut self, batch: &[Request]) -> Result<String, String> {
    let cmds: Vec<&str> = batch.iter().map(|r| r.json.as_str()).collect();
    let body = format!("{{\"cmds\":[{}]}}", cmds.join(","));
    self.conn.request("POST", "/api/v1/send", &body)
  }

  /// Whether each `/send` command succeeded, from `/poll`.
  ///
  /// # Errors
  ///
  /// The connection fails or a result is missing.
  pub fn succeeded(&mut self, batch: &[&Request]) -> Result<Vec<bool>, String> {
    let keys: Vec<String> = batch.iter().map(|r| format!("\"{}\"", r.command.hash)).collect();
    let body = format!("{{\"requestKeys\":[{}]}}", keys.join(","));
    let text = self.conn.request("POST", "/api/v1/poll", &body)?;
    let json = Json::parse(&text).ok_or_else(|| format!("poll response {text}"))?;
    batch
      .iter()
      .map(|r| {
        let result = json
          .get(&r.command.hash.to_text())
          .ok_or_else(|| format!("no result for {}", r.command.hash))?;
        Ok(succeeded(result))
      })
      .collect()
  }
}

/// Whether a command result JSON records success.
#[must_use]
pub fn succeeded(result: &Json) -> bool {
  result
    .get("result")
    .and_then(|r| r.get("status"))
    .and_then(Json::as_str)
    == Some("success")
}

impl Drop for Server {
  fn drop(&mut self) {
    if let Some(child) = &mut self.child {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
  fn drop(&mut self) {
    if !self.0.as_os_str().is_empty() {
      let _ = std::fs::remove_file(&self.0);
    }
  }
}

struct Connection {
  reader: BufReader<TcpStream>,
  writer: TcpStream,
  port: u16,
}

impl Connection {
  fn open(port: u16) -> std::io::Result<Self> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_nodelay(true)?;
    Ok(Self {
      writer: stream.try_clone()?,
      reader: BufReader::new(stream),
      port,
    })
  }

  /// One request, reconnecting once if the server closed the connection.
  fn request(&mut self, method: &str, path: &str, body: &str) -> Result<String, String> {
    if let Ok(r) = self.exchange(method, path, body) {
      return r;
    }
    *self = Self::open(self.port).map_err(|e| e.to_string())?;
    self.exchange(method, path, body).map_err(|e| e.to_string())?
  }

  fn exchange(&mut self, method: &str, path: &str, body: &str) -> std::io::Result<Result<String, String>> {
    let request = format!(
      "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
      body.len()
    );
    self.writer.write_all(request.as_bytes())?;
    let mut status = String::new();
    if self.reader.read_line(&mut status)? == 0 {
      return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    let mut length = None;
    let mut chunked = false;
    loop {
      let mut line = String::new();
      self.reader.read_line(&mut line)?;
      let line = line.trim_end();
      if line.is_empty() {
        break;
      }
      if let Some((k, v)) = line.split_once(':') {
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "content-length" {
          length = v.parse::<usize>().ok();
        } else if k == "transfer-encoding" && v.eq_ignore_ascii_case("chunked") {
          chunked = true;
        }
      }
    }
    let mut out = Vec::new();
    if chunked {
      loop {
        let mut size = String::new();
        self.reader.read_line(&mut size)?;
        let n = usize::from_str_radix(size.trim(), 16).map_err(|_| std::io::ErrorKind::InvalidData)?;
        let mut chunk = vec![0; n + 2];
        self.reader.read_exact(&mut chunk)?;
        if n == 0 {
          break;
        }
        out.extend_from_slice(&chunk[..n]);
      }
    } else {
      let mut chunk = vec![0; length.unwrap_or(0)];
      self.reader.read_exact(&mut chunk)?;
      out = chunk;
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    Ok(if status.split_whitespace().nth(1) == Some("200") {
      Ok(text)
    } else {
      Err(format!("{} {}", status.trim(), text))
    })
  }
}

/// What one run of a binary on a script took.
#[derive(Clone, Copy, Debug)]
pub struct ScriptRun {
  pub wall: Duration,
  /// `maximum resident set size` from `/usr/bin/time -l`, in bytes.
  pub peak_rss: u64,
}

/// Runs `binary script` under `/usr/bin/time -l`, failing unless the
/// script loaded to the end with no failed expectation.
///
/// # Errors
///
/// The binary fails to run, exits unsuccessfully or prints a failure.
pub fn run_script(binary: &Path, script: &Path) -> Result<ScriptRun, String> {
  let dir = script.parent().unwrap_or(Path::new("."));
  let start = Instant::now();
  let out = Command::new("/usr/bin/time")
    .arg("-l")
    .arg(binary)
    .arg(script)
    .current_dir(dir)
    .output()
    .map_err(|e| e.to_string())?;
  let wall = start.elapsed();
  let stdout = String::from_utf8_lossy(&out.stdout);
  let stderr = String::from_utf8_lossy(&out.stderr);
  let completed = stdout.lines().rev().find(|l| !l.trim().is_empty()) == Some("Load successful");
  if !out.status.success() || !completed || stdout.contains("FAILURE") {
    let tail: String = stdout.lines().rev().take(5).collect::<Vec<_>>().join(" | ");
    return Err(format!("{} on {}: {tail}", binary.display(), script.display()));
  }
  let peak_rss = stderr
    .lines()
    .find(|l| l.contains("maximum resident set size"))
    .and_then(|l| l.split_whitespace().next())
    .and_then(|n| n.parse().ok())
    .unwrap_or(0);
  Ok(ScriptRun { wall, peak_rss })
}
