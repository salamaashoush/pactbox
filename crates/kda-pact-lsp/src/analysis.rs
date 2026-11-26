//! The check pipeline's analysis of each file (`kda_pact_repl::check`),
//! computed on demand and cached until something it read changes.
//!
//! A file's analysis reads more than its own text: the files it `load`s
//! and the modules of other workspace files it uses. Each analysis records
//! what it read, and stays valid while every one of those is still the
//! same model, so an edit re-analyses the edited file and exactly the
//! files that depend on it, and nothing else.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_ir::ModuleData;
use kda_pact_repl::check::{Analysis, AnalyzedModule, Host, analyze};
use kda_pact_value::ModuleName;

use crate::model::{FileModel, ModName};
use crate::workspace::{FileId, Workspace};

enum Dep {
  /// A file read through `load`, and its model if the workspace had it.
  File(PathBuf, Option<Arc<FileModel>>),
  /// A module the host was asked for, and the file that declared it.
  Module(ModuleName, Option<(FileId, Arc<FileModel>)>),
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

#[derive(Default)]
pub(crate) struct Analyses {
  cache: Mutex<BTreeMap<FileId, Arc<Entry>>>,
  clock: AtomicU64,
}

fn same(a: Option<&Arc<FileModel>>, b: Option<&Arc<FileModel>>) -> bool {
  match (a, b) {
    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
    (None, None) => true,
    _ => false,
  }
}

/// `a/./b/../c` as `a/c`, so a path a `load` builds finds the workspace's
/// copy of the file.
pub(crate) fn normalize(path: &Path) -> PathBuf {
  let mut out = PathBuf::new();
  for c in path.components() {
    match c {
      Component::CurDir => {},
      Component::ParentDir => {
        if !out.pop() {
          out.push("..");
        }
      },
      c => out.push(c),
    }
  }
  out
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
  fn valid(ws: &Workspace, file: FileId, entry: &Entry) -> bool {
    Arc::ptr_eq(&entry.model, &ws.file(file).model)
      && entry.deps.iter().all(|d| match d {
        Dep::File(path, model) => same(ws.lookup_path(path).map(|f| &ws.file(f).model), model.as_ref()),
        Dep::Module(name, found) => {
          let now = declaring(ws, name, file);
          match (now, found) {
            (Some(f), Some((g, model))) => f == *g && Arc::ptr_eq(&ws.file(f).model, model),
            (None, None) => true,
            _ => false,
          }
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
    stack.borrow_mut().push(file);
    let f = ws.file(file);
    let host = WorkspaceHost {
      ws,
      db: self,
      file,
      deps: RefCell::new(Vec::new()),
      stack,
    };
    let analysis = analyze(&f.name(), &f.model.text, &host);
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
      found.map(|f| (f, self.ws.file(f).model.clone())),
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
    self
      .deps
      .borrow_mut()
      .push(Dep::File(path.clone(), open.map(|f| self.ws.file(f).model.clone())));
    match open {
      Some(f) => Some(self.ws.file(f).model.text.clone()),
      None => std::fs::read_to_string(&path).ok().map(Arc::from),
    }
  }
}
