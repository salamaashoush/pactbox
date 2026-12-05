//! The cache of fetched sources, shared by every project of a user:
//!
//! - `git/<url key>`: a bare clone per repository,
//! - `src/<url key>/<commit>`: a commit's files, written once from the
//!   clone's objects and never changed,
//! - `chain/<network>/<module>/<hash>.pact`: a module's code as a network
//!   stores it.
//!
//! A checkout is the commit's tree written blob by blob: no hooks, no
//! filters (so no LFS or line-ending rewrites), no submodules, and no
//! symbolic links. Nothing in it is ever run.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use gix::bstr::ByteSlice;
use gix::object::tree::EntryKind;
use kda_pact_crypto::{blake2b_256, encode_base64url};
use kda_pact_project::GitPin;

use crate::lock::Source;
use crate::resolve::{Checkout, Resolution};

#[derive(Clone, Debug)]
pub struct Cache {
  root: PathBuf,
}

impl Cache {
  #[must_use]
  pub fn new(root: PathBuf) -> Self {
    Self { root }
  }

  /// `cache` in `$PACT_HOME` when it is set, else `pact` in the
  /// platform's cache directory, as the keystore lives in its config one.
  #[must_use]
  pub fn user() -> Option<Self> {
    let root = match std::env::var_os("PACT_HOME") {
      Some(home) => PathBuf::from(home).join("cache"),
      None => dirs::cache_dir()?.join("pact"),
    };
    Some(Self::new(root))
  }

  #[must_use]
  pub fn root(&self) -> &Path {
    &self.root
  }

  /// A module's cached code, by network, name and hash.
  #[must_use]
  pub fn module_path(&self, network: &str, module: &str, hash: &str) -> PathBuf {
    self
      .root
      .join("chain")
      .join(key(network))
      .join(key(module))
      .join(format!("{}.pact", key(hash)))
  }

  /// The directory a commit of `url` is written out in, if it is.
  #[must_use]
  pub fn checkout(&self, url: &str, commit: &str) -> Option<PathBuf> {
    Some(self.root.join("src").join(key(url)).join(commit)).filter(|d| d.is_dir())
  }

  /// `url` at `pin`, from the cache when the commit is already written
  /// out, else cloned.
  ///
  /// # Errors
  ///
  /// The repository cannot be cloned, the pin names no commit, or the
  /// commit's tree holds a path or entry no checkout may have.
  pub fn git(&self, url: &str, pin: &GitPin) -> Result<Checkout, String> {
    let url_key = key(url);
    if let GitPin::Rev(rev) = pin
      && rev.len() == 40
      && let Some(dir) = self.checkout(url, rev)
    {
      return Ok(Checkout {
        root: dir,
        commit: rev.clone(),
      });
    }
    let db = self.root.join("git").join(&url_key);
    // A tag can move, and is only resolved when the lock is being written,
    // so it is always read from the repository itself.
    let cached = match pin {
      GitPin::Rev(_) => open(&db).ok().filter(|r| commit_of(r, pin).is_ok()),
      GitPin::Tag(_) => None,
    };
    let repo = if let Some(r) = cached {
      r
    } else {
      if db.exists() {
        std::fs::remove_dir_all(&db).map_err(|e| format!("{}: {e}", db.display()))?;
      }
      clone(url, &db)?
    };
    let commit = commit_of(&repo, pin)?;
    let hex = commit.to_hex().to_string();
    let dir = self.root.join("src").join(&url_key).join(&hex);
    if !dir.is_dir() {
      let partial = dir.with_extension(format!("partial-{}", std::process::id()));
      if partial.exists() {
        std::fs::remove_dir_all(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
      }
      let tree = repo
        .find_commit(commit)
        .and_then(|c| c.tree())
        .map_err(|e| format!("{url} {hex}: {e}"))?;
      write_tree(&repo, &tree, &partial)?;
      std::fs::rename(&partial, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(Checkout { root: dir, commit: hex })
  }
}

impl Cache {
  /// Copies what `resolution` read from this cache into `vendor`, in the
  /// same layout, so that a cache rooted there serves the project alone.
  ///
  /// # Errors
  ///
  /// A pinned entry missing here, or a file that cannot be copied.
  pub fn vendor(&self, resolution: &Resolution, vendor: &Self) -> Result<(), String> {
    for r in &resolution.packages {
      match &r.locked.source {
        Source::Path(_) => {},
        Source::Git { url, commit } => {
          let from = self
            .checkout(url, commit)
            .ok_or_else(|| format!("{}: {url} {commit} is not in the cache", r.name()))?;
          let to = vendor.root.join("src").join(key(url)).join(commit);
          if !to.is_dir() {
            copy_tree(&from, &to)?;
          }
        },
        Source::Chain { network } => {
          for m in &r.modules {
            let to = vendor.module_path(network, &m.name, &m.hash);
            if let Some(dir) = to.parent() {
              std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            std::fs::write(&to, &m.code).map_err(|e| format!("{}: {e}", to.display()))?;
          }
        },
      }
    }
    Ok(())
  }
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
  std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
  for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
    let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
    let (source, target) = (entry.path(), to.join(entry.file_name()));
    let kind = entry.file_type().map_err(|e| format!("{}: {e}", source.display()))?;
    if kind.is_dir() {
      copy_tree(&source, &target)?;
    } else if kind.is_file() {
      std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", source.display()))?;
    }
  }
  Ok(())
}

/// A file-name-safe key for a URL, a network or a module name.
fn key(s: &str) -> String {
  if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && s.len() <= 64 {
    s.to_owned()
  } else {
    encode_base64url(&blake2b_256(s.as_bytes()))
  }
}

fn open(db: &Path) -> Result<gix::Repository, String> {
  gix::open_opts(db, gix::open::Options::isolated()).map_err(|e| e.to_string())
}

/// A bare clone with no configuration from the user or the system, so no
/// credential helper, proxy command or other program is ever run.
fn clone(url: &str, db: &Path) -> Result<gix::Repository, String> {
  // reqwest takes rustls's process default; this is the workspace's
  // provider, and an earlier install of it is fine.
  let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
  if let Some(parent) = db.parent() {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
  }
  let mut prepare = gix::clone::PrepareFetch::new(
    url,
    db,
    gix::create::Kind::Bare,
    gix::create::Options::default(),
    gix::open::Options::isolated(),
  )
  .map_err(|e| format!("{url}: {e}"))?;
  let (repo, _) = prepare
    .fetch_only(gix::progress::Discard, &AtomicBool::new(false))
    .map_err(|e| format!("{url}: {e}"))?;
  Ok(repo)
}

fn commit_of(repo: &gix::Repository, pin: &GitPin) -> Result<gix::ObjectId, String> {
  let spec = match pin {
    GitPin::Rev(r) => r.clone(),
    GitPin::Tag(t) => format!("refs/tags/{t}"),
  };
  repo
    .rev_parse_single(spec.as_str())
    .map_err(|e| e.to_string())
    .and_then(|id| id.object().map_err(|e| e.to_string()))
    .and_then(|o| o.peel_to_commit().map_err(|e| e.to_string()))
    .map(|c| c.id)
    .map_err(|e| format!("{spec}: {e}"))
}

fn write_tree(repo: &gix::Repository, tree: &gix::Tree<'_>, dir: &Path) -> Result<(), String> {
  std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  let options = gix::validate::path::component::Options {
    protect_windows: true,
    protect_hfs: true,
    protect_ntfs: true,
  };
  for entry in tree.iter() {
    let entry = entry.map_err(|e| e.to_string())?;
    let name = entry.filename();
    gix::validate::path::component(name, None, options).map_err(|e| format!("{name}: {e}"))?;
    let name = name.to_str().map_err(|_| format!("{name}: not a UTF-8 file name"))?;
    let path = dir.join(name);
    match entry.mode().kind() {
      EntryKind::Tree => {
        let sub = repo
          .find_tree(entry.oid())
          .map_err(|e| format!("{}: {e}", path.display()))?;
        write_tree(repo, &sub, &path)?;
      },
      EntryKind::Blob | EntryKind::BlobExecutable => {
        let blob = repo
          .find_blob(entry.oid())
          .map_err(|e| format!("{}: {e}", path.display()))?;
        std::fs::write(&path, &blob.data).map_err(|e| format!("{}: {e}", path.display()))?;
      },
      EntryKind::Link => return Err(format!("{}: packages cannot contain symbolic links", path.display())),
      // Submodules are never fetched.
      EntryKind::Commit => {},
    }
  }
  Ok(())
}
