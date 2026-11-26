//! A running node's operations endpoints: the backup API makes a backup a
//! store opens with the node's heads, `/metrics` reports the node in
//! Prometheus's text format, the P2P API answers `GET /config` with the
//! configuration, and `headerStream` turns on the update streams.

#[cfg(test)]
mod tests {
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::path::PathBuf;

  use kda_chainweb_node::config::Loaded;
  use kda_chainweb_node::{Node, P2p, P2pConfig, Running, Services};
  use kda_chainweb_rest::AccessLog;
  use kda_chainweb_store::Store;
  use kda_chainweb_sync::{PeerDb, tls};
  use kda_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};

  fn version() -> ChainwebVersion {
    ChainwebVersion::development_with(ChainGraph::pair())
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kda-chainweb-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  /// A bare HTTP/1.1 exchange: the status, the content type and the body.
  fn request(address: SocketAddr, method: &str, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(address).expect("the node listens");
    write!(
      stream,
      "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
    .expect("sent");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("a reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("a response");
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    let content_type = head
      .lines()
      .find_map(|l| l.strip_prefix("content-type: "))
      .unwrap_or("")
      .to_owned();
    (status, content_type, body.to_owned())
  }

  #[test]
  fn backups_restore_and_metrics_report() {
    let data = temp_dir("operated");
    let backups = data.join("backups");
    let init = {
      let data = data.clone();
      move || -> Result<Node, String> {
        let store = Store::open(&data, version()).map_err(|e| e.to_string())?;
        let mut node = Node::open(store, Box::new(|| 1_700_000_000_000_000)).map_err(|e| e.to_string())?;
        node.start_from_genesis().map_err(|e| e.to_string())?;
        Ok(node)
      }
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let services = Services {
      backup: Some(backups.clone()),
      ..Services::default()
    };
    let running = Running::start_services(init, listener, AccessLog::Stdout, services).expect("the node starts");
    let address = running.address();
    let base = "/chainweb/0.0/development";

    let (status, content_type, name) = request(address, "POST", &format!("{base}/make-backup?backupPact"));
    assert_eq!((status, content_type.as_str()), (202, "text/plain;charset=utf-8"));
    assert!(name.parse::<u128>().is_ok(), "{name}");
    let done = (0..200).find_map(|_| {
      let (status, _, body) = request(address, "GET", &format!("{base}/check-backup/{name}"));
      assert_eq!(status, 200);
      if body == "backup-done" {
        return Some(());
      }
      assert_eq!(body, "backup-in-progress");
      std::thread::sleep(std::time::Duration::from_millis(20));
      None
    });
    assert!(done.is_some(), "the backup finishes");
    assert_eq!(
      request(address, "GET", &format!("{base}/check-backup/nothing")),
      (404, "text/plain;charset=utf-8".to_owned(), "no such backup".to_owned())
    );
    assert_eq!(request(address, "GET", &format!("{base}/make-backup")).0, 405);

    // Chainweb writes a failed backup's status where it does not read it.
    std::fs::create_dir_all(backups.join("failed").join("0")).expect("a directory");
    std::fs::write(backups.join("failed").join("status"), "backup-in-progress").expect("written");
    std::fs::write(backups.join("failed").join("0").join("status"), "backup-failed").expect("written");
    assert_eq!(
      request(address, "GET", &format!("{base}/check-backup/failed")).2,
      "backup-in-progress"
    );

    let (status, content_type, metrics) = request(address, "GET", "/metrics");
    assert_eq!(status, 200);
    assert!(content_type.starts_with("text/plain; version=0.0.4"), "{content_type}");
    for line in [
      "# TYPE chainweb_block_height gauge",
      "chainweb_block_height{chain=\"0\"} 0",
      "chainweb_block_height{chain=\"1\"} 0",
      "chainweb_mempool_pending{chain=\"0\"} 0",
      "chainweb_http_requests_total{api=\"service\",status=\"202\"} 1",
      "chainweb_http_requests_total{api=\"service\",status=\"404\"} 1",
      "chainweb_peer_requests_total{result=\"sent\"} 0",
    ] {
      assert!(metrics.lines().any(|l| l == line), "{line} in\n{metrics}");
    }

    let restored = Store::open(&backups.join(&name), version()).expect("the backup opens");
    let live = Store::open(&data, version()).expect("the store");
    for chain in [ChainId(0), ChainId(1)] {
      assert_eq!(
        restored.head(chain).expect("the backup"),
        live.head(chain).expect("the store")
      );
    }
    drop(running);
  }

  #[test]
  fn the_configuration_decides_get_config_and_the_update_streams() {
    let clock = || 1_700_000_000_000_000;
    for header_stream in [true, false] {
      let data = temp_dir(&format!("configured-{header_stream}"));
      let text = format!("chainweb:\n  chainwebVersion: development\n  headerStream: {header_stream}\n");
      let loaded = Loaded::read(&[("node.yaml".to_owned(), text)]).expect("read");
      let p2p = P2p::open(
        P2pConfig::new(
          "127.0.0.1:0".parse().expect("an address"),
          Some("127.0.0.1".to_owned()),
          data.join("p2p"),
        ),
        &version(),
        PeerDb::of(&version(), []),
        clock(),
      )
      .expect("P2P");
      let me = p2p.me().cloned().expect("an address");
      let (server, _network) = p2p.split().expect("TLS");
      let init = {
        let data = data.clone();
        move || -> Result<Node, String> {
          let store = Store::open(&data, version()).map_err(|e| e.to_string())?;
          let mut node = Node::open(store, Box::new(clock)).map_err(|e| e.to_string())?;
          node.start_from_genesis().map_err(|e| e.to_string())?;
          Ok(node)
        }
      };
      let services = Services {
        p2p: Some(server),
        header_stream: loaded.config.header_stream,
        config: Some(loaded.published()),
        ..Services::default()
      };
      let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
      let running = Running::start_services(init, listener, AccessLog::Stdout, services).expect("the node starts");

      let agent = tls::peer_agent(&me, std::time::Duration::from_secs(10)).expect("an agent");
      let mut answer = agent
        .get(format!("https://{}/config", me.address))
        .call()
        .expect("an answer");
      assert_eq!(answer.status().as_u16(), 200);
      assert_eq!(answer.body_mut().read_to_string().expect("a body"), loaded.published());

      let mut stream = TcpStream::connect(running.address()).expect("the node listens");
      write!(
        stream,
        "GET /chainweb/0.0/development/header/updates HTTP/1.1\r\nHost: localhost\r\n\r\n"
      )
      .expect("sent");
      let mut status = [0; 12];
      stream.read_exact(&mut status).expect("a status line");
      let expected: &[u8] = if header_stream {
        b"HTTP/1.1 200"
      } else {
        b"HTTP/1.1 404"
      };
      assert_eq!(&status, expected);
    }
  }
}
