//! A running node's operations endpoints: the backup API makes a backup a
//! store opens with the node's heads, `/metrics` reports the node in
//! Prometheus's text format, the P2P API answers `GET /config` with the
//! configuration, and `headerStream` turns on the update streams.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::path::PathBuf;
  use std::sync::Arc;

  use pactbox_api::{LocalOptions, PactResult};
  use pactbox_chainweb_header::{Cut, Versions};
  use pactbox_chainweb_node::config::Loaded;
  use pactbox_chainweb_node::{Node, P2p, P2pConfig, Running, Services};
  use pactbox_chainweb_payload::PayloadWithOutputs;
  use pactbox_chainweb_rest::AccessLog;
  use pactbox_chainweb_store::{Retention, Store};
  use pactbox_chainweb_sync::{PeerDb, tls};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{LocalResult, Network, NetworkConfig, Tx};

  fn version() -> ChainwebVersion {
    ChainwebVersion::development_with(ChainGraph::pair())
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-{name}-{}", std::process::id()));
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
    let live = Store::open(&data, version()).expect("the store");
    let init = {
      let store = live.clone();
      move || -> Result<Node, String> {
        let node = Node::open(store, Box::new(|| 1_700_000_000_000_000)).map_err(|e| e.to_string())?;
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
    let mut not_yet = 0;
    let done = (0..200).find_map(|_| {
      let (status, _, body) = request(address, "GET", &format!("{base}/check-backup/{name}"));
      // The backup starts after the answer, so a check that comes first
      // finds no status yet, as chainweb-node's does.
      if (status, body.as_str()) == (404, "no such backup") {
        not_yet += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
        return None;
      }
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
    let not_found = format!(
      "chainweb_http_requests_total{{api=\"service\",status=\"404\"}} {}",
      1 + not_yet
    );
    for line in [
      "# TYPE chainweb_block_height gauge",
      "chainweb_block_height{chain=\"0\"} 0",
      "chainweb_block_height{chain=\"1\"} 0",
      "chainweb_mempool_pending{chain=\"0\"} 0",
      "chainweb_http_requests_total{api=\"service\",status=\"202\"} 1",
      &not_found,
      "chainweb_peer_requests_total{result=\"sent\"} 0",
    ] {
      assert!(metrics.lines().any(|l| l == line), "{line} in\n{metrics}");
    }

    let restored = Store::open(&backups.join(&name), version()).expect("the backup opens");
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
          let node = Node::open(store, Box::new(clock)).map_err(|e| e.to_string())?;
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

  fn run_local_burst(node: &Node, chain: ChainId, cmd: &pactbox_api::Command, iterations: u64) {
    for i in 0..iterations {
      let opts = LocalOptions {
        preflight: i % 2 == 1,
        skip_signatures: true,
        rewind_depth: i % 2,
      };
      match node.local(chain, cmd, opts).expect("local succeeds") {
        LocalResult::Legacy(r) | LocalResult::Preflight(r) => {
          assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
        },
        other => panic!("unexpected {other:?}"),
      }
    }
  }

  fn triangle_network(rounds: u64) -> (ChainwebVersion, Network, Vec<(ChainId, pactbox_api::Command)>) {
    let v = ChainwebVersion::development_with(ChainGraph::triangle());
    let mut net = Network::new(NetworkConfig {
      version: v.clone(),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    let payer = ACCOUNTS[9];
    for round in 1..=rounds {
      for c in 0..3 {
        let tx = Tx::exec(format!("(+ {round} {c})")).sender(payer.name).signed_by(
          payer.public_key,
          payer.secret_bytes(),
          Vec::new(),
        );
        net.send(ChainId(c), &tx).expect("sent");
      }
    }
    let query_tx = Tx::exec(format!("(coin.get-balance \"{}\")", payer.name))
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    let query_cmds = (0..3)
      .map(|c| (ChainId(c), net.command(ChainId(c), &query_tx).expect("command")))
      .collect();
    (v, net, query_cmds)
  }

  #[test]
  fn parallel_chains_local_online_compaction_and_nonblocking_backup() {
    let (v, net, query_cmds) = triangle_network(6);
    let versions = Versions::new(vec![v.clone()]);

    let data = temp_dir("parallel-ops");
    let backup_dir = temp_dir("parallel-backup");
    let store = Store::open(&data, v.clone()).expect("store");
    let now = net.now();
    let node = Arc::new(Node::open(store, Box::new(move || now)).expect("node"));
    node.start_from_genesis().expect("parallel genesis");

    for chain in net.chains() {
      for block in chain.blocks().iter().skip(1) {
        let payload = PayloadWithOutputs::new(block.transactions.clone(), block.outputs.clone());
        node.store().insert_block(&block.header, &payload).expect("stored");
      }
    }

    let cut4 = Cut::new(
      &versions,
      (0..3)
        .map(|c| {
          let h = net.chain(ChainId(c)).expect("c").block(4).expect("b4").header.clone();
          (ChainId(c), h)
        })
        .collect::<BTreeMap<_, _>>(),
    )
    .expect("cut 4");
    for (chain, res) in node.advance(&cut4) {
      res.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
    }

    let cut_head = Cut::new(
      &versions,
      net.chains().iter().map(|c| (c.id(), c.head().header.clone())).collect(),
    )
    .expect("head cut");

    std::thread::scope(|s| {
      for worker in 0..8 {
        let node = Arc::clone(&node);
        let (chain, cmd) = query_cmds[worker % query_cmds.len()].clone();
        s.spawn(move || run_local_burst(&node, chain, &cmd, 10));
      }
      let adv_node = Arc::clone(&node);
      let adv = s.spawn(move || {
        for (chain, res) in adv_node.advance(&cut_head) {
          res.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
        }
      });
      let bak_node = Arc::clone(&node);
      let bak_dir = backup_dir.clone();
      let bak = s.spawn(move || {
        bak_node.store().backup_blocks(&bak_dir, true).expect("backup blocks");
        for chain in bak_node.running() {
          bak_node.backup_chain(chain, &bak_dir).expect("backup chain");
        }
      });
      adv.join().expect("advance thread");
      bak.join().expect("backup thread");
    });

    let restored = Store::open(&backup_dir, v).expect("restored store opens");
    for c in 0..3 {
      let (head, _) = restored.head(ChainId(c)).expect("head").expect("some head");
      assert!(head.height() >= 4, "backup height {} >= 4", head.height());
      let _state = restored.open_chain(ChainId(c)).expect("chain state matches head");
    }

    let retention = Retention {
      depth: 2,
      pact: true,
      blocks: false,
      keep: 2_000,
      transaction_index: false,
    };
    let compacted = node
      .compact(retention)
      .expect("online compaction")
      .expect("compaction target exists");
    assert_eq!(compacted.target, net.chain(ChainId(0)).expect("c0").height() - 2);
    assert!(compacted.rows > 0, "expected rows compacted, got {}", compacted.rows);

    for (chain, cmd) in &query_cmds {
      run_local_burst(&node, *chain, cmd, 1);
    }

    drop(restored);
    drop(node);
    let _ = std::fs::remove_dir_all(data);
    let _ = std::fs::remove_dir_all(backup_dir);
  }
}
