//! Consensus validation of block headers, as Chainweb's
//! `validateBlockHeaderM` decides it: a header against its parent, the
//! parents of its adjacent chains and the version both name, with the same
//! failure kinds in the same order.
//!
//! The rules split three ways. Intrinsic ones need only the header and a
//! clock (hash, proof of work, genesis target, creation time against the
//! clock, the adjacent chains its graph requires, fork votes reset at a
//! fork epoch, the fork number known). Chain rules need the parent
//! (height, version, weight, chain, fork votes and number). Web rules need
//! the adjacent parents too (epoch start, target, creation time, the
//! adjacent parents' chains and versions, the fork vote count).
//!
//! Versions are resolved from the codes headers carry, as Chainweb resolves
//! them from its registry, so a header claiming another network's code is
//! judged by that network's rules.

use std::fmt;

use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, HashTarget, VOTE_STEP};

use crate::difficulty::{self, ArithmeticError};
use crate::genesis::genesis_parent_hash;
use crate::header::{BlockHash, BlockHeader, HeaderFields, fork_state};

/// Chainweb's `ValidationFailureType`: the ways a header can be invalid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Failure {
  MissingParent,
  MissingAdjacentParent,
  CreatedBeforeParent,
  VersionMismatch,
  ChainMismatch,
  AdjacentChainMismatch,
  AdjacentParentChainMismatch,
  IncorrectHash,
  IncorrectPow,
  IncorrectHeight,
  IncorrectWeight,
  IncorrectTarget,
  IncorrectEpoch,
  /// Never reported: Chainweb's check reads `isGenesis ==> (hasGenesisParent
  /// && hasGenesisParent) ==> isGenesis` by operator precedence, which
  /// always holds.
  IncorrectGenesisParent,
  IncorrectGenesisTarget,
  BlockInTheFuture,
  /// Reported by payload validation, not here.
  IncorrectPayloadHash,
  /// Reported by payload validation, not here.
  MissingPayload,
  /// Never reported: Chainweb no longer checks feature flags, which became
  /// the fork state.
  InvalidFeatureFlags,
  /// Never reported here: braiding is enforced when a header extends a cut.
  InvalidBraiding,
  InvalidAdjacentVersion,
  IncorrectForkNumber,
  UnknownForkNumber,
  InvalidForkVotes,
}

impl Failure {
  /// The constructor's name in Chainweb.
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::MissingParent => "MissingParent",
      Self::MissingAdjacentParent => "MissingAdjacentParent",
      Self::CreatedBeforeParent => "CreatedBeforeParent",
      Self::VersionMismatch => "VersionMismatch",
      Self::ChainMismatch => "ChainMismatch",
      Self::AdjacentChainMismatch => "AdjacentChainMismatch",
      Self::AdjacentParentChainMismatch => "AdjacentParentChainMismatch",
      Self::IncorrectHash => "IncorrectHash",
      Self::IncorrectPow => "IncorrectPow",
      Self::IncorrectHeight => "IncorrectHeight",
      Self::IncorrectWeight => "IncorrectWeight",
      Self::IncorrectTarget => "IncorrectTarget",
      Self::IncorrectEpoch => "IncorrectEpoch",
      Self::IncorrectGenesisParent => "IncorrectGenesisParent",
      Self::IncorrectGenesisTarget => "IncorrectGenesisTarget",
      Self::BlockInTheFuture => "BlockInTheFuture",
      Self::IncorrectPayloadHash => "IncorrectPayloadHash",
      Self::MissingPayload => "MissingPayload",
      Self::InvalidFeatureFlags => "InvalidFeatureFlags",
      Self::InvalidBraiding => "InvalidBraiding",
      Self::InvalidAdjacentVersion => "InvalidAdjacentVersion",
      Self::IncorrectForkNumber => "IncorrectForkNumber",
      Self::UnknownForkNumber => "UnknownForkNumber",
      Self::InvalidForkVotes => "InvalidForkVotes",
    }
  }

  /// Chainweb's description of the failure.
  #[must_use]
  pub fn description(self) -> &'static str {
    match self {
      Self::MissingParent => "Parent isn't in the database",
      Self::MissingAdjacentParent => "Adjacent parent isn't in the database",
      Self::CreatedBeforeParent => "Block claims to have been created before its parent",
      Self::VersionMismatch => "Block uses a version of chainweb different from its parent",
      Self::AdjacentChainMismatch => "Block uses the wrong set of adjacent chain ids",
      Self::ChainMismatch => "Block uses a chain id different from its parent",
      Self::AdjacentParentChainMismatch => "An adjacent parent hash references a block on the wrong chain",
      Self::IncorrectHash => "The hash of the block header does not match the one given",
      Self::IncorrectPow => "The POW hash does not match the POW target of the block",
      Self::IncorrectEpoch => "The epoch start time of the block is incorrect",
      Self::IncorrectHeight => "The given height is not one more than the parent height",
      Self::IncorrectWeight => "The given weight is not the sum of the difficulty target and the parent's weight",
      Self::IncorrectTarget => "The given target for the block is incorrect for its history",
      Self::IncorrectGenesisParent => {
        "The block is a genesis block, but doesn't have its parent set to the genesis parent hash"
      },
      Self::IncorrectGenesisTarget => "The block is a genesis block, but doesn't have the correct difficulty target",
      Self::BlockInTheFuture => "The creation time of the block is in the future",
      Self::IncorrectPayloadHash => {
        "The payload hash does not match the payload hash that results from payload validation"
      },
      Self::MissingPayload => "The payload of the block is missing",
      Self::InvalidFeatureFlags => "The block has an invalid feature flag value",
      Self::InvalidBraiding => "The block is not braided correctly into the chainweb",
      Self::InvalidAdjacentVersion => {
        "An adjacent parent has a chainweb version that does not match the version of the validated header"
      },
      Self::IncorrectForkNumber => "The block has an incorrect fork number",
      Self::InvalidForkVotes => "The block has an invalid fork vote count",
      Self::UnknownForkNumber => "The block has an unknown fork number; the node may be outdated",
    }
  }

  /// A failure no context can cure: the header is to be discarded and its
  /// sender distrusted.
  #[must_use]
  pub fn is_definite(self) -> bool {
    matches!(
      self,
      Self::CreatedBeforeParent
        | Self::VersionMismatch
        | Self::ChainMismatch
        | Self::IncorrectHash
        | Self::IncorrectPow
        | Self::IncorrectHeight
        | Self::IncorrectWeight
        | Self::IncorrectTarget
        | Self::IncorrectEpoch
        | Self::IncorrectGenesisParent
        | Self::IncorrectGenesisTarget
        | Self::IncorrectPayloadHash
        | Self::IncorrectForkNumber
        | Self::UnknownForkNumber
        | Self::InvalidForkVotes
    )
  }

  /// A failure that depends on what the node has and when it looks: the
  /// header may validate later.
  #[must_use]
  pub fn is_ephemeral(self) -> bool {
    matches!(
      self,
      Self::MissingParent | Self::MissingAdjacentParent | Self::MissingPayload | Self::BlockInTheFuture
    )
  }
}

impl fmt::Display for Failure {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.description())
  }
}

/// Why a header was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
  /// The failures Chainweb's validation reports, in its order; a kind can
  /// appear more than once, as Chainweb checks fork votes three ways.
  Invalid(Vec<Failure>),
  /// A version code no registered network has, which Chainweb's registry
  /// refuses with an error.
  UnknownVersion(u32),
  /// A chain the header's version does not have.
  UnknownChain { version: u32, chain: ChainId },
  /// A division Chainweb's arithmetic cannot do, raised before any failure
  /// was found.
  Arithmetic(ArithmeticError),
}

impl fmt::Display for ValidationError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Invalid(failures) => {
        f.write_str("Validation failure. Description: ")?;
        for failure in failures {
          writeln!(f, "{failure}")?;
        }
        Ok(())
      },
      Self::UnknownVersion(code) => write!(f, "version not registered with code {code}"),
      Self::UnknownChain { version, chain } => write!(f, "chain {chain} is not in version {version}"),
      Self::Arithmetic(e) => write!(f, "{e:?}"),
    }
  }
}

impl std::error::Error for ValidationError {}

/// The networks whose headers a node can judge, by code.
#[derive(Clone, Debug)]
pub struct Versions(Vec<ChainwebVersion>);

impl Versions {
  #[must_use]
  pub fn new(versions: Vec<ChainwebVersion>) -> Self {
    Self(versions)
  }

  /// `mainnet01`, `testnet04`, `testnet06`, `development`,
  /// `recap-development`, `evm-development` and `evm-testnet`.
  #[must_use]
  pub fn known() -> Self {
    Self(vec![
      ChainwebVersion::mainnet01(),
      ChainwebVersion::testnet04(),
      ChainwebVersion::testnet06(),
      ChainwebVersion::development(),
      ChainwebVersion::recap_development(),
      ChainwebVersion::evm_development(),
      ChainwebVersion::evm_testnet(),
    ])
  }

  #[must_use]
  pub fn get(&self, code: u32) -> Option<&ChainwebVersion> {
    self.0.iter().find(|v| v.code == code)
  }

  fn resolve(&self, code: u32) -> Result<&ChainwebVersion, ValidationError> {
    self.get(code).ok_or(ValidationError::UnknownVersion(code))
  }
}

/// The headers a node has validated, which a header's parents are looked
/// up in.
pub trait Headers {
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader>;

  /// The genesis header of `chain` on the version with `code`: an adjacent
  /// parent hash that is the genesis parent hash names it.
  fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader>;
}

/// A header with everything its validation looks at: the hash it claims,
/// its parent (itself for a genesis header) and the parent of each adjacent
/// chain it names.
#[derive(Clone, Debug)]
pub struct Step<'a> {
  pub header: &'a BlockHeader,
  pub claimed: BlockHash,
  pub parent: &'a BlockHeader,
  pub adjacents: Vec<AdjacentParent<'a>>,
}

/// The parent of an adjacent chain, filed under the chain the header names
/// it for, with the hash the node stores it under: the hash the header
/// names, or for a genesis parent hash, the genesis header's own.
#[derive(Clone, Copy, Debug)]
pub struct AdjacentParent<'a> {
  pub chain: ChainId,
  pub stored_as: BlockHash,
  pub header: &'a BlockHeader,
}

/// Validates a header received with the hash it `claimed`, looking its
/// parents up in `headers`, as of the clock `now` (microseconds since the
/// POSIX epoch).
///
/// # Errors
///
/// A missing parent or adjacent parent, the failures found, or a version,
/// chain or arithmetic error.
pub fn validate(
  versions: &Versions,
  now: i64,
  headers: &impl Headers,
  header: &BlockHeader,
  claimed: BlockHash,
) -> Result<(), ValidationError> {
  let step = resolve(versions, headers, header, claimed)?;
  validate_step(versions, now, &step)
}

/// The parents a header names, from `headers`: Chainweb's
/// `validateAllParentsExist`, which looks for the adjacent parents first.
///
/// # Errors
///
/// `MissingAdjacentParent` or `MissingParent`, or a version or chain the
/// header names that does not exist.
pub fn resolve<'a, H: Headers>(
  versions: &Versions,
  headers: &'a H,
  header: &'a BlockHeader,
  claimed: BlockHash,
) -> Result<Step<'a>, ValidationError> {
  let v = versions.resolve(header.version())?;
  let genesis = is_genesis(v, header)?;
  let mut adjacents = Vec::with_capacity(header.fields().adjacents.len());
  for &(chain, hash) in &header.fields().adjacents {
    let found = if hash == genesis_parent_hash(v.code, chain) {
      headers.genesis(v.code, chain).map(|g| (g.hash(), g))
    } else {
      headers.header(chain, &hash).map(|h| (hash, h))
    };
    let (stored_as, header) = found.ok_or_else(|| ValidationError::Invalid(vec![Failure::MissingAdjacentParent]))?;
    adjacents.push(AdjacentParent {
      chain,
      stored_as,
      header,
    });
  }
  let parent = if genesis {
    header
  } else {
    headers
      .header(header.chain(), &header.parent())
      .ok_or_else(|| ValidationError::Invalid(vec![Failure::MissingParent]))?
  };
  Ok(Step {
    header,
    claimed,
    parent,
    adjacents,
  })
}

/// Every rule, in Chainweb's order: intrinsic, then against the parent,
/// then against the adjacent parents.
///
/// # Errors
///
/// The failures found, or a version, chain or arithmetic error.
pub fn validate_step(versions: &Versions, now: i64, step: &Step<'_>) -> Result<(), ValidationError> {
  let mut found = Found::default();
  intrinsic(versions, now, step.header, step.claimed, &mut found)?;
  chain_rules(versions, step.header, step.parent, &mut found)?;
  web_rules(versions, step, &mut found)?;
  found.finish()
}

/// The rules that need only the header and the clock, which a node checks
/// before it fetches a header's parents.
///
/// # Errors
///
/// The failures found, or a version or chain error.
pub fn validate_intrinsic(
  versions: &Versions,
  now: i64,
  header: &BlockHeader,
  claimed: BlockHash,
) -> Result<(), ValidationError> {
  let mut found = Found::default();
  intrinsic(versions, now, header, claimed, &mut found)?;
  found.finish()
}

/// The rules against the parent alone.
///
/// # Errors
///
/// The failures found, or a version, chain or arithmetic error.
pub fn validate_chain_step(
  versions: &Versions,
  header: &BlockHeader,
  parent: &BlockHeader,
) -> Result<(), ValidationError> {
  let mut found = Found::default();
  chain_rules(versions, header, parent, &mut found)?;
  found.finish()
}

/// The failures found so far. Chainweb's list is lazy and is thrown once
/// its first element is known, so an arithmetic exception raised after a
/// failure leaves the header rejected with the failures before it.
#[derive(Default)]
struct Found(Vec<Failure>);

impl Found {
  fn check(&mut self, holds: bool, failure: Failure) {
    if !holds {
      self.0.push(failure);
    }
  }

  fn check_arith(&mut self, holds: Result<bool, ArithmeticError>, failure: Failure) -> Result<(), ValidationError> {
    match holds {
      Ok(holds) => {
        self.check(holds, failure);
        Ok(())
      },
      Err(e) if self.0.is_empty() => Err(ValidationError::Arithmetic(e)),
      Err(_) => Err(ValidationError::Invalid(std::mem::take(&mut self.0))),
    }
  }

  fn finish(self) -> Result<(), ValidationError> {
    if self.0.is_empty() {
      Ok(())
    } else {
      Err(ValidationError::Invalid(self.0))
    }
  }
}

fn is_genesis(v: &ChainwebVersion, header: &BlockHeader) -> Result<bool, ValidationError> {
  let height = genesis_height(v, header.chain())?;
  Ok(header.height() == height)
}

fn genesis_height(v: &ChainwebVersion, chain: ChainId) -> Result<u64, ValidationError> {
  v.genesis_height(chain)
    .ok_or(ValidationError::UnknownChain { version: v.code, chain })
}

/// Chainweb's `before` guard: the fork is not yet active at `height`.
fn before(v: &ChainwebVersion, fork: Fork, chain: ChainId, height: u64) -> bool {
  !v.forks.active(fork, chain, height, 0)
}

fn skips_fork_state(v: &ChainwebVersion, header: &BlockHeader) -> bool {
  before(v, Fork::SkipFeatureFlagValidation, header.chain(), header.height())
}

fn votes_reset(votes: u32) -> bool {
  votes == 0 || votes == VOTE_STEP
}

fn votes_step(votes: u32, parent: u32) -> bool {
  votes == parent || votes == parent.wrapping_add(VOTE_STEP)
}

/// The average of the counts of a header's parent and adjacent parents,
/// which Chainweb sums in 32 bits.
fn count_votes(parent: &BlockHeader, adjacents: &[&BlockHeader]) -> u32 {
  let n = u32::try_from(adjacents.len())
    .map_or(u32::MAX, |n| n.wrapping_add(1))
    .max(1);
  adjacents
    .iter()
    .fold(parent.fork_votes(), |sum, a| sum.wrapping_add(a.fork_votes()))
    / n
}

fn intrinsic(
  versions: &Versions,
  now: i64,
  b: &BlockHeader,
  claimed: BlockHash,
  found: &mut Found,
) -> Result<(), ValidationError> {
  let v = versions.resolve(b.version())?;
  let genesis = is_genesis(v, b)?;
  found.check(claimed == b.hash(), Failure::IncorrectHash);
  found.check(
    genesis || v.cheats.disable_pow || difficulty::meets_target(b.target(), &b.pow_hash(v)),
    Failure::IncorrectPow,
  );
  found.check(
    !genesis || v.genesis.target.get(b.chain()) == Some(b.target()),
    Failure::IncorrectGenesisTarget,
  );
  found.check(now >= b.creation_time(), Failure::BlockInTheFuture);
  let graph = v.graph_at(if genesis {
    b.height()
  } else {
    b.height().wrapping_sub(1)
  });
  let mut claimed_adjacents: Vec<ChainId> = b.fields().adjacents.iter().map(|(c, _)| *c).collect();
  claimed_adjacents.dedup();
  found.check(
    graph.contains(b.chain()) && claimed_adjacents == graph.adjacent(b.chain()),
    Failure::AdjacentChainMismatch,
  );
  let skip = skips_fork_state(v, b);
  found.check(
    skip || !v.is_fork_epoch_start(b.height()) || votes_reset(b.fork_votes()),
    Failure::InvalidForkVotes,
  );
  found.check(skip || b.fork_number() <= v.fork_number, Failure::UnknownForkNumber);
  Ok(())
}

fn chain_rules(
  versions: &Versions,
  b: &BlockHeader,
  p: &BlockHeader,
  found: &mut Found,
) -> Result<(), ValidationError> {
  let v = versions.resolve(b.version())?;
  let genesis = is_genesis(v, b)?;
  found.check(
    b.height()
      == if genesis {
        p.height()
      } else {
        p.height().wrapping_add(1)
      },
    Failure::IncorrectHeight,
  );
  found.check(p.version() == b.version(), Failure::VersionMismatch);
  let weight = if genesis {
    Ok(b.weight() == p.weight())
  } else {
    difficulty::difficulty(b.target()).map(|d| *b.weight() == difficulty::add_weight(&d, p.weight()))
  };
  found.check_arith(weight, Failure::IncorrectWeight)?;
  found.check(p.chain() == b.chain(), Failure::ChainMismatch);
  let skip = skips_fork_state(v, b);
  let votes = b.fork_votes();
  let vote_ok = if skip {
    true
  } else if v.is_fork_epoch_start(b.height()) {
    votes_reset(votes)
  } else if v.is_fork_vote_block(b.height()) {
    votes_step(votes, p.fork_votes())
  } else {
    true
  };
  found.check(vote_ok, Failure::InvalidForkVotes);
  let number_ok = skip
    || if v.is_fork_epoch_start(b.height()) && v.votes_decide(p.fork_votes()) {
      b.fork_number() == p.fork_number().wrapping_add(1)
    } else {
      b.fork_number() == p.fork_number()
    };
  found.check(number_ok, Failure::IncorrectForkNumber);
  Ok(())
}

fn web_rules(versions: &Versions, step: &Step<'_>, found: &mut Found) -> Result<(), ValidationError> {
  let (b, p) = (step.header, step.parent);
  let v = versions.resolve(b.version())?;
  let vp = versions.resolve(p.version())?;
  let genesis = is_genesis(v, b)?;
  let adjacents: Vec<&BlockHeader> = step.adjacents.iter().map(|a| a.header).collect();
  let old_da = before(v, Fork::OldDaGuard, b.chain(), b.height());

  let expected_start = epoch_start(vp, p, b.creation_time())?;
  let epoch_ok = b.epoch_start() <= b.creation_time()
    && (!old_da || p.epoch_start() <= b.epoch_start())
    && b.epoch_start() == expected_start;
  found.check(epoch_ok, Failure::IncorrectEpoch);

  let target = pow_target(vp, p, &adjacents, b.creation_time()).map(|t| t == *b.target());
  found.check_arith(target, Failure::IncorrectTarget)?;

  let created_ok = if genesis {
    b.creation_time() == p.creation_time()
  } else if old_da {
    b.creation_time() > p.creation_time()
  } else {
    b.creation_time() > p.creation_time() && adjacents.iter().all(|a| b.creation_time() > a.creation_time())
  };
  found.check(created_ok, Failure::CreatedBeforeParent);

  let mut named: Vec<(ChainId, BlockHash)> = b.fields().adjacents.clone();
  named.dedup();
  let mut given: Vec<(ChainId, BlockHash)> = step
    .adjacents
    .iter()
    .map(|a| {
      let hash = if genesis {
        genesis_parent_hash(v.code, a.chain)
      } else {
        a.stored_as
      };
      (a.chain, hash)
    })
    .collect();
  given.sort_unstable();
  given.dedup();
  let parents_ok = named == given && (genesis || step.adjacents.iter().all(|a| a.header.chain() == a.chain));
  found.check(parents_ok, Failure::AdjacentParentChainMismatch);

  found.check(
    adjacents.iter().all(|a| a.version() == b.version()),
    Failure::InvalidAdjacentVersion,
  );

  let votes = b.fork_votes();
  let count_ok = if skips_fork_state(v, b) {
    true
  } else if v.is_fork_epoch_start(b.height()) {
    votes_reset(votes)
  } else if v.is_fork_vote_block(b.height()) {
    votes_step(votes, p.fork_votes())
  } else {
    votes == count_votes(p, &adjacents)
  };
  found.check(count_ok, Failure::InvalidForkVotes);
  Ok(())
}

/// Whether the epoch of `parent` has lasted five times its expected
/// duration by `creation_time`, which before `slowEpoch` called for an
/// emergency adjustment. Chainweb computes this in 64-bit microseconds.
fn slow_epoch(v: &ChainwebVersion, parent: &BlockHeader, creation_time: i64) -> bool {
  let actual = creation_time.wrapping_sub(parent.epoch_start());
  let expected = v.block_delay.cast_signed().wrapping_mul(v.window.cast_signed());
  actual > expected.wrapping_mul(5)
}

/// The target of a block on `parent` created at `creation_time`:
/// Chainweb's `powTarget`. Within an epoch it is the parent's; the first
/// block of an epoch (and, before `slowEpoch`, a block after a slow epoch)
/// takes an adjusted one. Before `oldDAGuard` the parent's target is scaled
/// by the epoch's duration (`legacyAdjust`); after it, the targets of the
/// parent and the adjacent parents are each scaled by their own epoch and
/// averaged. Before `oldTargetGuard` the epoch is measured to the new
/// block's creation time, after it to the parent's.
///
/// # Errors
///
/// An adjustment Chainweb's arithmetic cannot do.
pub fn pow_target(
  v: &ChainwebVersion,
  parent: &BlockHeader,
  adjacents: &[&BlockHeader],
  creation_time: i64,
) -> Result<HashTarget, ArithmeticError> {
  let (chain, height) = (parent.chain(), parent.height());
  let emergency = before(v, Fork::SlowEpoch, chain, height) && slow_epoch(v, parent, creation_time);
  if !emergency && !v.is_last_in_epoch(height) {
    return Ok(*parent.target());
  }
  let window = v.effective_window(height);
  if before(v, Fork::OldDaGuard, chain, height.wrapping_add(1)) {
    let end = if before(v, Fork::OldTargetGuard, chain, height) {
      creation_time
    } else {
      parent.creation_time()
    };
    return difficulty::legacy_adjust(
      v.block_delay,
      window,
      end.wrapping_sub(parent.epoch_start()),
      parent.target(),
    );
  }
  let targets = std::iter::once(parent)
    .chain(adjacents.iter().copied())
    .map(|a| {
      difficulty::adjust(
        v.block_delay,
        window,
        a.creation_time().wrapping_sub(a.epoch_start()),
        a.target(),
      )
    })
    .collect::<Result<Vec<_>, _>>()?;
  Ok(difficulty::average(&targets))
}

/// The epoch start of a block on `parent` created at `creation_time`:
/// Chainweb's `epochStart`. A new epoch starts at the parent's creation
/// time (before `oldTargetGuard`, at the new block's), and so does the
/// second block of a chain a later graph added, whose genesis time is not
/// its real start, and on networks that fake it, the first epoch's second
/// block.
///
/// # Errors
///
/// A parent on a chain its version does not have.
pub fn epoch_start(v: &ChainwebVersion, parent: &BlockHeader, creation_time: i64) -> Result<i64, ValidationError> {
  let (chain, height) = (parent.chain(), parent.height());
  let genesis = genesis_height(v, chain)?;
  let first_epoch_faked = v.cheats.fake_first_epoch_start && height == 1;
  let first_on_new_chain = height > 1 && height == genesis.wrapping_add(1);
  Ok(if first_epoch_faked || first_on_new_chain {
    parent.creation_time()
  } else if v.is_last_in_epoch(height) {
    if before(v, Fork::OldTargetGuard, chain, height) {
      creation_time
    } else {
      parent.creation_time()
    }
  } else {
    parent.epoch_start()
  })
}

/// The fork state of a block on `parent`, voting for `target_fork`:
/// Chainweb's `newForkState`. A fork epoch starts with the votes reset (or
/// one vote) and the fork number raised if the last epoch's count decided
/// it; its casting blocks add a vote while the fork number is below the
/// target; its counting blocks average the counts of the parent and the
/// adjacent parents.
#[must_use]
pub fn next_fork_state(v: &ChainwebVersion, parent: &BlockHeader, adjacents: &[&BlockHeader], target_fork: u32) -> u64 {
  let height = parent.height().wrapping_add(1);
  let (number, votes) = (parent.fork_number(), parent.fork_votes());
  let vote = number < target_fork;
  if v.is_fork_epoch_start(height) {
    let number = if v.votes_decide(votes) {
      number.wrapping_add(1)
    } else {
      number
    };
    fork_state(number, if vote { VOTE_STEP } else { 0 })
  } else if v.is_fork_vote_block(height) {
    fork_state(number, if vote { votes.wrapping_add(VOTE_STEP) } else { votes })
  } else {
    fork_state(number, count_votes(parent, adjacents))
  }
}

/// The fields of a new block on `parent` braided with `adjacents`, as
/// Chainweb's `newBlockHeader` makes them for a miner to solve: target,
/// weight, height, epoch start and fork state follow from the parents; the
/// nonce is the miner's.
///
/// # Errors
///
/// A target Chainweb's arithmetic cannot compute, or a parent on a chain
/// its version does not have.
pub fn child_fields(
  v: &ChainwebVersion,
  parent: &BlockHeader,
  adjacents: &[&BlockHeader],
  payload_hash: PayloadHash,
  creation_time: i64,
  nonce: u64,
  target_fork: u32,
) -> Result<HeaderFields, ValidationError> {
  let target = pow_target(v, parent, adjacents, creation_time).map_err(ValidationError::Arithmetic)?;
  let difficulty = difficulty::difficulty(&target).map_err(ValidationError::Arithmetic)?;
  Ok(HeaderFields {
    fork_state: next_fork_state(v, parent, adjacents, target_fork),
    creation_time,
    parent: parent.hash(),
    adjacents: adjacents.iter().map(|a| (a.chain(), a.hash())).collect(),
    target,
    payload_hash,
    chain: parent.chain(),
    weight: difficulty::add_weight(parent.weight(), &difficulty),
    height: parent.height().wrapping_add(1),
    version: v.code,
    epoch_start: epoch_start(v, parent, creation_time)?,
    nonce,
  })
}
