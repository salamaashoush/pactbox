//! Driving a flow natively: requests through `NodeApi`, waits by sleeping,
//! signatures from the host's callback.

use std::time::{Duration, SystemTime};

use pactbox_api::SigData;
use pactbox_chainweb_sync::NodeApi;

use crate::flow::{AccountError, Answer, Flow, Need, Outcome, Step};

fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(SystemTime::UNIX_EPOCH)
    .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Runs `flow` against `api` to its outcome; `sign` gives the host's
/// signatures for a command.
///
/// # Errors
///
/// The flow's own failure, or a signature the host could not give.
pub fn drive(
  flow: &mut dyn Flow,
  api: &mut NodeApi,
  sign: &mut dyn FnMut(&SigData) -> Result<SigData, String>,
) -> Result<Outcome, AccountError> {
  loop {
    match flow.next(now_ms())? {
      Step::Done(outcome) => return Ok(outcome),
      Step::Need(Need::Wait(ms)) => std::thread::sleep(Duration::from_millis(ms)),
      Step::Need(Need::Sign(data)) => {
        let signed = sign(&data).map_err(AccountError::Signature)?;
        flow.answer(Ok(Answer::Signed(signed)));
      },
      Step::Need(need) => {
        let answer = match need.request() {
          Some((method, route, body)) => api
            .call(method, &route.path(), body.as_deref())
            .map_err(|e| e.to_string())
            .and_then(|text| need.read(&text).map_err(|e| e.to_string())),
          None => Err("nothing to ask a node".to_owned()),
        };
        flow.answer(answer);
      },
    }
  }
}
