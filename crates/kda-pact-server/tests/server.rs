//! The server on an ephemeral port, driven over HTTP. Expected bodies were
//! recorded from `pact -s` 5.4.1 with the same requests.

#[cfg(test)]
mod tests {
  use std::fmt::Write;
  use std::path::PathBuf;
  use std::sync::atomic::{AtomicUsize, Ordering};

  use kda_pact_api::Command;
  use kda_pact_server::{Server, ServerConfig};
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpStream;

  struct Reply {
    status: u16,
    head: String,
    body: String,
  }

  impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
      self.head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
      })
    }
  }

  async fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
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
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Reply {
      status,
      head: head.to_owned(),
      body: body.to_owned(),
    }
  }

  async fn post(port: u16, path: &str, body: &str) -> Reply {
    request(port, "POST", path, &[("Content-Type", "application/json")], body).await
  }

  /// The payload text the recording script wrote, Python's `json.dumps`.
  fn command(code: &str, nonce: &str) -> Command {
    Command::new(
      format!(
        r#"{{"networkId": null, "payload": {{"exec": {{"data": {{}}, "code": {code:?}}}}}, "signers": [], "meta": {{"creationTime": 0, "ttl": 0, "gasLimit": 0, "chainId": "", "gasPrice": 0, "sender": ""}}, "nonce": {nonce:?}}}"#
      ),
      Vec::new(),
    )
  }

  fn scratch_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("kda-pact-server-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
  }

  async fn start(persist_dir: Option<PathBuf>, log_dir: PathBuf) -> u16 {
    let config = ServerConfig {
      port: 0,
      persist_dir,
      log_dir: Some(log_dir),
      verbose: false,
      gas_limit: None,
    };
    let server = Server::bind(&config).await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(server.run());
    port
  }

  const MODULE: &str = r#"(module m g (defcap g () true)
    (defschema s v:integer)
    (deftable t:{s})
    (defun bump () (with-read t "k" {"v" := v} (update t "k" {"v": (+ v 1)}) (+ v 1))))
  (create-table t)
  (insert t "k" {"v": 0})"#;

  #[tokio::test]
  async fn serves_the_reference_api() {
    let dir = scratch_dir();
    let port = start(None, dir.clone()).await;

    let missing = post(port, "/api/v1/local", "{}").await;
    assert_eq!(
      (missing.status, missing.body.as_str()),
      (400, r#"Error in $: key "cmd" not found"#)
    );

    let local = command("(+ 1 2)", "a");
    let r = post(port, "/api/v1/local", &local.to_json()).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("application/json;charset=utf-8"));
    assert_eq!(
      r.body,
      r#"{"gas":0,"result":{"status":"success","data":{"int":3}},"reqKey":"6kJ7jBBPnLUaLffAbZn9JJmO_VvTnp2fvLB-9xH0yos","logs":"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g","metaData":null,"continuation":null,"txId":null}"#
    );
    let again = post(port, "/api/v1/send", &format!(r#"{{"cmds":[{}]}}"#, local.to_json())).await;
    assert_eq!(
      (again.status, again.body.as_str()),
      (
        400,
        "Request key: 6kJ7jBBPnLUaLffAbZn9JJmO_VvTnp2fvLB-9xH0yos has already been submitted. If you are resubmitting a valid transaction, try changing the nonce in the payload"
      )
    );

    let deploy = command(MODULE, "m1");
    let b1 = command("(m.bump)", "b1");
    let sent = post(
      port,
      "/api/v1/send",
      &format!(r#"{{"cmds":[{},{}]}}"#, deploy.to_json(), b1.to_json()),
    )
    .await;
    assert_eq!(
      sent.body,
      format!(
        r#"{{"requestKeys":["{}","{}"]}}"#,
        deploy.hash.to_text(),
        b1.hash.to_text()
      )
    );
    let listened = post(
      port,
      "/api/v1/listen",
      &format!(r#"{{"listen":"{}"}}"#, b1.hash.to_text()),
    )
    .await;
    assert_eq!(listened.status, 200);
    assert!(listened.body.contains(r#""data":{"int":1}"#), "{}", listened.body);
    assert!(listened.body.ends_with(r#""txId":2}"#), "{}", listened.body);

    let polled = post(
      port,
      "/api/v1/poll",
      &format!(
        r#"{{"requestKeys":["{}","{}"]}}"#,
        b1.hash.to_text(),
        deploy.hash.to_text()
      ),
    )
    .await;
    assert_eq!(polled.status, 200);
    assert!(polled.body.starts_with(&format!(r#"{{"{}":"#, b1.hash.to_text())));

    // A resubmitted command runs before it is refused, so its write stays.
    assert_eq!(
      post(port, "/api/v1/send", &format!(r#"{{"cmds":[{}]}}"#, b1.to_json()))
        .await
        .status,
      400
    );
    let bumped = post(port, "/api/v1/local", &command("(m.bump)", "b2").to_json()).await;
    assert!(bumped.body.contains(r#""data":{"int":3}"#), "{}", bumped.body);

    let unknown = command("1", "never sent").hash.to_text();
    assert_eq!(
      post(port, "/api/v1/listen", &format!(r#"{{"listen":"{unknown}"}}"#))
        .await
        .status,
      404
    );
    let poll_unknown = format!(r#"{{"requestKeys":["{}","{unknown}"]}}"#, b1.hash.to_text());
    assert_eq!(post(port, "/api/v1/poll", &poll_unknown).await.status, 404);

    std::fs::remove_dir_all(dir).unwrap();
  }

  #[tokio::test]
  async fn routes_negotiates_and_answers_cors_as_the_reference() {
    let dir = scratch_dir();
    let port = start(None, dir.clone()).await;
    let v = request(port, "GET", "/version", &[], "").await;
    assert_eq!((v.status, v.body.as_str()), (200, "pact version 5.4.1"));
    assert_eq!(v.header("content-type"), Some("text/plain;charset=utf-8"));
    assert_eq!(request(port, "POST", "/version", &[], "").await.status, 405);
    assert_eq!(request(port, "GET", "/nope", &[], "").await.status, 404);
    assert_eq!(request(port, "POST", "/api/v1/local", &[], "{}").await.status, 415);

    let preflight = request(
      port,
      "OPTIONS",
      "/api/v1/local",
      &[("Origin", "http://x"), ("Access-Control-Request-Method", "POST")],
      "",
    )
    .await;
    assert_eq!(preflight.status, 200);
    assert_eq!(
      preflight.header("access-control-allow-methods"),
      Some("GET, POST, HEAD")
    );
    let cors = request(port, "GET", "/version", &[("Origin", "http://x")], "").await;
    assert_eq!(cors.header("access-control-allow-origin"), Some("*"));

    let log = std::fs::read_to_string(dir.join("pact-server.log")).unwrap();
    assert!(log.contains("\"GET /version HTTP/1.1\" 200 18"), "{log}");
    std::fs::remove_dir_all(dir).unwrap();
  }

  #[tokio::test]
  async fn a_restarted_server_keeps_its_database_and_history() {
    let dir = scratch_dir();
    let deploy = command(MODULE, "m1");
    let b1 = command("(m.bump)", "b1");
    let port = start(Some(dir.join("db")), dir.clone()).await;
    let sent = post(
      port,
      "/api/v1/send",
      &format!(r#"{{"cmds":[{},{}]}}"#, deploy.to_json(), b1.to_json()),
    )
    .await;
    assert_eq!(sent.status, 200);
    let first = post(
      port,
      "/api/v1/listen",
      &format!(r#"{{"listen":"{}"}}"#, b1.hash.to_text()),
    )
    .await;

    let port = start(Some(dir.join("db")), dir.clone()).await;
    let again = post(
      port,
      "/api/v1/listen",
      &format!(r#"{{"listen":"{}"}}"#, b1.hash.to_text()),
    )
    .await;
    assert_eq!((again.status, &again.body), (200, &first.body));
    let resent = post(port, "/api/v1/send", &format!(r#"{{"cmds":[{}]}}"#, b1.to_json())).await;
    assert_eq!(resent.status, 400);
    // Transaction ids restart at 0 on reopening, so the resent bump's write
    // lands under a lower id than the first one's and is shadowed by it.
    let bumped = post(port, "/api/v1/local", &command("(m.bump)", "b2").to_json()).await;
    assert!(bumped.body.contains(r#""data":{"int":2}"#), "{}", bumped.body);
    std::fs::remove_dir_all(dir).unwrap();
  }
}
