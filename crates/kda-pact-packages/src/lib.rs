//! Pact packages (`docs/plans/packages-design.md`): resolving a project's
//! dependencies from path, git and on-chain sources into a graph in deploy
//! order ([`resolve`], [`from_lock`]), `pact.lock` that pins each one
//! ([`Lock`]), the checksums that hold each package to what was pinned, the
//! cache fetched sources live in ([`Cache`], [`Fetcher`]), the deploy units
//! a network receives under its namespace binding ([`units`]), and the
//! `pact.toml` edits `pact add` and `pact remove` make. Manifests are
//! `kda-pact-project`'s; nothing a package contains runs here.

mod cache;
mod checksum;
mod edit;
mod fetch;
mod host;
mod local;
mod lock;
mod project;
mod resolve;
mod units;

pub use cache::Cache;
pub use checksum::{Checksum, Tree, TreeError};
pub use edit::{add_dependency, remove_dependency};
pub use fetch::Fetcher;
pub use host::PackageHost;
pub use local::local_packages;
pub use lock::{LOCK, LOCK_VERSION, Lock, LockError, LockedModule, LockedNetwork, LockedPackage, Source};
pub use project::{VENDOR, cache_for, locked, nodes, plan_input, read_lock, roots, write_lock};
pub use resolve::{
  Checkout, Fetch, FetchedModule, Mode, Requirement, Resolution, ResolveError, Resolved, from_lock, resolve,
};
pub use units::{Unit, UnitError, binding, dependency_units, units};
