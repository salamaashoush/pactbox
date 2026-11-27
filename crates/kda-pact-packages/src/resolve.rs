//! Resolution: the dependency graph a project's manifest implies, every
//! package pinned and checked against `pact.lock`, in deploy order.
//!
//! Only manifests are read and only files hashed; nothing from a package
//! runs. Fetching is the caller's (`Fetch`): a git checkout at a commit,
//! or a network's code for some modules.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use kda_pact_project::{Chains, Dependency, GitPin, MANIFEST, Manifest, ManifestErrors, Package, glob_matches};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, parse};

use crate::cache::Cache;
use crate::checksum::{Checksum, Tree, TreeError};
use crate::lock::{Lock, LockedModule, LockedPackage, Source};

/// A repository checked out at a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
  pub root: PathBuf,
  /// The full commit the checkout is at.
  pub commit: String,
}

/// A module's code as a network stores it, and its hash there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedModule {
  /// Namespaced, `util.guards`.
  pub name: String,
  pub hash: String,
  pub code: String,
  /// The chains with this code and hash.
  pub chains: Chains,
}

/// Where sources come from. An implementation runs nothing it fetches: no
/// hooks, filters or submodules for git.
pub trait Fetch {
  /// `url` at `pin`; a `rev` may be a prefix of the commit.
  ///
  /// # Errors
  ///
  /// The repository or the commit cannot be had.
  fn git(&mut self, url: &str, pin: &GitPin) -> Result<Checkout, String>;

  /// Each of `modules` on `network`, one entry per distinct hash.
  ///
  /// # Errors
  ///
  /// The network cannot be asked, or a module is not on it.
  fn chain(&mut self, network: &str, modules: &[String]) -> Result<Vec<FetchedModule>, String>;
}

/// How far the lock binds the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
  /// The lock must already describe the result exactly.
  Locked,
  /// Keep what the lock pins where the manifests still agree with it;
  /// resolve what is new.
  Normal,
  /// Re-resolve these packages, or with `None` every package, from their
  /// manifests.
  Update(Option<BTreeSet<String>>),
}

impl Mode {
  fn keeps(&self, name: &str) -> bool {
    match self {
      Self::Locked | Self::Normal => true,
      Self::Update(None) => false,
      Self::Update(Some(names)) => !names.contains(name),
    }
  }
}

/// A resolved package.
#[derive(Clone, Debug)]
pub struct Resolved {
  pub locked: LockedPackage,
  /// The package's directory; an on-chain source has none.
  pub root: Option<PathBuf>,
  /// Its `[package]`; an on-chain source has none.
  pub package: Option<Package>,
  pub tree: Option<Tree>,
  /// An on-chain source's modules.
  pub modules: Vec<FetchedModule>,
}

impl Resolved {
  #[must_use]
  pub fn name(&self) -> &str {
    &self.locked.name
  }
}

#[derive(Clone, Debug)]
pub struct Resolution {
  /// Every dependency before its dependents, ties by name.
  pub packages: Vec<Resolved>,
  pub lock: Lock,
}

/// Who asked for a dependency, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
  /// The requiring package; `None` for the root manifest.
  pub by: Option<String>,
  pub dependency: Dependency,
}

impl fmt::Display for Requirement {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let by = self.by.as_deref().unwrap_or(MANIFEST);
    match &self.dependency {
      Dependency::Path(p) => write!(f, "{by} (path {p})"),
      Dependency::Git { url, pin, path } => {
        let pin = match pin {
          GitPin::Rev(r) => format!("rev {r}"),
          GitPin::Tag(t) => format!("tag {t}"),
        };
        match path {
          Some(p) => write!(f, "{by} (git {url}, {pin}, path {p})"),
          None => write!(f, "{by} (git {url}, {pin})"),
        }
      },
      Dependency::Chain { network, modules } => write!(f, "{by} (chain {network}: {})", modules.join(", ")),
    }
  }
}

#[derive(Debug)]
pub enum ResolveError {
  Tree(String, TreeError),
  Io(PathBuf, std::io::Error),
  Manifest(String, ManifestErrors),
  /// A dependency's directory has no `pact.toml` with a `[package]`.
  NotAPackage {
    name: String,
    dir: PathBuf,
  },
  /// A dependency named otherwise than its `[package]` says.
  Named {
    key: String,
    package: String,
  },
  /// Two packages require one name from different sources.
  Conflict {
    name: String,
    first: Box<Requirement>,
    second: Box<Requirement>,
  },
  Cycle(Vec<String>),
  Fetch {
    name: String,
    message: String,
  },
  /// A path dependency of a git package that leads out of its checkout.
  Escapes {
    name: String,
    path: String,
  },
  /// With `--locked`, a result the lock does not already describe.
  Locked {
    name: Option<String>,
    reason: String,
  },
  /// A git commit whose files are not the ones the lock pinned.
  Tampered {
    name: String,
  },
  /// An on-chain module whose hash moved since the lock.
  Moved {
    name: String,
    module: String,
    locked: String,
    found: String,
  },
  /// Two packages declaring one module or interface in one namespace.
  Collision {
    module: String,
    first: String,
    second: String,
  },
}

impl fmt::Display for ResolveError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Tree(name, e) => write!(f, "{name}: {e}"),
      Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
      Self::Manifest(_, e) => write!(f, "{e}"),
      Self::NotAPackage { name, dir } => write!(
        f,
        "{name}: {} has no {MANIFEST} with a [package] table; a repository without one is forked and the fork carries it",
        dir.display()
      ),
      Self::Named { key, package } => write!(f, "dependency `{key}` is the package `{package}`; name it `{package}`"),
      Self::Conflict { name, first, second } => {
        write!(f, "`{name}` is required from two sources: by {first} and by {second}")
      },
      Self::Cycle(names) => write!(f, "packages depend on each other: {}", names.join(" -> ")),
      Self::Fetch { name, message } => write!(f, "{name}: {message}"),
      Self::Escapes { name, path } => write!(f, "{name}: path `{path}` leaves its repository"),
      Self::Locked {
        name: Some(name),
        reason,
      } => write!(f, "{name}: {reason} (pact.lock is --locked)"),
      Self::Locked { name: None, reason } => write!(f, "{reason} (pact.lock is --locked)"),
      Self::Tampered { name } => write!(
        f,
        "{name}: the files at the locked commit are not the ones pact.lock pinned"
      ),
      Self::Moved {
        name,
        module,
        locked,
        found,
      } => write!(
        f,
        "{name}: {module} now has hash {found}, pact.lock pinned {locked}; run `pact update {name}` to accept it"
      ),
      Self::Collision { module, first, second } => {
        write!(f, "{module} is declared by both `{first}` and `{second}`")
      },
    }
  }
}

impl std::error::Error for ResolveError {}

/// Where a dependency's relative paths start.
#[derive(Clone, Debug)]
enum Base {
  Disk(PathBuf),
  /// Inside a git checkout, at `member` (empty for its root).
  Git {
    url: String,
    commit: String,
    checkout: PathBuf,
    member: String,
  },
}

/// The source a requirement names, to tell two requirements apart.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Identity {
  Path(PathBuf),
  Git { url: String, member: String },
  Chain { network: String, modules: BTreeSet<String> },
}

struct Resolver<'a> {
  root: PathBuf,
  previous: Option<&'a Lock>,
  mode: &'a Mode,
  fetch: &'a mut dyn Fetch,
  wanted: BTreeMap<String, (Requirement, Identity)>,
  resolved: BTreeMap<String, Resolved>,
}

/// Resolves the dependencies of the manifest in `root`, against
/// `previous`, the lock beside it if there is one.
///
/// # Errors
///
/// A dependency that cannot be had, read or checked; conflicting or
/// cyclic requirements; colliding modules; or under [`Mode::Locked`], any
/// difference from `previous`.
pub fn resolve(
  root: &Path,
  manifest: &Manifest,
  previous: Option<&Lock>,
  fetch: &mut dyn Fetch,
  mode: &Mode,
) -> Result<Resolution, ResolveError> {
  let root = std::fs::canonicalize(root).map_err(|e| ResolveError::Io(root.to_path_buf(), e))?;
  if *mode == Mode::Locked && previous.is_none() {
    return Err(ResolveError::Locked {
      name: None,
      reason: "there is no pact.lock".to_owned(),
    });
  }
  let mut r = Resolver {
    root: root.clone(),
    previous,
    mode,
    fetch,
    wanted: BTreeMap::new(),
    resolved: BTreeMap::new(),
  };
  let mut queue = VecDeque::new();
  let own = manifest.package.as_ref().map(|p| &p.dependencies);
  for (name, dependency) in manifest.dependencies.iter().chain(own.into_iter().flatten()) {
    queue.push_back((name.clone(), dependency.clone(), None, Base::Disk(root.clone())));
  }
  while let Some((name, dependency, by, base)) = queue.pop_front() {
    let requirement = Requirement { by, dependency };
    if let Some((first, known)) = r.wanted.get(&name) {
      if first.by.is_none() && requirement.by.is_some() || *known == identity(&name, &requirement.dependency, &base)? {
        continue;
      }
      return Err(ResolveError::Conflict {
        name,
        first: Box::new(first.clone()),
        second: Box::new(requirement),
      });
    }
    let identity = identity(&name, &requirement.dependency, &base)?;
    r.wanted.insert(name.clone(), (requirement.clone(), identity));
    let (resolved, next) = r.one(&name, &requirement.dependency, &base)?;
    if let (Some(package), Some(next)) = (&resolved.package, next) {
      for (dep, d) in &package.dependencies {
        queue.push_back((dep.clone(), d.clone(), Some(name.clone()), next.clone()));
      }
    }
    r.resolved.insert(name, resolved);
  }
  let order = order(&r.resolved)?;
  collisions(&r.resolved)?;
  let mut packages = Vec::with_capacity(order.len());
  let mut resolved = r.resolved;
  for name in order {
    if let Some(p) = resolved.remove(&name) {
      packages.push(p);
    }
  }
  let mut locked: Vec<LockedPackage> = packages.iter().map(|p| p.locked.clone()).collect();
  locked.sort_by(|a, b| a.name.cmp(&b.name));
  let lock = Lock {
    packages: locked,
    networks: previous.map(|l| l.networks.clone()).unwrap_or_default(),
  };
  if *mode == Mode::Locked && previous != Some(&lock) {
    return Err(ResolveError::Locked {
      name: None,
      reason: "pact.lock does not describe pact.toml's dependencies; run `pact update`".to_owned(),
    });
  }
  Ok(Resolution { packages, lock })
}

impl Resolver<'_> {
  fn locked(&self, name: &str) -> Option<&LockedPackage> {
    self
      .previous
      .and_then(|l| l.package(name))
      .filter(|_| self.mode.keeps(name))
  }

  /// One package resolved, and where its own dependencies' paths start.
  fn one(
    &mut self,
    name: &str,
    dependency: &Dependency,
    base: &Base,
  ) -> Result<(Resolved, Option<Base>), ResolveError> {
    match (dependency, base) {
      (Dependency::Chain { network, modules }, _) => Ok((self.chain(name, network, modules)?, None)),
      (Dependency::Path(p), Base::Disk(dir)) => {
        let dir = std::fs::canonicalize(dir.join(p)).map_err(|e| ResolveError::Io(dir.join(p), e))?;
        let source = Source::Path(relative(&self.root, &dir));
        let resolved = self.files(name, source, None, None, &dir)?;
        Ok((resolved, Some(Base::Disk(dir))))
      },
      (
        Dependency::Path(p),
        Base::Git {
          url,
          commit,
          checkout,
          member,
        },
      ) => {
        let member = within(member, p).ok_or_else(|| ResolveError::Escapes {
          name: name.to_owned(),
          path: p.clone(),
        })?;
        let (url, commit, checkout) = (url.clone(), commit.clone(), checkout.clone());
        self.git_member(name, url, commit, None, checkout, member)
      },
      (Dependency::Git { url, pin, path }, _) => {
        let member = path.clone().unwrap_or_default();
        let kept = self.locked(name).and_then(|l| match (&l.source, pin) {
          (Source::Git { url: u, commit }, GitPin::Rev(r)) if u == url && commit.starts_with(r.as_str()) => {
            Some(commit.clone())
          },
          (Source::Git { url: u, commit }, GitPin::Tag(t)) if u == url && l.tag.as_ref() == Some(t) => {
            Some(commit.clone())
          },
          _ => None,
        });
        if kept.is_none() && *self.mode == Mode::Locked {
          return Err(ResolveError::Locked {
            name: Some(name.to_owned()),
            reason: "pact.lock pins no commit for this git dependency".to_owned(),
          });
        }
        let ask = kept.map_or_else(|| pin.clone(), GitPin::Rev);
        let checkout = self.fetch.git(url, &ask).map_err(|message| ResolveError::Fetch {
          name: name.to_owned(),
          message,
        })?;
        let tag = match pin {
          GitPin::Tag(t) => Some(t.clone()),
          GitPin::Rev(_) => None,
        };
        self.git_member(name, url.clone(), checkout.commit, tag, checkout.root, member)
      },
    }
  }

  fn git_member(
    &mut self,
    name: &str,
    url: String,
    commit: String,
    tag: Option<String>,
    checkout: PathBuf,
    member: String,
  ) -> Result<(Resolved, Option<Base>), ResolveError> {
    let dir = if member.is_empty() {
      checkout.clone()
    } else {
      checkout.join(&member)
    };
    let source = Source::Git {
      url: url.clone(),
      commit: commit.clone(),
    };
    let resolved = self.files(name, source, tag, (!member.is_empty()).then(|| member.clone()), &dir)?;
    if let Some(l) = self.previous.and_then(|l| l.package(name))
      && l.source == resolved.locked.source
      && l.member == resolved.locked.member
      && l.checksum != resolved.locked.checksum
    {
      return Err(ResolveError::Tampered { name: name.to_owned() });
    }
    Ok((
      resolved,
      Some(Base::Git {
        url,
        commit,
        checkout,
        member,
      }),
    ))
  }

  /// A package read from `dir`: its manifest and the checksum of its files.
  fn files(
    &self,
    name: &str,
    source: Source,
    tag: Option<String>,
    member: Option<String>,
    dir: &Path,
  ) -> Result<Resolved, ResolveError> {
    let resolved = read_package(name, source, tag, member, dir)?;
    if *self.mode == Mode::Locked
      && let Some(l) = self.locked(name)
      && l.source == resolved.locked.source
      && l.checksum != resolved.locked.checksum
    {
      return Err(ResolveError::Locked {
        name: Some(name.to_owned()),
        reason: "its files changed since pact.lock".to_owned(),
      });
    }
    Ok(resolved)
  }

  fn chain(&mut self, name: &str, network: &str, modules: &[String]) -> Result<Resolved, ResolveError> {
    let fetched = self
      .fetch
      .chain(network, modules)
      .map_err(|message| ResolveError::Fetch {
        name: name.to_owned(),
        message,
      })?;
    let source = Source::Chain {
      network: network.to_owned(),
    };
    let mut locked: Vec<LockedModule> = fetched
      .iter()
      .map(|m| LockedModule {
        name: m.name.clone(),
        hash: m.hash.clone(),
        code: Checksum::of(m.code.as_bytes()),
        chains: m.chains.clone(),
      })
      .collect();
    locked.sort_by(|a, b| (&a.name, &a.hash).cmp(&(&b.name, &b.hash)));
    if let Some(l) = self.locked(name).filter(|l| l.source == source) {
      for m in &locked {
        if let Some(pinned) = l.modules.iter().find(|p| p.name == m.name && p.chains == m.chains)
          && pinned.hash != m.hash
        {
          return Err(ResolveError::Moved {
            name: name.to_owned(),
            module: m.name.clone(),
            locked: pinned.hash.clone(),
            found: m.hash.clone(),
          });
        }
      }
    }
    Ok(Resolved {
      locked: LockedPackage {
        name: name.to_owned(),
        version: None,
        source,
        tag: None,
        member: None,
        checksum: None,
        modules: locked,
        dependencies: Vec::new(),
      },
      root: None,
      package: None,
      tree: None,
      modules: fetched,
    })
  }
}

fn identity(name: &str, dependency: &Dependency, base: &Base) -> Result<Identity, ResolveError> {
  Ok(match (dependency, base) {
    (Dependency::Path(p), Base::Disk(dir)) => {
      let dir = dir.join(p);
      Identity::Path(std::fs::canonicalize(&dir).map_err(|e| ResolveError::Io(dir, e))?)
    },
    (Dependency::Path(p), Base::Git { url, member, .. }) => Identity::Git {
      url: url.clone(),
      member: within(member, p).ok_or_else(|| ResolveError::Escapes {
        name: name.to_owned(),
        path: p.clone(),
      })?,
    },
    (Dependency::Git { url, path, .. }, _) => Identity::Git {
      url: url.clone(),
      member: path.clone().unwrap_or_default(),
    },
    (Dependency::Chain { network, modules }, _) => Identity::Chain {
      network: network.clone(),
      modules: modules.iter().cloned().collect(),
    },
  })
}

/// A package read from `dir`: its manifest and the checksum of its files.
fn read_package(
  name: &str,
  source: Source,
  tag: Option<String>,
  member: Option<String>,
  dir: &Path,
) -> Result<Resolved, ResolveError> {
  let path = dir.join(MANIFEST);
  let not_a_package = || ResolveError::NotAPackage {
    name: name.to_owned(),
    dir: dir.to_path_buf(),
  };
  let text = std::fs::read_to_string(&path).map_err(|_| not_a_package())?;
  let manifest =
    Manifest::parse(&path.display().to_string(), &text).map_err(|e| ResolveError::Manifest(name.to_owned(), e))?;
  let package = manifest.package.ok_or_else(not_a_package)?;
  if package.name != name {
    return Err(ResolveError::Named {
      key: name.to_owned(),
      package: package.name,
    });
  }
  let tree = Tree::of(dir).map_err(|e| ResolveError::Tree(name.to_owned(), e))?;
  let mut dependencies: Vec<String> = package.dependencies.keys().cloned().collect();
  dependencies.sort();
  Ok(Resolved {
    locked: LockedPackage {
      name: name.to_owned(),
      version: Some(package.version.clone()),
      source,
      tag,
      member,
      checksum: Some(tree.checksum),
      modules: Vec::new(),
      dependencies,
    },
    root: Some(dir.to_path_buf()),
    package: Some(package),
    tree: Some(tree),
    modules: Vec::new(),
  })
}

/// The packages `lock` pins, read without any network: path packages from
/// disk as they are now, git commits and on-chain modules from `cache`,
/// whose files must still be the ones the lock pinned. What the REPL, the
/// checker and the editor read.
///
/// # Errors
///
/// A pinned commit or module missing from the cache (`pact update` fetches
/// it), files that differ from the lock, or a package that no longer reads.
pub fn from_lock(root: &Path, lock: &Lock, cache: &Cache) -> Result<Resolution, ResolveError> {
  let mut resolved = BTreeMap::new();
  for l in &lock.packages {
    let r = match &l.source {
      Source::Path(p) => {
        let dir = root.join(p);
        let dir = std::fs::canonicalize(&dir).map_err(|e| ResolveError::Io(dir, e))?;
        read_package(&l.name, l.source.clone(), None, None, &dir)?
      },
      Source::Git { url, commit } => {
        let checkout = cache.checkout(url, commit).ok_or_else(|| ResolveError::Fetch {
          name: l.name.clone(),
          message: format!("{url} {commit} is not in the cache; run `pact update {}`", l.name),
        })?;
        let dir = l.member.as_ref().map_or_else(|| checkout.clone(), |m| checkout.join(m));
        let r = read_package(&l.name, l.source.clone(), l.tag.clone(), l.member.clone(), &dir)?;
        if r.locked.checksum != l.checksum {
          return Err(ResolveError::Tampered { name: l.name.clone() });
        }
        r
      },
      Source::Chain { network } => {
        let mut modules = Vec::with_capacity(l.modules.len());
        for m in &l.modules {
          let path = cache.module_path(network, &m.name, &m.hash);
          let code = std::fs::read_to_string(&path).map_err(|_| ResolveError::Fetch {
            name: l.name.clone(),
            message: format!(
              "{} at {} is not in the cache; run `pact update {}`",
              m.name, m.hash, l.name
            ),
          })?;
          if Checksum::of(code.as_bytes()) != m.code {
            return Err(ResolveError::Tampered { name: l.name.clone() });
          }
          modules.push(FetchedModule {
            name: m.name.clone(),
            hash: m.hash.clone(),
            code,
            chains: m.chains.clone(),
          });
        }
        Resolved {
          locked: l.clone(),
          root: None,
          package: None,
          tree: None,
          modules,
        }
      },
    };
    resolved.insert(l.name.clone(), r);
  }
  let mut packages = Vec::with_capacity(resolved.len());
  for name in order(&resolved)? {
    if let Some(p) = resolved.remove(&name) {
      packages.push(p);
    }
  }
  Ok(Resolution {
    packages,
    lock: lock.clone(),
  })
}

/// `path` joined onto `member` within a repository, `None` if it leaves.
fn within(member: &str, path: &str) -> Option<String> {
  let mut parts: Vec<&str> = member.split('/').filter(|p| !p.is_empty()).collect();
  for c in Path::new(path).components() {
    match c {
      Component::Normal(p) => parts.push(p.to_str()?),
      Component::ParentDir => {
        parts.pop()?;
      },
      Component::CurDir => {},
      Component::RootDir | Component::Prefix(_) => return None,
    }
  }
  Some(parts.join("/"))
}

/// `to` relative to `from`, with `/` separators.
fn relative(from: &Path, to: &Path) -> String {
  let from: Vec<Component<'_>> = from.components().collect();
  let to: Vec<Component<'_>> = to.components().collect();
  let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
  let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - common];
  parts.extend(
    to[common..]
      .iter()
      .map(|c| c.as_os_str().to_string_lossy().into_owned()),
  );
  if parts.is_empty() {
    ".".to_owned()
  } else {
    parts.join("/")
  }
}

/// Dependencies before dependents, ties by name; a cycle is an error.
fn order(resolved: &BTreeMap<String, Resolved>) -> Result<Vec<String>, ResolveError> {
  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Mark {
    Open,
    Done,
  }
  fn visit(
    name: &str,
    resolved: &BTreeMap<String, Resolved>,
    marks: &mut BTreeMap<String, Mark>,
    path: &mut Vec<String>,
    out: &mut Vec<String>,
  ) -> Result<(), ResolveError> {
    match marks.get(name) {
      Some(Mark::Done) => return Ok(()),
      Some(Mark::Open) => {
        let start = path.iter().position(|p| p == name).unwrap_or(0);
        let mut cycle = path[start..].to_vec();
        cycle.push(name.to_owned());
        return Err(ResolveError::Cycle(cycle));
      },
      None => {},
    }
    marks.insert(name.to_owned(), Mark::Open);
    path.push(name.to_owned());
    if let Some(r) = resolved.get(name) {
      for dep in &r.locked.dependencies {
        visit(dep, resolved, marks, path, out)?;
      }
    }
    path.pop();
    marks.insert(name.to_owned(), Mark::Done);
    out.push(name.to_owned());
    Ok(())
  }
  let mut marks = BTreeMap::new();
  let mut out = Vec::new();
  for name in resolved.keys() {
    visit(name, resolved, &mut marks, &mut Vec::new(), &mut out)?;
  }
  Ok(out)
}

/// The modules and interfaces each package declares, by namespaced name:
/// a path or git package's contract files in its home namespace, an
/// on-chain source's modules as named.
fn collisions(resolved: &BTreeMap<String, Resolved>) -> Result<(), ResolveError> {
  let mut owners: BTreeMap<String, String> = BTreeMap::new();
  for (name, r) in resolved {
    for module in declared(r)? {
      if let Some(first) = owners.get(&module) {
        return Err(ResolveError::Collision {
          module,
          first: first.clone(),
          second: name.clone(),
        });
      }
      owners.insert(module, name.clone());
    }
  }
  Ok(())
}

pub(crate) fn declared(r: &Resolved) -> Result<BTreeSet<String>, ResolveError> {
  let (Some(package), Some(tree), Some(root)) = (&r.package, &r.tree, &r.root) else {
    return Ok(r.modules.iter().map(|m| m.name.clone()).collect());
  };
  let mut out = BTreeSet::new();
  for (path, _) in &tree.files {
    if !package.contracts.iter().any(|g| glob_matches(g, path)) {
      continue;
    }
    let file = root.join(path);
    let text = std::fs::read_to_string(&file).map_err(|e| ResolveError::Io(file, e))?;
    let parsed = parse(&text, Entry::Program);
    for item in SourceFile::new(&text, &parsed).items() {
      let module = match item {
        Item::Module(m) => m.name(),
        Item::Interface(i) => i.name(),
        _ => None,
      };
      if let Some(m) = module {
        out.insert(format!("{}.{}", package.namespace, m.text()));
      }
    }
  }
  Ok(out)
}
