//! Chainweb's time limits on running Pact: a command of a block being
//! built (`psTxTimeLimit`) and a `/local` call (`localTimeout`). A thread
//! beside the caller raises the VM's interrupt when an armed deadline
//! passes, which stops Pact at its next gas charge. What finishes after
//! its deadline ran out of time as well, since Chainweb's timeouts stop an
//! action wherever it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::state::PactState;

/// A time limit's clock, run beside the Pact it limits.
pub(crate) struct Timer<'a> {
  arm: mpsc::Sender<Option<Instant>>,
  interrupt: &'a AtomicBool,
  limit: Duration,
}

impl Timer<'_> {
  /// Starts the clock now.
  pub(crate) fn start(&self) -> Instant {
    let started = Instant::now();
    self.start_at(started);
    started
  }

  fn start_at(&self, started: Instant) {
    self.interrupt.store(false, Ordering::Relaxed);
    let _ = self.arm.send(Some(started + self.limit));
  }

  /// Stops the clock; whether what ran since `started` ran out of time. A
  /// command that finished after the limit ran out of time too, as
  /// Chainweb's `newTimeout` counts it.
  pub(crate) fn stop(&self, started: Instant) -> bool {
    let _ = self.arm.send(None);
    self.interrupt.load(Ordering::Relaxed) || started.elapsed() > self.limit
  }
}

/// Runs `f` with `state`'s VM interrupt under a clock of `limit`, armed
/// and stopped by `f` through the [`Timer`].
pub(crate) fn timed<T>(state: &mut PactState, limit: Duration, f: impl FnOnce(&mut PactState, &Timer<'_>) -> T) -> T {
  let (arm, armed) = mpsc::channel();
  let interrupt = Arc::new(AtomicBool::new(false));
  std::thread::scope(|s| {
    let raised = Arc::clone(&interrupt);
    s.spawn(move || watch(&armed, &raised));
    state.machine().set_interrupt(Some(Arc::clone(&interrupt)));
    let timer = Timer {
      arm,
      interrupt: &interrupt,
      limit,
    };
    let r = f(state, &timer);
    state.machine().set_interrupt(None);
    r
  })
}

/// Runs `f` on `state` until `limit` has passed since `started`; `None`
/// when it ran out of time.
pub fn within<T>(
  state: &mut PactState,
  started: Instant,
  limit: Duration,
  f: impl FnOnce(&mut PactState) -> T,
) -> Option<T> {
  timed(state, limit, |state, timer| {
    timer.start_at(started);
    let r = f(state);
    (!timer.stop(started)).then_some(r)
  })
}

/// Raises `interrupt` when an armed deadline passes, until the clock's
/// owner hangs up.
fn watch(armed: &mpsc::Receiver<Option<Instant>>, interrupt: &AtomicBool) {
  let mut deadline: Option<Instant> = None;
  loop {
    let next = match deadline {
      Some(d) => armed.recv_timeout(d.saturating_duration_since(Instant::now())),
      None => armed.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match next {
      Ok(d) => deadline = d,
      Err(RecvTimeoutError::Timeout) => {
        interrupt.store(true, Ordering::Relaxed);
        deadline = None;
      },
      Err(RecvTimeoutError::Disconnected) => return,
    }
  }
}
