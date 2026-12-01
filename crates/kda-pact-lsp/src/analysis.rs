//! The check pipeline's analysis of each file (`kda_pact_repl::check`),
//! computed on demand and cached until something it read changes.
//!
//! - Reuses `FileModel::parse` via `analyze_parsed` (no double-parsing).
//! - Module dependencies validate against `FileModel::interface_hash`
//!   (early-cutoff: editing whitespace, comments, or typed function bodies
//!   does not invalidate downstream files).
//! - Single-flight deduplication prevents concurrent worker threads from
//!   redundantly analyzing the same edited file.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use kda_pact_ir::ModuleData;
use kda_pact_repl::check::{Analysis, AnalyzedModule, Host, analyze_parsed};
use kda_pact_repl::setup::normalize;
use kda_pact_value::{ModuleName, NamespaceName};

use crate::model::{FileModel, ModName};
use crate::workspace::{FileId, Workspace};

enum Dep {
  /// A file read through `load`, and its interface fingerprint if the workspace had it.
  File(PathBuf, Option<(FileId, u64)>),
  /// A module the host was asked for, and the declaring file + interface fingerprint.
  Module(ModuleName, Option<(FileId, u64)>),
}

pub(crate) struct Entry {
  model: Arc<FileModel>,
  deps: Vec<Dep>,
  pub(crate) analysis: Analysis,
  /// When the entry was last used, by the cache's clock.
  used: AtomicU64,
}

impl Entry {
  pub(crate) fn module(&self, name: &ModName) -> Option<&AnalyzedModule> {
    self.analysis.modules.iter().find(|m| {
      let n = m.data.name();
      *n.name == *name.name && n.namespace.as_ref().map(|ns| &*ns.0) == name.namespace.as_deref()
    })
  }
}

/// How many analyses of closed files are kept: those of open files always
/// are, and the rest are dependencies, reused while they stay recent.
const CLOSED_LIMIT: usize = 1024;

type Waiter = Arc<(Mutex<Option<Arc<Entry>>>, Condvar)>;

#[derive(Default)]
pub(crate) struct Analyses {
  cache: Mutex<BTreeMap<FileId, Arc<Entry>>>,
  /// Single-flight slots for top-level analysis requests, keyed by `(FileId, model_ptr)`.
  in_flight: Mutex<BTreeMap<(FileId, usize), Waiter>>,
  clock: AtomicU64,
  computations: AtomicU64,
}

/// The workspace file declaring the module `name`, other than `from`:
/// a program before a script, then the first by path.
fn declaring(ws: &Workspace, name: &ModuleName, from: FileId) -> Option<FileId> {
  let namespace = name.namespace.as_ref().map(|ns| &*ns.0);
  ws.modules_named(&name.name)
    .iter()
    .filter(|&&(f, m)| f != from && ws.module_decl(f, m).name.namespace.as_deref() == namespace)
    .min_by_key(|&&(f, _)| (ws.model(f).script, ws.file(f).uri.as_str()))
    .map(|&(f, _)| f)
}

impl Analyses {
  /// Number of cached entries and total analysis computations performed.
  pub(crate) fn stats(&self) -> (usize, u64) {
    let cached = self.cache.lock().unwrap_or_else(PoisonError::into_inner).len();
    (cached, self.computations.load(Ordering::Relaxed))
  }

  fn valid(ws: &Workspace, file: FileId, entry: &Entry) -> bool {
    Arc::ptr_eq(&entry.model, &ws.file(file).model)
      && entry.deps.iter().all(|d| match d {
        Dep::File(path, prev) => match (ws.lookup_path(path), prev) {
          (Some(f), Some((g, hash))) => f == *g && ws.file(f).model.interface_hash == *hash,
          (None, None) => true,
          _ => false,
        },
        Dep::Module(name, found) => match (declaring(ws, name, file), found) {
          (Some(f), Some((g, hash))) => f == *g && ws.file(f).model.interface_hash == *hash,
          (None, None) => true,
          _ => false,
        },
      })
  }

  /// The cached analysis of `file`, if it is still valid.
  pub(crate) fn cached(&self, ws: &Workspace, file: FileId) -> Option<Arc<Entry>> {
    let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = cache.get(&file).filter(|e| Self::valid(ws, file, e)).cloned()?;
    entry
      .used
      .store(self.clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
    Some(entry)
  }

  /// The analysis of `file`, computed now unless the cached one is valid.
  pub(crate) fn get(&self, ws: &Workspace, file: FileId) -> Arc<Entry> {
    self.get_within(ws, file, &RefCell::new(Vec::new()))
  }

  fn get_within(&self, ws: &Workspace, file: FileId, stack: &RefCell<Vec<FileId>>) -> Arc<Entry> {
    if let Some(e) = self.cached(ws, file) {
      return e;
    }

    // Top-level requests coordinate via single-flight so concurrent workers
    // (diagnostics + hover + inlay) never stampede on the same edited file.
    // Nested dependency calls bypass waiting to guarantee cycle/deadlock freedom.
    let top_level = stack.borrow().is_empty();
    let model_ptr = Arc::as_ptr(&ws.file(file).model) as usize;
    let slot_key = (file, model_ptr);
    let own_waiter = if top_level {
      let mut flight = self.in_flight.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(existing) = flight.get(&slot_key).cloned() {
        drop(flight);
        let (lock, cvar) = &*existing;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.is_none() {
          guard = cvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
        }
        if let Some(entry) = guard.as_ref().filter(|e| Self::valid(ws, file, e)) {
          return entry.clone();
        }
        // Snapshot dependency changed while waiting; fall through and compute fresh.
        None
      } else {
        let waiter: Waiter = Arc::new((Mutex::new(None), Condvar::new()));
        flight.insert(slot_key, waiter.clone());
        Some(waiter)
      }
    } else {
      None
    };

    let entry = self.compute(ws, file, stack);

    if let Some(waiter) = own_waiter {
      let (lock, cvar) = &*waiter;
      *lock.lock().unwrap_or_else(PoisonError::into_inner) = Some(entry.clone());
      cvar.notify_all();
      self
        .in_flight
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&slot_key);
    }

    entry
  }

  fn compute(&self, ws: &Workspace, file: FileId, stack: &RefCell<Vec<FileId>>) -> Arc<Entry> {
    stack.borrow_mut().push(file);
    let f = ws.file(file);
    let host = WorkspaceHost {
      ws,
      db: self,
      file,
      deps: RefCell::new(Vec::new()),
      stack,
    };
    let namespace = f.origin.namespace.as_deref().map(|n| NamespaceName(n.into()));
    let analysis = analyze_parsed(&f.name(), &f.model.text, &f.model.parse, &host, namespace.as_ref());
    self.computations.fetch_add(1, Ordering::Relaxed);
    stack.borrow_mut().pop();
    let entry = Arc::new(Entry {
      model: f.model.clone(),
      deps: host.deps.into_inner(),
      analysis,
      used: AtomicU64::new(self.clock.fetch_add(1, Ordering::Relaxed)),
    });
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.insert(file, entry.clone());
    if cache.len() > 2 * CLOSED_LIMIT {
      Self::evict(ws, &mut cache);
    }
    entry
  }

  /// Drops the least recently used analyses of closed files beyond
  /// [`CLOSED_LIMIT`].
  fn evict(ws: &Workspace, cache: &mut BTreeMap<FileId, Arc<Entry>>) {
    let open = |id: &FileId| ws.get(*id).is_some_and(|f| f.version.is_some());
    let mut closed: Vec<(u64, FileId)> = cache
      .iter()
      .filter(|(id, _)| !open(id))
      .map(|(id, e)| (e.used.load(Ordering::Relaxed), *id))
      .collect();
    if closed.len() <= CLOSED_LIMIT {
      return;
    }
    closed.sort_unstable();
    for (_, id) in &closed[..closed.len() - CLOSED_LIMIT] {
      cache.remove(id);
    }
  }

  /// Forgets the analyses of files no longer in the workspace.
  pub(crate) fn retain(&self, ws: &Workspace) {
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.retain(|&id, e| ws.get(id).is_some_and(|f| Arc::ptr_eq(&f.model, &e.model)));
  }
}

struct WorkspaceHost<'a> {
  ws: &'a Workspace,
  db: &'a Analyses,
  file: FileId,
  deps: RefCell<Vec<Dep>>,
  /// The files being analysed on this thread, so a cycle of modules
  /// across files ends.
  stack: &'a RefCell<Vec<FileId>>,
}

impl Host for WorkspaceHost<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    let found = declaring(self.ws, name, self.file);
    self.deps.borrow_mut().push(Dep::Module(
      name.clone(),
      found.map(|f| (f, self.ws.file(f).model.interface_hash)),
    ));
    let f = found?;
    if self.stack.borrow().contains(&f) {
      return None;
    }
    let entry = self.db.get_within(self.ws, f, self.stack);
    entry
      .analysis
      .modules
      .iter()
      .find(|m| m.data.name() == name)
      .map(|m| m.data.clone())
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    let path = normalize(Path::new(path));
    let open = self.ws.lookup_path(&path);
    self.deps.borrow_mut().push(Dep::File(
      path.clone(),
      open.map(|f| (f, self.ws.file(f).model.interface_hash)),
    ));
    match open {
      Some(f) => Some(self.ws.file(f).model.text.clone()),
      None => std::fs::read_to_string(&path).ok().map(Arc::from),
    }
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    self.ws.package_dirs()
  }
}
