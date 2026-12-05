//! SIGINT and SIGTERM while the CLI runs inside a host process.
//!
//! Node, which runs the CLI on its main thread for
//! `@pact-toolbox/toolchain`'s `pact` bin, answers both signals with a
//! one-shot handler that restores the terminal and re-raises the signal,
//! expecting `SA_RESETHAND` to have put the default action back. The CLI's
//! servers stop on these signals through Tokio, whose handler keeps the
//! previous one and calls it first. Node's re-raise then lands in Tokio's
//! handler again, which calls Node's again: the main thread spins in signal
//! handlers at full CPU, never returns to `pact dev`'s watcher, and every
//! further SIGTERM joins the loop.
//!
//! macOS does not report `SA_RESETHAND` back, so a one-shot handler cannot
//! be told apart from any other. None of them can do their work while the
//! CLI holds the thread anyway, so for the length of a CLI call every
//! handler gives way to the default action, which a chaining handler skips,
//! and comes back after.

#![expect(
  unsafe_code,
  reason = "reading and setting a signal's action is a libc call with no safe wrapper"
)]

use std::mem::MaybeUninit;
use std::ptr;

pub(crate) struct Lent(Vec<(libc::c_int, libc::sigaction)>);

pub(crate) fn lend() -> Lent {
  let mut lent = Vec::new();
  for signal in [libc::SIGINT, libc::SIGTERM] {
    let mut old = MaybeUninit::<libc::sigaction>::zeroed();
    if unsafe { libc::sigaction(signal, ptr::null(), old.as_mut_ptr()) } != 0 {
      continue;
    }
    let old = unsafe { old.assume_init() };
    if old.sa_sigaction == libc::SIG_DFL || old.sa_sigaction == libc::SIG_IGN {
      continue;
    }
    let mut default: libc::sigaction = unsafe { MaybeUninit::zeroed().assume_init() };
    default.sa_sigaction = libc::SIG_DFL;
    if unsafe { libc::sigaction(signal, &raw const default, ptr::null_mut()) } == 0 {
      lent.push((signal, old));
    }
  }
  Lent(lent)
}

impl Drop for Lent {
  fn drop(&mut self) {
    for (signal, old) in &self.0 {
      unsafe { libc::sigaction(*signal, old, ptr::null_mut()) };
    }
  }
}
