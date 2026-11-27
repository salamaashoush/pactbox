//! Pact packages (`docs/plans/packages-design.md`): resolving a project's
//! dependencies from path, git and on-chain sources into a graph in deploy
//! order, `pact.lock` that pins each one, and the checksums that hold each
//! package to what was pinned. Manifests are `kda-pact-project`'s; nothing
//! a package contains runs here.

mod checksum;
mod lock;
mod resolve;

pub use checksum::{Checksum, Tree, TreeError};
pub use lock::{LOCK, LOCK_VERSION, Lock, LockError, LockedModule, LockedNetwork, LockedPackage, Source};
pub use resolve::{Checkout, Fetch, FetchedModule, Mode, Requirement, Resolution, ResolveError, Resolved, resolve};
