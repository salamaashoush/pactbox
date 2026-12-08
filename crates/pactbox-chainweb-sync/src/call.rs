//! One request to a node as a state machine without I/O: [`Call`] paces
//! the request with a [`Pacer`], sends it again while the node refuses it
//! for its rate, and ends with the body of the answer. The host does the
//! I/O and keeps the time: ureq and `thread::sleep` in `NodeApi`, `fetch`
//! and `setTimeout` in a browser.

use std::fmt;
use std::time::Duration;

use pactbox_chainweb_payload::PayloadHash;

use crate::pacer::{Observed, Pacer};

/// How many times a refused request is sent again before giving up.
const ATTEMPTS: u32 = 8;

#[derive(Debug)]
pub enum RestError {
  Http(String),
  /// A response other than success or a refusal for rate.
  Status {
    url: String,
    status: u16,
    body: String,
  },
  /// Still refused after every attempt.
  Throttled(String),
  /// A response that is not what the endpoint returns.
  Malformed {
    url: String,
    what: String,
  },
  /// A payload the node did not return.
  MissingPayload(PayloadHash),
}

impl fmt::Display for RestError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Http(e) => write!(f, "{e}"),
      Self::Status { url, status, body } => write!(f, "{url}: {status} {body}"),
      Self::Throttled(url) => write!(f, "{url}: still throttled after {ATTEMPTS} attempts"),
      Self::Malformed { url, what } => write!(f, "{url}: {what}"),
      Self::MissingPayload(h) => write!(f, "the node did not return payload {h}"),
    }
  }
}

impl std::error::Error for RestError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
  Get,
  Post,
  Put,
}

/// What a node's API has been sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requests {
  pub sent: u64,
  /// Refused for their rate, then sent again.
  pub refused: u64,
}

/// What the host does next for a [`Call`].
#[derive(Debug)]
pub enum Step {
  /// Wait this many milliseconds, then ask again.
  Wait(u64),
  /// Send this request, then feed the answer to [`Call::answer`] or the
  /// failure to send it to [`Call::fail`].
  Fetch(Fetch),
  Done(Result<String, RestError>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
  pub method: Method,
  pub url: String,
  /// Always present for `POST` and `PUT`, empty when the call has none.
  pub body: Option<String>,
}

impl Fetch {
  #[must_use]
  pub fn headers(&self) -> &'static [(&'static str, &'static str)] {
    const JSON: &str = "application/json";
    match self.method {
      Method::Get => &[("accept", JSON)],
      Method::Post | Method::Put => &[("accept", JSON), ("content-type", JSON)],
    }
  }
}

#[derive(Debug)]
enum State {
  Pace,
  /// Waited out the pacer's delay: the request goes out on the next step
  /// without asking the pacer again.
  Paced,
  Sent,
  Done(Result<String, RestError>),
  Spent,
}

#[derive(Debug)]
pub struct Call {
  method: Method,
  url: String,
  body: Option<String>,
  attempts: u32,
  requests: Requests,
  state: State,
}

impl Call {
  #[must_use]
  pub fn new(method: Method, url: String, body: Option<String>) -> Self {
    let body = match method {
      Method::Get => None,
      Method::Post | Method::Put => Some(body.unwrap_or_default()),
    };
    Self {
      method,
      url,
      body,
      attempts: 0,
      requests: Requests::default(),
      state: State::Pace,
    }
  }

  #[must_use]
  pub fn requests(&self) -> Requests {
    self.requests
  }

  /// The next step at `now_ms` on the host's monotonic clock, which
  /// `pacer` shares with every other call to the node.
  pub fn next(&mut self, pacer: &mut Pacer, now_ms: u64) -> Step {
    match std::mem::replace(&mut self.state, State::Spent) {
      State::Pace => {
        let wait = pacer.delay(now_ms);
        if wait.is_zero() {
          self.send(pacer, now_ms)
        } else {
          self.state = State::Paced;
          Step::Wait(ceil_ms(wait))
        }
      },
      State::Paced => self.send(pacer, now_ms),
      State::Done(result) => Step::Done(result),
      State::Sent => Step::Done(Err(RestError::Http(format!(
        "{}: next step asked for before the answer",
        self.url
      )))),
      State::Spent => Step::Done(Err(RestError::Http(format!("{}: the call is over", self.url)))),
    }
  }

  fn send(&mut self, pacer: &mut Pacer, now_ms: u64) -> Step {
    pacer.sent(now_ms);
    self.requests.sent += 1;
    self.attempts += 1;
    self.state = State::Sent;
    Step::Fetch(Fetch {
      method: self.method,
      url: self.url.clone(),
      body: self.body.clone(),
    })
  }

  /// Feeds the answer to the request last fetched, received at `now_ms`
  /// on the monotonic clock and `unix_s` on the wall clock (for a rate
  /// limit's reset given as a time). `header` looks a header up by its
  /// lower-case name; `body` is the body or the failure to read it, which
  /// matters only when the node did not refuse the request.
  pub fn answer(
    &mut self,
    pacer: &mut Pacer,
    now_ms: u64,
    unix_s: u64,
    status: u16,
    header: impl Fn(&str) -> Option<String>,
    body: Result<String, String>,
  ) {
    if !matches!(self.state, State::Sent) {
      return;
    }
    let observed = Observed::read(status, header, unix_s);
    pacer.observe(now_ms, observed);
    if observed.refused {
      self.requests.refused += 1;
      self.state = if self.attempts < ATTEMPTS {
        State::Pace
      } else {
        State::Done(Err(RestError::Throttled(self.url.clone())))
      };
      return;
    }
    self.state = State::Done(match body {
      Err(e) => Err(RestError::Http(format!("{}: {e}", self.url))),
      Ok(text) if !(200..300).contains(&status) => Err(RestError::Status {
        url: self.url.clone(),
        status,
        body: text,
      }),
      Ok(text) => Ok(text),
    });
  }

  /// Feeds the failure to send the request last fetched.
  pub fn fail(&mut self, error: impl fmt::Display) {
    if matches!(self.state, State::Sent) {
      self.state = State::Done(Err(RestError::Http(format!("{}: {error}", self.url))));
    }
  }
}

fn ceil_ms(wait: Duration) -> u64 {
  u64::try_from(wait.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
  use super::*;

  const URL: &str = "https://node.example.com/chainweb/0.0/testnet04/chain/0/pact/api/v1/send";

  fn headers(pairs: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    let pairs = pairs.to_vec();
    move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned())
  }

  fn fetch(call: &mut Call, pacer: &mut Pacer, now_ms: u64) -> Fetch {
    match call.next(pacer, now_ms) {
      Step::Fetch(f) => f,
      other => panic!("expected a fetch, got {other:?}"),
    }
  }

  fn done(call: &mut Call, pacer: &mut Pacer) -> Result<String, RestError> {
    match call.next(pacer, 0) {
      Step::Done(result) => result,
      other => panic!("expected the end, got {other:?}"),
    }
  }

  #[test]
  fn a_refusal_with_retry_after_waits_then_sends_again() {
    let mut pacer = Pacer::new();
    let mut call = Call::new(Method::Post, URL.to_owned(), Some("{}".to_owned()));
    let sent = fetch(&mut call, &mut pacer, 1_000);
    assert_eq!(
      sent,
      Fetch {
        method: Method::Post,
        url: URL.to_owned(),
        body: Some("{}".to_owned()),
      }
    );
    assert_eq!(
      sent.headers(),
      [("accept", "application/json"), ("content-type", "application/json")]
    );
    call.answer(
      &mut pacer,
      1_010,
      0,
      429,
      headers(&[("retry-after", "3")]),
      Err("unread".to_owned()),
    );
    assert!(matches!(call.next(&mut pacer, 1_010), Step::Wait(3_000)));
    assert_eq!(fetch(&mut call, &mut pacer, 4_010), sent);
    call.answer(&mut pacer, 4_020, 0, 200, headers(&[]), Ok("[\"key\"]".to_owned()));
    assert_eq!(done(&mut call, &mut pacer).expect("answered"), "[\"key\"]");
    assert_eq!(call.requests(), Requests { sent: 2, refused: 1 });
    assert!(matches!(done(&mut call, &mut pacer), Err(RestError::Http(_))));
  }

  #[test]
  fn rate_headers_pace_the_next_call() {
    let mut pacer = Pacer::new();
    let mut first = Call::new(Method::Get, URL.to_owned(), Some("ignored".to_owned()));
    let sent = fetch(&mut first, &mut pacer, 0);
    assert_eq!(sent.body, None);
    assert_eq!(sent.headers(), [("accept", "application/json")]);
    let reset = headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1700000005")]);
    first.answer(&mut pacer, 0, 1_700_000_000, 200, reset, Ok(String::new()));
    assert_eq!(done(&mut first, &mut pacer).expect("answered"), "");

    let mut second = Call::new(Method::Put, URL.to_owned(), None);
    assert!(matches!(second.next(&mut pacer, 1_000), Step::Wait(4_000)));
    assert_eq!(fetch(&mut second, &mut pacer, 5_000).body, Some(String::new()));
  }

  #[test]
  fn a_status_other_than_success_ends_the_call() {
    let mut pacer = Pacer::new();
    let mut call = Call::new(Method::Post, URL.to_owned(), None);
    fetch(&mut call, &mut pacer, 0);
    call.answer(&mut pacer, 0, 0, 400, headers(&[]), Ok("Validation failed".to_owned()));
    match done(&mut call, &mut pacer) {
      Err(RestError::Status { url, status, body }) => {
        assert_eq!((url.as_str(), status, body.as_str()), (URL, 400, "Validation failed"));
      },
      other => panic!("expected a status, got {other:?}"),
    }
  }

  #[test]
  fn transport_failures_end_the_call() {
    let mut pacer = Pacer::new();
    let mut call = Call::new(Method::Post, URL.to_owned(), None);
    fetch(&mut call, &mut pacer, 0);
    call.fail("connection refused");
    assert_eq!(
      done(&mut call, &mut pacer).map_err(|e| e.to_string()),
      Err(format!("{URL}: connection refused"))
    );

    let mut call = Call::new(Method::Post, URL.to_owned(), None);
    fetch(&mut call, &mut pacer, 0);
    call.answer(&mut pacer, 0, 0, 200, headers(&[]), Err("body cut short".to_owned()));
    assert_eq!(
      done(&mut call, &mut pacer).map_err(|e| e.to_string()),
      Err(format!("{URL}: body cut short"))
    );
  }

  #[test]
  fn refused_on_every_attempt_is_throttled() {
    let mut pacer = Pacer::new();
    let mut call = Call::new(Method::Post, URL.to_owned(), None);
    let mut now = 0;
    let result = loop {
      match call.next(&mut pacer, now) {
        Step::Wait(ms) => now += ms,
        Step::Fetch(_) => call.answer(&mut pacer, now, 0, 429, headers(&[]), Ok(String::new())),
        Step::Done(result) => break result,
      }
    };
    assert!(matches!(result, Err(RestError::Throttled(url)) if url == URL));
    assert_eq!(
      call.requests(),
      Requests {
        sent: u64::from(ATTEMPTS),
        refused: u64::from(ATTEMPTS),
      }
    );
    // Without Retry-After the wait doubles from the throttle period.
    assert_eq!(now, 1_000 + 2_000 + 4_000 + 8_000 + 16_000 + 32_000 + 64_000);
  }
}
