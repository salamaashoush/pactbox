//! Checksums of package sources: Blake2b-256 of a file, and of a package's
//! whole tree as Go's `dirhash` takes one (the sorted list of each file's
//! path and digest), so neither file order nor file metadata enters it.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use kda_pact_crypto::{blake2b_256, decode_base64url, encode_base64url};

const PREFIX: &str = "blake2b256:";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Checksum(pub [u8; 32]);

impl Checksum {
  #[must_use]
  pub fn of(bytes: &[u8]) -> Self {
    Self(blake2b_256(bytes))
  }
}

impl fmt::Display for Checksum {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{PREFIX}{}", encode_base64url(&self.0))
  }
}

impl fmt::Debug for Checksum {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, f)
  }
}

impl FromStr for Checksum {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    let digest = s
      .strip_prefix(PREFIX)
      .ok_or_else(|| format!("expected `{PREFIX}<base64url>`, found `{s}`"))?;
    decode_base64url(digest.as_bytes())
      .ok()
      .and_then(|b| <[u8; 32]>::try_from(b).ok())
      .map(Self)
      .ok_or_else(|| format!("`{s}` is not a 32-byte digest"))
  }
}

/// A package directory's files and their checksums, and the checksum of
/// the whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
  pub checksum: Checksum,
  /// Paths relative to the root with `/` separators, in byte order.
  pub files: Vec<(String, Checksum)>,
}

#[derive(Debug)]
pub enum TreeError {
  Io {
    path: PathBuf,
    error: std::io::Error,
  },
  /// A symbolic link could point outside the package, so none is read.
  Symlink(PathBuf),
  /// A path that is not UTF-8 cannot be named in a lock.
  NotUtf8(PathBuf),
}

impl fmt::Display for TreeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
      Self::Symlink(p) => write!(f, "{}: packages cannot contain symbolic links", p.display()),
      Self::NotUtf8(p) => write!(f, "{}: not a UTF-8 path", p.display()),
    }
  }
}

impl std::error::Error for TreeError {}

impl Tree {
  /// Every file under `root` except the `.git` directory.
  ///
  /// # Errors
  ///
  /// An unreadable entry, a symbolic link, or a path that is not UTF-8.
  pub fn of(root: &Path) -> Result<Self, TreeError> {
    let mut files = Vec::new();
    collect(root, root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut listing = Vec::new();
    for (path, digest) in &files {
      listing.extend_from_slice(path.as_bytes());
      listing.push(0);
      listing.extend_from_slice(&digest.0);
      listing.push(b'\n');
    }
    Ok(Self {
      checksum: Checksum::of(&listing),
      files,
    })
  }

  /// The paths whose checksum differs between `self` and `other`, or that
  /// only one of them has.
  #[must_use]
  pub fn changed<'a>(&'a self, other: &'a Self) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    let (mut a, mut b) = (self.files.iter().peekable(), other.files.iter().peekable());
    loop {
      match (a.peek(), b.peek()) {
        (None, None) => return out,
        (Some((p, _)), None) => {
          out.push(p);
          a.next();
        },
        (None, Some((p, _))) => {
          out.push(p);
          b.next();
        },
        (Some((pa, da)), Some((pb, db))) => match pa.cmp(pb) {
          std::cmp::Ordering::Less => {
            out.push(pa);
            a.next();
          },
          std::cmp::Ordering::Greater => {
            out.push(pb);
            b.next();
          },
          std::cmp::Ordering::Equal => {
            if da != db {
              out.push(pa);
            }
            a.next();
            b.next();
          },
        },
      }
    }
  }
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, Checksum)>) -> Result<(), TreeError> {
  let io = |path: &Path| {
    let path = path.to_path_buf();
    move |error| TreeError::Io { path, error }
  };
  for entry in std::fs::read_dir(dir).map_err(io(dir))? {
    let entry = entry.map_err(io(dir))?;
    let path = entry.path();
    let kind = entry.file_type().map_err(io(&path))?;
    if kind.is_symlink() {
      return Err(TreeError::Symlink(path));
    }
    if kind.is_dir() {
      if entry.file_name() != ".git" {
        collect(root, &path, out)?;
      }
      continue;
    }
    let relative = path
      .strip_prefix(root)
      .ok()
      .and_then(|r| {
        r.components()
          .map(|c| c.as_os_str().to_str())
          .collect::<Option<Vec<&str>>>()
      })
      .ok_or_else(|| TreeError::NotUtf8(path.clone()))?
      .join("/");
    let bytes = std::fs::read(&path).map_err(io(&path))?;
    out.push((relative, Checksum::of(&bytes)));
  }
  Ok(())
}
