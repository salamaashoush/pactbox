//! A bare HTTP/1.1 client for driving a server under test, so each
//! response's status line, headers and body are seen as sent.

use std::fmt::Write;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(crate) struct Reply {
  pub(crate) status: u16,
  pub(crate) head: String,
  pub(crate) body: String,
}

impl Reply {
  pub(crate) fn header(&self, name: &str) -> Option<&str> {
    self.head.lines().find_map(|l| {
      let (k, v) = l.split_once(':')?;
      k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
  }
}

pub(crate) async fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
  let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
  let mut req = format!(
    "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
    body.len()
  );
  for (k, v) in headers {
    write!(req, "{k}: {v}\r\n").unwrap();
  }
  req.push_str("\r\n");
  req.push_str(body);
  stream.write_all(req.as_bytes()).await.unwrap();
  let mut bytes = Vec::new();
  stream.read_to_end(&mut bytes).await.unwrap();
  let raw = String::from_utf8_lossy(&bytes);
  let (head, body) = raw.split_once("\r\n\r\n").unwrap();
  let status = head.split(' ').nth(1).unwrap().parse().unwrap();
  Reply {
    status,
    head: head.to_owned(),
    body: body.to_owned(),
  }
}

pub(crate) async fn post(port: u16, path: &str, body: &str) -> Reply {
  request(port, "POST", path, &[("Content-Type", "application/json")], body).await
}
