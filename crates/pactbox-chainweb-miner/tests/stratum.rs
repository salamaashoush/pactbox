//! A Stratum session with a fake ASIC: it authorizes and subscribes, is
//! given its share target and a job, submits a share that solves the
//! block (accepted, and the worker returns the solved work), the same
//! share again once the job is closed (stale), and a nonce that misses
//! its share target (refused).

#[cfg(test)]
mod tests {
  use std::io::{BufRead, BufReader, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::sync::mpsc;
  use std::time::Duration;

  use pactbox_chainweb_header::Work;
  use pactbox_chainweb_miner::log::{Level, Logger};
  use pactbox_chainweb_miner::stratum::protocol::compose_nonce;
  use pactbox_chainweb_miner::stratum::{Difficulty, Stratum};
  use pactbox_chainweb_miner::target::level_target;
  use pactbox_chainweb_miner::worker::{Job, Stop, Worker};
  use pactbox_chainweb_version::{ChainId, HashTarget};
  use pactbox_crypto::decode_base16;
  use pactbox_value::json::Json;

  struct Asic {
    out: TcpStream,
    lines: BufReader<TcpStream>,
  }

  impl Asic {
    fn connect(address: SocketAddr) -> Self {
      let out = TcpStream::connect(address).expect("a session");
      out.set_read_timeout(Some(Duration::from_secs(30))).expect("a timeout");
      let lines = BufReader::new(out.try_clone().expect("a clone"));
      Self { out, lines }
    }

    fn send(&mut self, line: &str) {
      self.out.write_all(format!("{line}\n").as_bytes()).expect("sent");
    }

    fn line(&mut self) -> String {
      let mut line = String::new();
      self.lines.read_line(&mut line).expect("a line");
      line.trim_end().to_owned()
    }

    fn json(&mut self) -> Json {
      let line = self.line();
      Json::parse(&line).unwrap_or_else(|| panic!("not JSON: {line}"))
    }

    /// The next message that is not a `mining.notify`: the worker makes a
    /// job every `rate`, and the session notifies the miner of it whenever
    /// it is made, between any two answers.
    fn answer(&mut self) -> Json {
      loop {
        let line = self.json();
        if line.get("method").and_then(Json::as_str) != Some("mining.notify") {
          return line;
        }
      }
    }

    /// The next `mining.notify`: the job id and its work.
    fn job(&mut self) -> (String, Work) {
      let n = self.json();
      assert_eq!(n.get("method").and_then(Json::as_str), Some("mining.notify"));
      let params = n.get("params").and_then(Json::as_array).expect("params");
      assert_eq!(params[2], Json::Bool(true));
      let id = params[0].as_str().expect("a job id").to_owned();
      let work = decode_base16(params[1].as_str().expect("work").as_bytes()).expect("hex");
      (id, Work::new(work).expect("work"))
    }
  }

  fn hex_target(line: &Json) -> String {
    assert_eq!(line.get("method").and_then(Json::as_str), Some("mining.set_target"));
    line.get("params").and_then(Json::as_array).expect("params")[0]
      .as_str()
      .expect("a target")
      .to_owned()
  }

  /// The first nonce suffix that makes `work` pass `test`.
  fn share(work: &Work, nonce1: u64, test: impl Fn(&Work) -> bool) -> u64 {
    (0u64..1 << 40)
      .find(|n| {
        let mut w = work.clone();
        w.set_nonce(compose_nonce(nonce1, *n));
        test(&w)
      })
      .unwrap_or_default()
  }

  fn easy() -> HashTarget {
    let mut t = [0xff; 32];
    t[31] = 0;
    t[30] = 0x3f;
    t
  }

  fn job(target: HashTarget) -> Job {
    Job {
      chain: ChainId(0),
      target,
      work: Work::new((0..286u32).map(|i| u8::try_from(i % 251).unwrap_or(0)).collect()).expect("work"),
    }
  }

  #[test]
  fn a_session_mines_a_block() {
    let log = Logger::new(Level::Error);
    let address: SocketAddr = "127.0.0.1:0".parse().expect("an address");
    let stratum = Stratum::start(&log, address, Difficulty::Block, Duration::from_millis(100)).expect("a server");
    let mut asic = Asic::connect(stratum.address());

    asic.send(r#"{"id":1,"method":"mining.authorize","params":["k:abc.worker1","x"]}"#);
    assert_eq!(asic.line(), r#"{"result":[],"error":null,"id":1}"#);
    asic.send(r#"{"id":2,"method":"mining.subscribe","params":["fake-asic",null]}"#);
    let subscribed = asic.json();
    let result = subscribed.get("result").and_then(Json::as_array).expect("a result");
    assert_eq!(result[0], Json::Null);
    assert_eq!(result[2], Json::Number("6".to_owned()));
    let nonce1 = u64::from_str_radix(result[1].as_str().expect("nonce1"), 16).expect("hex");
    assert!(nonce1 < 1 << 16);
    let target = hex_target(&asic.json());
    assert_eq!(target, pactbox_chainweb_miner::target::hex_be(&level_target(42)));

    let (tx, rx) = mpsc::channel();
    let worker = stratum.clone();
    std::thread::spawn(move || {
      let _ = tx.send(worker.solve(&job(easy()), &Stop::new()));
    });
    let (id, work) = asic.job();
    let nonce2 = share(&work, nonce1, |w| w.meets(&easy()));
    let mut solved = work.clone();
    solved.set_nonce(compose_nonce(nonce1, nonce2));
    let submit = format!(r#"{{"id":3,"method":"mining.submit","params":["k:abc.worker1","{id}","{nonce2:x}"]}}"#);
    asic.send(&submit);
    assert_eq!(
      hex_target(&asic.answer()),
      pactbox_chainweb_miner::target::hex_be(&easy())
    );
    assert_eq!(asic.answer().encode(), r#"{"error":null,"id":3,"result":true}"#);
    let returned = rx
      .recv_timeout(Duration::from_secs(30))
      .expect("the worker")
      .expect("no failure");
    assert_eq!(returned.expect("solved").as_bytes(), solved.as_bytes());

    asic.send(&submit.replace("\"id\":3", "\"id\":4"));
    loop {
      let line = asic.line();
      if line.contains("\"id\":4") {
        assert_eq!(line, r#"{"result":false,"error":null,"id":4}"#);
        break;
      }
    }

    let (tx, rx) = mpsc::channel();
    let worker = stratum.clone();
    let stop = Stop::new();
    let stopper = stop.clone();
    std::thread::spawn(move || {
      let _ = tx.send(worker.solve(&job(level_target(200)), &stopper));
    });
    let (id, work) = loop {
      let line = asic.json();
      if line.get("method").and_then(Json::as_str) == Some("mining.notify") {
        let params = line.get("params").and_then(Json::as_array).expect("params");
        let work = decode_base16(params[1].as_str().expect("work").as_bytes()).expect("hex");
        break (
          params[0].as_str().expect("id").to_owned(),
          Work::new(work).expect("work"),
        );
      }
    };
    let bad = share(&work, nonce1, |w| !w.meets(&easy()));
    asic.send(&format!(
      r#"{{"id":5,"method":"mining.submit","params":["k:abc","{id}","{bad:x}"]}}"#
    ));
    loop {
      let line = asic.line();
      if line.contains("\"id\":5") {
        assert_eq!(line, r#"{"result":null,"error":[31,"invalid nonce",null],"id":5}"#);
        break;
      }
    }
    stop.raise();
    let unsolved = rx
      .recv_timeout(Duration::from_secs(30))
      .expect("the worker")
      .expect("no failure");
    assert!(unsolved.is_none());

    asic.send(r#"{"id":6,"method":"mining.extranonce.subscribe","params":[]}"#);
    loop {
      let line = asic.line();
      if line.starts_with('[') {
        assert!(
          line.starts_with(r#"[-32600,"Invalid Request","Unrecognized message: unknown message type"#),
          "{line}"
        );
        break;
      }
    }
  }
}
