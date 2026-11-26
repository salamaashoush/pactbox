//! Mining a development network: the node alone, every chain from its
//! genesis block, serving the mining API, and `kda-chainweb-miner`'s CPU
//! worker solving its work through it. Every block the node takes is
//! validated and run as any other, a transfer sent to the node is mined
//! and polled, and an update stream tells a miner its work went stale.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::sync::mpsc;
  use std::time::{Duration, SystemTime, UNIX_EPOCH};

  use kda_chainweb_header::{WorkHeader, encode_chain};
  use kda_chainweb_miner::client::{Client, ClientError, Connection};
  use kda_chainweb_miner::log::{Level, Logger};
  use kda_chainweb_miner::mine::miner_json;
  use kda_chainweb_miner::worker::{Cpu, Job, Stop, Worker};
  use kda_chainweb_node::{MiningConfig, Node, Running};
  use kda_chainweb_pact::Miner;
  use kda_chainweb_rest::AccessLog;
  use kda_chainweb_store::Store;
  use kda_chainweb_version::{ChainId, ChainwebVersion};
  use kda_pact_crypto::decode_base16;
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{Tx, cap};
  use kda_pact_num::Decimal;
  use kda_pact_value::PactValue;
  use kda_pact_value::json::Json;

  const KEY: &str = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";

  fn now_micros() -> i64 {
    SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kda-chainweb-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  /// A development node mining alone, its mining API on a free port.
  fn mining_node(name: &str) -> (Running, PathBuf) {
    let dir = temp_dir(name);
    let data = dir.clone();
    let init = move || -> Result<Node, String> {
      let store = Store::open(&data, ChainwebVersion::development()).map_err(|e| e.to_string())?;
      let mut node = Node::open(store, Box::new(now_micros)).map_err(|e| e.to_string())?;
      node.start_from_genesis().map_err(|e| e.to_string())?;
      Ok(node)
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let mut config = MiningConfig::new(Miner::new(format!("k:{KEY}"), [KEY.to_owned()]));
    config.payload_refresh = Duration::from_millis(200);
    let log = AccessLog::file(&dir).expect("a log");
    let running = Running::start_mining(init, listener, log, Some(config)).expect("a node");
    (running, dir)
  }

  fn client(running: &Running) -> Client {
    let mut client = Client::new(&Connection {
      node: running.address().to_string(),
      tls: false,
      insecure: false,
      timeout: Duration::from_secs(30),
    });
    let info = client.info().expect("/info");
    assert_eq!(info.version, "development");
    assert_eq!(info.chains, 20);
    client
  }

  fn solve(work: WorkHeader) -> kda_chainweb_header::Work {
    let job = Job {
      chain: work.chain,
      target: work.target,
      work: work.work,
    };
    Cpu::new(Logger::new(Level::Error), 2)
      .solve(&job, &Stop::new())
      .expect("no failure")
      .expect("solved")
  }

  fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(Duration::from_secs(30)))
      .build()
      .into()
  }

  fn base(running: &Running) -> String {
    format!("http://{}/chainweb/0.0/development", running.address())
  }

  /// Work on `chain`, asked for as `?chain=`.
  fn work_on(running: &Running, chain: ChainId) -> WorkHeader {
    let mut r = agent()
      .get(format!("{}/mining/work?chain={chain}", base(running)))
      .header("content-type", "application/json")
      .force_send_body()
      .send(miner_json(KEY, None).as_bytes())
      .expect("work");
    WorkHeader::decode(&r.body_mut().read_to_vec().expect("a body")).expect("work")
  }

  /// Each chain's height, from `/cut`, which is the cut of what Pact ran.
  fn heights(running: &Running) -> Vec<(u32, u64)> {
    let text = agent()
      .get(format!("{}/cut", base(running)))
      .call()
      .expect("/cut")
      .body_mut()
      .read_to_string()
      .expect("a body");
    let json = Json::parse(&text).expect("json");
    let Some(Json::Object(hashes)) = json.get("hashes") else {
      panic!("no hashes in {text}");
    };
    hashes
      .iter()
      .map(|(c, h)| {
        let Some(Json::Number(height)) = h.get("height") else {
          panic!("no height in {text}");
        };
        (c.parse().expect("a chain"), height.parse().expect("a height"))
      })
      .collect()
  }

  fn total(running: &Running) -> u64 {
    heights(running).iter().map(|(_, h)| h).sum()
  }

  #[test]
  fn a_cpu_miner_mines_the_development_network() {
    let (running, _dir) = mining_node("mining");
    let client = client(&running);
    assert_eq!(total(&running), 0);
    for mined in 1..=8 {
      let work = client.work(&miner_json(KEY, None)).expect("work");
      client.solved(&solve(work)).expect("accepted");
      assert_eq!(total(&running), mined, "every solved block is run");
    }

    let other = miner_json("00", Some("someone"));
    match client.work(&other) {
      Err(ClientError::Status { status: 403, body, .. }) => assert_eq!(body, "Unauthorized Miner: someone"),
      r => panic!("{r:?}"),
    }

    let work = client.work(&miner_json(KEY, None)).expect("work");
    let solved = solve(work);
    client.solved(&solved).expect("accepted");
    match client.solved(&solved) {
      Err(ClientError::Status { status: 404, body, .. }) => assert_eq!(body, "No associated Payload"),
      r => panic!("{r:?}"),
    }
    let garbage = agent()
      .post(format!("{}/mining/solved", base(&running)))
      .send(&b"not a header"[..])
      .expect("an answer");
    assert_eq!(garbage.status().as_u16(), 400);
  }

  #[test]
  fn a_new_cut_makes_work_stale() {
    let (running, _dir) = mining_node("mining-updates");
    let client = client(&running);
    let chain = ChainId(3);
    let mut updates = client.updates(chain).expect("a stream");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
      let event = updates.next_event();
      let _ = tx.send(event.map_err(|e| e.to_string()));
    });
    std::thread::sleep(Duration::from_millis(200));
    assert!(rx.try_recv().is_err(), "no event before a block");
    let work = work_on(&running, chain);
    assert_eq!(work.chain, chain);
    client.solved(&solve(work)).expect("accepted");
    let event = rx.recv_timeout(Duration::from_secs(30)).expect("an event");
    assert_eq!(event, Ok(Some("New Cut".to_owned())));

    let refused = agent()
      .get(format!("{}/mining/updates", base(&running)))
      .force_send_body()
      .send(&encode_chain(chain)[..3])
      .expect("an answer");
    assert_eq!(refused.status().as_u16(), 500);
  }

  #[test]
  fn a_transfer_is_mined() {
    let (running, _dir) = mining_node("mining-transfer");
    let client = client(&running);
    // A command is checked against its block's parent's time, which on a
    // new network is genesis's, years ago: blocks of today come first.
    while heights(&running).iter().any(|(_, h)| *h == 0) {
      client
        .solved(&solve(client.work(&miner_json(KEY, None)).expect("work")))
        .expect("accepted");
    }
    let [from, to, ..] = ACCOUNTS;
    let secret: [u8; 32] = decode_base16(from.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let string = |s: &str| PactValue::String(s.into());
    let amount = PactValue::Decimal(Decimal::parse("1.5").expect("a decimal"));
    let tx = Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.5)", from.name, to.name))
      .sender(from.name)
      .signed_by(
        from.public_key,
        secret,
        vec![
          cap("coin.TRANSFER", vec![string(from.name), string(to.name), amount]).expect("cap"),
          cap("coin.GAS", Vec::new()).expect("cap"),
        ],
      );
    let created = now_micros() / 1_000_000 - 60;
    let command = tx.command(&tx.payload("development", ChainId(0), created, "mined"));
    let sent = agent()
      .post(format!("{}/chain/0/pact/api/v1/send", base(&running)))
      .header("content-type", "application/json")
      .send(format!("{{\"cmds\":[{}]}}", command.to_json()))
      .expect("/send")
      .body_mut()
      .read_to_string()
      .expect("a body");
    assert!(sent.contains(&command.hash.to_string()), "{sent}");
    let poll = format!("{{\"requestKeys\":[\"{}\"]}}", command.hash);
    std::thread::sleep(Duration::from_millis(500));
    for _ in 0..100 {
      client.solved(&solve(work_on(&running, ChainId(0)))).expect("accepted");
      let answer = agent()
        .post(format!("{}/chain/0/pact/api/v1/poll", base(&running)))
        .header("content-type", "application/json")
        .send(&poll)
        .expect("/poll")
        .body_mut()
        .read_to_string()
        .expect("a body");
      if answer.contains("\"status\":\"success\"") {
        assert!(answer.contains("Write succeeded"), "{answer}");
        return;
      }
    }
    panic!("the transfer was never mined");
  }
}
