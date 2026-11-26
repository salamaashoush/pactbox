//! Where `load` reads files from: the disk, or a set of files the host
//! supplies (a browser has no file system).

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::{Arc, PoisonError, RwLock};

pub trait Files: fmt::Debug + Send + Sync {
  /// The text of the file at `path`, as `load` resolved it.
  ///
  /// # Errors
  ///
  /// The file does not exist or cannot be read.
  fn read(&self, path: &str) -> io::Result<String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

impl Files for Disk {
  fn read(&self, path: &str) -> io::Result<String> {
    std::fs::read_to_string(path)
  }
}

/// Files held in memory by path, which the host can change between runs.
#[derive(Clone, Debug, Default)]
pub struct Memory {
  files: Arc<RwLock<BTreeMap<String, String>>>,
}

impl Memory {
  pub fn insert(&self, path: impl Into<String>, text: impl Into<String>) {
    self
      .files
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(path.into(), text.into());
  }

  pub fn remove(&self, path: &str) {
    self.files.write().unwrap_or_else(PoisonError::into_inner).remove(path);
  }

  #[must_use]
  pub fn paths(&self) -> Vec<String> {
    self
      .files
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .keys()
      .cloned()
      .collect()
  }
}

impl Files for Memory {
  fn read(&self, path: &str) -> io::Result<String> {
    self
      .files
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(path)
      .cloned()
      .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No such file or directory"))
  }
}
