//! Chainweb's `/local`: a command run as the first of a new block over a
//! chain's state, keeping nothing, with or without the metadata checks
//! and gas purchase of a preflight. The checks that need no chain come
//! first ([`LocalCommand::check`]); the caller then opens a scope over the
//! state of the block the command reads from, sets its SPV support, and
//! runs it there ([`LocalCommand::run`]).

use std::fmt;

use kda_pact_api::{
  Command, CommandResult, ErrorInfo, LocalOptions, OnChainError, PactResult, PactRpc, Payload, SigSchemes,
};
use kda_pact_crypto::PactHash;
use kda_pact_syntax::{Entry, Parse, parse};

use crate::exec::{BlockEnv, ExecSettings, Submitted, apply_command, apply_local_command, public_data};
use crate::miner::Miner;
use crate::state::PactState;
use crate::validate::{allowed_schemes, decodable, preflight, signatures};

/// What `/local` answers.
#[derive(Clone, Debug)]
pub enum LocalResult {
  /// The result without preflight.
  Legacy(CommandResult),
  /// The result of a preflight, with its warnings (Pact 5 has none).
  Preflight(CommandResult),
  /// Why the command fails the metadata checks.
  MetadataFailure(Vec<String>),
  /// The call ran out of the node's `/local` time limit.
  Timeout,
}

/// A command `/local` cannot validate, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid(pub String);

/// `/local`'s text for it.
impl fmt::Display for Invalid {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "Validation failed: {}", self.0)
  }
}

impl std::error::Error for Invalid {}

/// Why `/local` answers without running the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalRefusal {
  Invalid(Invalid),
  /// The metadata checks the command fails, answered as
  /// [`LocalResult::MetadataFailure`].
  Metadata(Vec<String>),
}

/// A command `/local` has checked and will run.
pub struct LocalCommand<'a> {
  command: &'a Command,
  payload: Payload,
  code: Option<Parse>,
  options: LocalOptions,
}

impl<'a> LocalCommand<'a> {
  /// The checks that need no chain: the payload decodes and, unless
  /// signatures are skipped, its hash and signatures hold. Code that does
  /// not parse is not refused here: it fails when it runs, as without
  /// preflight.
  ///
  /// # Errors
  ///
  /// A command that cannot be validated, or one whose hash or signatures
  /// do not hold.
  ///
  /// `schemes` is how the chain reads commands
  /// ([`crate::validate::sig_schemes`]); whether the block allows a
  /// signer's scheme is checked when it runs.
  pub fn check(command: &'a Command, options: LocalOptions, schemes: SigSchemes) -> Result<Self, LocalRefusal> {
    let computed = PactHash::of(command.cmd.as_bytes());
    if options.skip_signatures && computed != command.hash {
      return Err(LocalRefusal::Invalid(Invalid(format!(
        "Hash Mismatch, received {} but our hashing resulted in {computed}",
        command.hash
      ))));
    }
    let payload =
      Payload::from_json_with(&command.cmd, schemes).map_err(|e| LocalRefusal::Invalid(Invalid(e.to_string())))?;
    let code = match &payload.rpc {
      PactRpc::Exec(e) => Some(parse(&e.code, Entry::Program)),
      PactRpc::Continuation(_) => None,
    };
    let local = Self {
      command,
      payload,
      code,
      options,
    };
    if !options.skip_signatures && !local.unparsable() {
      if computed != command.hash {
        return Err(LocalRefusal::Metadata(vec![
          "The hash of the payload was invalid.".to_owned(),
        ]));
      }
      if let Err(e) = signatures(command, &local.payload, schemes, decodable(schemes)) {
        return Err(LocalRefusal::Metadata(vec![e]));
      }
    }
    Ok(local)
  }

  #[must_use]
  pub fn options(&self) -> LocalOptions {
    self.options
  }

  fn unparsable(&self) -> bool {
    self.code.as_ref().is_some_and(|p| p.consensus_error().is_some())
  }

  /// Runs the command in `block` on `state`, which the caller has opened
  /// as of the block's parent, with the SPV support of a block built on
  /// it, and discards afterwards. With preflight, the metadata checks a
  /// block makes come first, against `block_gas_limit`.
  #[must_use]
  pub fn run(
    self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    settings: &ExecSettings,
    miner: &Miner,
    block_gas_limit: u64,
  ) -> LocalResult {
    let unparsable = self.unparsable();
    let preflight_checks = self.options.preflight && !unparsable;
    if preflight_checks {
      let failures = preflight(
        self.command,
        &self.payload,
        block,
        block_gas_limit,
        !self.options.skip_signatures,
      );
      if !failures.is_empty() {
        return LocalResult::MetadataFailure(failures);
      }
    } else if !self.options.skip_signatures
      && !unparsable
      && let Err(e) = allowed_schemes(&self.payload, block.signature_schemes())
    {
      return LocalResult::MetadataFailure(vec![e]);
    }
    let sub = Submitted {
      code: self.code.as_ref(),
      ..Submitted::new(self.command, self.payload)
    };
    if !preflight_checks {
      return LocalResult::Legacy(apply_local_command(state.machine(), block, settings, &sub));
    }
    let meta = &sub.payload.meta;
    let data = public_data(
      &block.chain_data(&meta.sender, meta.gas_limit, meta.gas_price.clone()),
      &sub.payload,
    );
    // Chainweb runs the purchase, payload and redemption as transactions of
    // a block it then discards, so the payload sees the purchase.
    let result = match apply_command(state.machine(), block, settings, miner, &sub) {
      Ok(mut result) => {
        result.meta_data = Some(data);
        result
      },
      Err(e) => CommandResult {
        req_key: sub.req_key.into(),
        tx_id: None,
        result: PactResult::Failure(OnChainError {
          error_type: "EvalError".to_owned(),
          message: e.to_string().chars().take(256).collect(),
          info: ErrorInfo { origin: None, line: 0 },
        }),
        gas: sub.payload.meta.gas_limit,
        logs: None,
        continuation: None,
        meta_data: None,
        events: Vec::new(),
      },
    };
    LocalResult::Preflight(result)
  }
}
