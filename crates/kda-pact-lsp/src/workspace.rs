//! Every Pact file the server knows: the open documents at the client's
//! versions and the rest of the workspace folders as on disk, each with its
//! model, and an index of the modules they declare.
//!
//! A file's model is rebuilt whenever its text changes and only then; the
//! module index is updated for that one file. The workspace is a value:
//! requests run on a snapshot (`Arc<Workspace>`) while the main loop
//! applies edits to its own copy, which shares every unchanged file and
//! copies the indexes only when a change touches them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use kda_pact_syntax::ParseOptions;
use kda_pact_target::{TargetId, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI};
use lsp_types::Uri;

use crate::lines::to_u32;
use crate::model::{Def, FileModel, Local, ModName, ModuleDecl, Ref, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FileId(pub(crate) u32);

#[derive(Clone)]
pub(crate) struct File {
  pub(crate) uri: Uri,
  pub(crate) path: Option<PathBuf>,
  /// The client's version while the document is open.
  pub(crate) version: Option<i32>,
  pub(crate) model: Arc<FileModel>,
  pub(crate) origin: Origin,
}

/// Where a file's code comes from, which decides the namespace it is read
/// in and whether it may be edited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Origin {
  /// The namespace the code is written in when no literal `(namespace ...)`
  /// says: a package's, or a deployed module's.
  pub(crate) namespace: Option<String>,
  /// A package's source or a deployed module's code: never edited, and
  /// checked only as what others depend on.
  pub(crate) read_only: bool,
}

impl File {
  /// The name the check pipeline reports under and resolves `load` from.
  pub(crate) fn name(&self) -> String {
    self
      .path
      .as_ref()
      .map_or_else(|| self.uri.as_str().to_owned(), |p| p.to_string_lossy().into_owned())
  }
}

/// What a reference resolves to across the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resolved {
  Local(FileId, u32),
  Def(FileId, u32),
  Module(FileId, u32),
  Native,
  TypeName,
  Namespace,
  /// A keyset name in a string, the file's `keysets` entry.
  Keyset(FileId, u32),
}

#[derive(Clone, Default)]
pub(crate) struct Workspace {
  files: Vec<Option<Arc<File>>>,
  free_ids: Vec<FileId>,
  by_key: Arc<BTreeMap<String, FileId>>,
  /// Module and interface declarations by bare name.
  modules: Arc<BTreeMap<String, Vec<(FileId, u32)>>>,
  /// Inverted index: referenced identifier -> files mentioning it.
  name_files: Arc<BTreeMap<String, Vec<FileId>>>,
  /// Inverted index: keyset string -> files naming it.
  keyset_files: Arc<BTreeMap<String, Vec<FileId>>>,
  /// Inverted index: bare interface name -> implementing `(FileId, module_idx)`.
  impls: Arc<BTreeMap<String, Vec<(FileId, u32)>>>,
  pub(crate) roots: Vec<PathBuf>,
  /// Packages of the projects the roots are in, shown read-only.
  pub(crate) packages: Vec<PackageRoot>,
  /// Package name/namespace -> directory path for `(load "@pkg/...")`.
  package_dirs: Arc<BTreeMap<String, String>>,
  /// Active parser options used to build [`FileModel`]s in this workspace.
  pub(crate) parse_options: ParseOptions,
}

/// A package's sources beside a workspace folder: read, indexed and
/// analysed in the package's namespace, never diagnosed or edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRoot {
  pub dir: PathBuf,
  /// The namespace its sources are written in.
  pub namespace: String,
}

/// Finds the packages of the project a workspace folder belongs to.
pub trait Packages: Send + Sync {
  fn of(&self, folder: &Path) -> Vec<PackageRoot>;
}

fn zk_virtual_uri() -> Option<Uri> {
  ZK_VIRTUAL_URI.parse().ok()
}

fn zk_stdlib_model() -> Arc<FileModel> {
  static MODEL: OnceLock<Arc<FileModel>> = OnceLock::new();
  MODEL
    .get_or_init(|| Arc::new(FileModel::new(Arc::from(ZK_MODULE_SOURCE), false, None)))
    .clone()
}

fn mod_sig_eq(a: &FileModel, b: &FileModel) -> bool {
  a.modules.len() == b.modules.len()
    && a
      .modules
      .iter()
      .zip(&b.modules)
      .all(|(x, y)| x.name.name == y.name.name && x.implements == y.implements)
}

fn ks_names(m: &FileModel) -> Vec<&str> {
  let mut v: Vec<&str> = m.keysets.iter().map(|k| k.name.as_str()).collect();
  v.sort_unstable();
  v.dedup();
  v
}

/// The namespace a file under one of `packages` is written in.
pub(crate) fn package_namespace(packages: &[PackageRoot], path: &Path) -> Option<String> {
  packages
    .iter()
    .find(|p| path.starts_with(&p.dir))
    .map(|p| p.namespace.clone())
}

pub(crate) fn is_pact_file(path: &Path) -> bool {
  path.extension().is_some_and(|e| e == "pact" || e == "repl")
}

/// `.pact` files are programs; anything else is a REPL script.
pub(crate) fn is_script(path: &str) -> bool {
  Path::new(path).extension().is_none_or(|e| e != "pact")
}

pub(crate) fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
  let rest = uri.as_str().strip_prefix("file://")?;
  let rest = rest.find('/').map(|i| &rest[i..])?;
  let bytes = rest.as_bytes();
  let mut out = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == b'%'
      && let Some(b) = rest.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
    {
      out.push(b);
      i += 3;
      continue;
    }
    out.push(bytes[i]);
    i += 1;
  }
  let path = String::from_utf8(out).ok()?;
  // `file:///C:/x` on Windows.
  let path = match path.as_bytes() {
    [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => path[1..].to_owned(),
    _ => path,
  };
  Some(PathBuf::from(path))
}

pub(crate) fn path_to_uri(path: &Path) -> Option<Uri> {
  let text = path.to_str()?.replace('\\', "/");
  let mut out = String::from("file://");
  if !text.starts_with('/') {
    out.push('/');
  }
  for b in text.bytes() {
    if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
      out.push(char::from(b));
    } else {
      let _ = write!(out, "%{b:02X}");
    }
  }
  out.parse().ok()
}

pub(crate) fn key(uri: &Uri) -> String {
  uri_to_path(uri).map_or_else(|| uri.as_str().to_owned(), |p| p.to_string_lossy().into_owned())
}

/// Every `.pact` and `.repl` file under `roots`, sorted, skipping hidden
/// directories and build output.
pub(crate) fn discover(roots: &[PathBuf]) -> Vec<PathBuf> {
  let mut stack: Vec<PathBuf> = roots.to_vec();
  let mut found = Vec::new();
  while let Some(dir) = stack.pop() {
    let Ok(entries) = std::fs::read_dir(&dir) else {
      continue;
    };
    for entry in entries.flatten() {
      let path = entry.path();
      let Ok(kind) = entry.file_type() else { continue };
      let hidden = entry.file_name().to_string_lossy().starts_with('.');
      if kind.is_dir() {
        let skip = hidden || matches!(entry.file_name().to_str(), Some("target" | "node_modules"));
        if !skip {
          stack.push(path);
        }
      } else if kind.is_file() && is_pact_file(&path) {
        found.push(path);
      }
    }
  }
  found.sort();
  found.dedup();
  found
}

/// Reads and models `paths`, split across threads since each file is
/// independent; `progress` sees the count done so far, now and then.
pub(crate) fn read_all(
  paths: &[PathBuf],
  packages: &[PackageRoot],
  parse_options: ParseOptions,
  progress: &(dyn Fn(usize) + Sync),
) -> Vec<(Uri, Arc<FileModel>)> {
  let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
  let chunk = paths.len().div_ceil(threads).max(1);
  let done = std::sync::atomic::AtomicUsize::new(0);
  std::thread::scope(|scope| {
    let workers: Vec<_> = paths
      .chunks(chunk)
      .map(|paths| {
        let done = &done;
        scope.spawn(move || {
          paths
            .iter()
            .filter_map(|path| {
              let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
              if n.is_multiple_of(500) {
                progress(n);
              }
              let uri = path_to_uri(path)?;
              let text = std::fs::read_to_string(path).ok()?;
              let script = is_script(&path.to_string_lossy());
              let namespace = package_namespace(packages, path);
              Some((
                uri,
                Arc::new(FileModel::new_with(Arc::from(text), script, namespace, parse_options)),
              ))
            })
            .collect::<Vec<_>>()
        })
      })
      .collect();
    workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
  })
}

impl Workspace {
  pub(crate) fn file(&self, id: FileId) -> &File {
    self.files[id.0 as usize]
      .as_deref()
      .unwrap_or_else(|| unreachable!("a removed file has no id in use"))
  }

  pub(crate) fn get(&self, id: FileId) -> Option<&File> {
    self.files.get(id.0 as usize).and_then(Option::as_deref)
  }

  pub(crate) fn model(&self, id: FileId) -> &FileModel {
    &self.file(id).model
  }

  pub(crate) fn files(&self) -> impl Iterator<Item = (FileId, &File)> {
    self
      .files
      .iter()
      .enumerate()
      .filter_map(|(i, f)| f.as_deref().map(|f| (FileId(to_u32(i)), f)))
  }

  pub(crate) fn lookup(&self, uri: &Uri) -> Option<FileId> {
    self.by_key.get(&key(uri)).copied()
  }

  /// Whether the file is a package's source or a deployed module's code,
  /// which are never edited.
  pub(crate) fn read_only(&self, id: FileId) -> bool {
    self.file(id).origin.read_only
  }

  /// A file at `uri` is a package's when a package root holds its path, or the
  /// read-only virtual `zk` standard library when `uri` is [`ZK_VIRTUAL_URI`].
  pub(crate) fn origin_of(&self, uri: &Uri) -> Origin {
    if uri.as_str() == ZK_VIRTUAL_URI {
      return Origin {
        namespace: None,
        read_only: true,
      };
    }
    let namespace = uri_to_path(uri).and_then(|p| package_namespace(&self.packages, &p));
    Origin {
      read_only: namespace.is_some(),
      namespace,
    }
  }

  pub(crate) fn lookup_path(&self, path: &Path) -> Option<FileId> {
    self.by_key.get(path.to_string_lossy().as_ref()).copied()
  }

  /// Adds or replaces the text of the file at `uri`. A deployed module's
  /// code stays the module it was registered as when an editor opens it.
  pub(crate) fn set(&mut self, uri: Uri, text: Arc<str>, version: Option<i32>) -> FileId {
    let registered = self
      .lookup(&uri)
      .map(|id| self.file(id))
      .filter(|f| f.origin.read_only && f.path.is_none())
      .map(|f| f.origin.clone());
    let origin = registered.unwrap_or_else(|| self.origin_of(&uri));
    self.set_with(uri, text, version, origin)
  }

  /// Adds the code of a deployed module, read in `namespace` as the chain
  /// installed it, which is never edited.
  pub(crate) fn set_module(&mut self, uri: Uri, text: Arc<str>, version: i32, namespace: Option<String>) -> FileId {
    let origin = Origin {
      namespace,
      read_only: true,
    };
    self.set_with(uri, text, Some(version), origin)
  }

  /// Whether the virtual `zk` standard library module should be present in
  /// this workspace for `target`: true whenever `target` is not `"kadena"` or
  /// any non-virtual workspace file references `zk.*` or target `@model`
  /// directives.
  pub(crate) fn needs_zk_stdlib(&self, target: &TargetId) -> bool {
    target.as_str() != TargetId::KADENA
      || self
        .files()
        .any(|(_, f)| f.uri.as_str() != ZK_VIRTUAL_URI && (f.model.uses_zk || f.model.has_target_directives))
  }

  /// Whether [`Self::sync_zk_stdlib`] would mutate the workspace.
  pub(crate) fn zk_stdlib_out_of_sync(&self, target: &TargetId) -> bool {
    let Some(uri) = zk_virtual_uri() else {
      return false;
    };
    let present = self.lookup(&uri);
    if self.needs_zk_stdlib(target) {
      present.is_none()
    } else {
      present.is_some_and(|id| self.file(id).version.is_none())
    }
  }

  /// Injects or removes the read-only virtual `zk` module at
  /// [`ZK_VIRTUAL_URI`] containing [`ZK_MODULE_SOURCE`] so lowering,
  /// typechecking, hover, completion, and go-to-definition resolve `zk.*`
  /// uniformly without emitting diagnostics on the virtual file itself.
  pub(crate) fn sync_zk_stdlib(&mut self, target: &TargetId) -> bool {
    let Some(uri) = zk_virtual_uri() else {
      return false;
    };
    if self.needs_zk_stdlib(target) {
      if self.lookup(&uri).is_some() {
        return false;
      }
      let origin = Origin {
        namespace: None,
        read_only: true,
      };
      self.insert(uri, zk_stdlib_model(), None, origin);
      true
    } else if let Some(id) = self.lookup(&uri)
      && self.file(id).version.is_none()
    {
      self.remove(id);
      true
    } else {
      false
    }
  }

  /// Updates the active [`ParseOptions`] and rebuilds all non-virtual file
  /// models when the options changed.
  pub(crate) fn set_parse_options(&mut self, options: ParseOptions) -> bool {
    if self.parse_options == options {
      return false;
    }
    self.parse_options = options;
    let to_rebuild: Vec<(Uri, Arc<str>, Option<i32>, Origin)> = self
      .files()
      .filter(|(_, f)| f.uri.as_str() != ZK_VIRTUAL_URI && f.model.parse_options != options)
      .map(|(_, f)| (f.uri.clone(), f.model.text.clone(), f.version, f.origin.clone()))
      .collect();
    for (uri, text, version, origin) in to_rebuild {
      self.set_with(uri, text, version, origin);
    }
    true
  }

  fn set_with(&mut self, uri: Uri, text: Arc<str>, version: Option<i32>, origin: Origin) -> FileId {
    let model = FileModel::new_with(
      text,
      is_script(&key(&uri)),
      origin.namespace.clone(),
      self.parse_options,
    );
    self.insert(uri, Arc::new(model), version, origin)
  }

  pub(crate) fn insert(&mut self, uri: Uri, model: Arc<FileModel>, version: Option<i32>, origin: Origin) -> FileId {
    let path = uri_to_path(&uri);
    let k = key(&uri);
    let id = if let Some(&id) = self.by_key.get(&k) {
      id
    } else if let Some(reused) = self.free_ids.pop() {
      Arc::make_mut(&mut self.by_key).insert(k, reused);
      reused
    } else {
      let id = FileId(to_u32(self.files.len()));
      self.files.push(None);
      Arc::make_mut(&mut self.by_key).insert(k, id);
      id
    };
    let old = self.files[id.0 as usize].as_ref().map(|f| f.model.clone());
    self.reindex_file(id, old.as_deref(), &model);
    self.files[id.0 as usize] = Some(Arc::new(File {
      uri,
      path,
      version,
      model,
      origin,
    }));
    id
  }

  /// Rebuilds `package_dirs` from `self.packages` for `(load "@pkg/...")`.
  pub(crate) fn sync_package_dirs(&mut self) {
    let mut dirs = BTreeMap::new();
    for p in &self.packages {
      let dir = p.dir.to_string_lossy().into_owned();
      dirs.entry(p.namespace.clone()).or_insert_with(|| dir.clone());
      if let Some(stem) = p.dir.file_name().and_then(|s| s.to_str()) {
        dirs.entry(stem.to_owned()).or_insert(dir);
      }
    }
    self.package_dirs = Arc::new(dirs);
  }

  pub(crate) fn package_dirs(&self) -> &BTreeMap<String, String> {
    &self.package_dirs
  }

  pub(crate) fn file_count(&self) -> usize {
    self.files.iter().filter(|f| f.is_some()).count()
  }

  /// Marks an open document closed, keeping its text until the disk's
  /// replaces it.
  pub(crate) fn set_closed(&mut self, id: FileId) {
    if let Some(f) = &mut self.files[id.0 as usize] {
      Arc::make_mut(f).version = None;
    }
  }

  pub(crate) fn remove(&mut self, id: FileId) {
    if let Some(old) = self.files[id.0 as usize].as_ref().map(|f| f.model.clone()) {
      self.unindex_model(id, &old);
    }
    if let Some(f) = self.files[id.0 as usize].take() {
      Arc::make_mut(&mut self.by_key).remove(&key(&f.uri));
      self.free_ids.push(id);
    }
  }

  fn reindex_file(&mut self, id: FileId, old: Option<&FileModel>, new: &FileModel) {
    let same_modules = old.is_some_and(|o| mod_sig_eq(o, new));
    if !same_modules {
      if let Some(o) = old {
        self.unindex_modules(id, o);
      }
      if !new.modules.is_empty() {
        let mod_idx = Arc::make_mut(&mut self.modules);
        let impl_idx = Arc::make_mut(&mut self.impls);
        for (i, m) in new.modules.iter().enumerate() {
          let idx = to_u32(i);
          mod_idx.entry(m.name.name.clone()).or_default().push((id, idx));
          for (iface, _) in &m.implements {
            impl_idx.entry(iface.name.clone()).or_default().push((id, idx));
          }
        }
      }
    }

    let same_names = old.is_some_and(|o| o.names == new.names);
    if !same_names {
      let idx = Arc::make_mut(&mut self.name_files);
      if let Some(o) = old {
        for name in &o.names {
          if let Some(files) = idx.get_mut(&**name) {
            files.retain(|&f| f != id);
            if files.is_empty() {
              idx.remove(&**name);
            }
          }
        }
      }
      for name in &new.names {
        let entry = idx.entry(name.to_string()).or_default();
        if entry.last().copied() != Some(id) {
          entry.push(id);
        }
      }
    }

    let same_keysets = old.is_some_and(|o| ks_names(o) == ks_names(new));
    if !same_keysets {
      let idx = Arc::make_mut(&mut self.keyset_files);
      if let Some(o) = old {
        for name in ks_names(o) {
          if let Some(files) = idx.get_mut(name) {
            files.retain(|&f| f != id);
            if files.is_empty() {
              idx.remove(name);
            }
          }
        }
      }
      for name in ks_names(new) {
        let entry = idx.entry(name.to_owned()).or_default();
        if entry.last().copied() != Some(id) {
          entry.push(id);
        }
      }
    }
  }

  fn unindex_modules(&mut self, id: FileId, old: &FileModel) {
    if old.modules.is_empty() {
      return;
    }
    let mod_idx = Arc::make_mut(&mut self.modules);
    let impl_idx = Arc::make_mut(&mut self.impls);
    for m in &old.modules {
      if let Some(entries) = mod_idx.get_mut(&m.name.name) {
        entries.retain(|&(file, _)| file != id);
        if entries.is_empty() {
          mod_idx.remove(&m.name.name);
        }
      }
      for (iface, _) in &m.implements {
        if let Some(entries) = impl_idx.get_mut(&iface.name) {
          entries.retain(|&(file, _)| file != id);
          if entries.is_empty() {
            impl_idx.remove(&iface.name);
          }
        }
      }
    }
  }

  fn unindex_model(&mut self, id: FileId, old: &FileModel) {
    self.unindex_modules(id, old);
    if !old.names.is_empty() {
      let idx = Arc::make_mut(&mut self.name_files);
      for name in &old.names {
        if let Some(files) = idx.get_mut(&**name) {
          files.retain(|&f| f != id);
          if files.is_empty() {
            idx.remove(&**name);
          }
        }
      }
    }
    if !old.keysets.is_empty() {
      let idx = Arc::make_mut(&mut self.keyset_files);
      for k in &old.keysets {
        if let Some(files) = idx.get_mut(&k.name) {
          files.retain(|&f| f != id);
          if files.is_empty() {
            idx.remove(&k.name);
          }
        }
      }
    }
  }

  /// The files that refer to anything named `name` (O(1) inverted index lookup).
  pub(crate) fn mentioning(&self, name: &str) -> &[FileId] {
    self.name_files.get(name).map_or(&[], Vec::as_slice)
  }

  /// Every module implementing an interface with bare name `iface_name`.
  pub(crate) fn implementors(&self, iface_name: &str) -> &[(FileId, u32)] {
    self.impls.get(iface_name).map_or(&[], Vec::as_slice)
  }

  /// Reads the file at `path` from disk unless it is open.
  pub(crate) fn load_from_disk(&mut self, path: &Path) {
    if self.lookup_path(path).is_some_and(|id| self.file(id).version.is_some()) {
      return;
    }
    let Some(uri) = path_to_uri(path) else { return };
    match std::fs::read_to_string(path) {
      Ok(text) => {
        self.set(uri, Arc::from(text), None);
      },
      Err(_) => {
        if let Some(id) = self.lookup_path(path) {
          self.remove(id);
        }
      },
    }
  }

  pub(crate) fn module_decl(&self, file: FileId, module: u32) -> &ModuleDecl {
    &self.model(file).modules[module as usize]
  }

  pub(crate) fn def(&self, file: FileId, def: u32) -> &Def {
    &self.model(file).defs[def as usize]
  }

  pub(crate) fn local(&self, file: FileId, local: u32) -> &Local {
    &self.model(file).locals[local as usize]
  }

  /// Every declaration of a module named `name`, in any namespace.
  pub(crate) fn modules_named(&self, name: &str) -> &[(FileId, u32)] {
    self.modules.get(name).map_or(&[], Vec::as_slice)
  }

  pub(crate) fn all_modules(&self) -> impl Iterator<Item = (FileId, u32)> + '_ {
    self.modules.values().flatten().copied()
  }

  /// The declaration `name` refers to from `from`: one in the same
  /// namespace if it names one, preferring the file itself, then the
  /// first by path.
  pub(crate) fn find_module(&self, from: FileId, name: &ModName) -> Option<(FileId, u32)> {
    let candidates = self.modules_named(&name.name);
    let matches =
      |&&(f, m): &&(FileId, u32)| name.namespace.is_none() || self.module_decl(f, m).name.namespace == name.namespace;
    candidates
      .iter()
      .filter(matches)
      .find(|(f, _)| *f == from)
      .or_else(|| {
        candidates.iter().filter(matches).min_by_key(|&&(f, _)| {
          let uri = self.file(f).uri.as_str();
          (uri == ZK_VIRTUAL_URI, uri)
        })
      })
      .copied()
  }

  /// `module.name`: a member of the module, or failing that the module
  /// `name` in the namespace `module`.
  pub(crate) fn member(&self, from: FileId, module: &ModName, name: &str) -> Option<Resolved> {
    if let Some((f, m)) = self.find_module(from, module)
      && let Some(d) = self.model(f).def_in(Some(m), name)
    {
      return Some(Resolved::Def(f, d));
    }
    if module.namespace.is_none() {
      let as_module = ModName {
        namespace: Some(module.name.clone()),
        name: name.to_owned(),
      };
      if let Some((f, m)) = self.find_module(from, &as_module) {
        return Some(Resolved::Module(f, m));
      }
    }
    None
  }

  /// What the bare name `name` means at `at` in `file`, outside any
  /// local scope: the module's own member, the script's definition, an
  /// import, or a module.
  pub(crate) fn lookup_name(&self, file: FileId, at: u32, name: &str) -> Option<Resolved> {
    let model = self.model(file);
    let module = model.module_at(at);
    if let Some(d) = module.and_then(|m| model.def_in(Some(m), name)) {
      return Some(Resolved::Def(file, d));
    }
    if let Some(d) = model.def_in(None, name) {
      return Some(Resolved::Def(file, d));
    }
    self.global(file, module, name, at)
  }

  /// A bare name that is neither local nor the module's own: an import of
  /// the enclosing module, a top-level import before it, a module declared or
  /// loaded earlier in the file (for top-level code), or a module.
  pub(crate) fn global(&self, file: FileId, owner: Option<u32>, name: &str, at: u32) -> Option<Resolved> {
    let model = self.model(file);
    let imported = |u: &&crate::model::UseDecl| u.imports.as_ref().is_none_or(|i| i.iter().any(|n| n.name == name));
    let in_module = model.uses.iter().rev().filter(|u| owner.is_some() && u.owner == owner);
    let top = model.uses.iter().rev().filter(|u| u.owner.is_none() && u.at < at);
    for u in in_module.chain(top).filter(imported) {
      if let Some((f, m)) = self.find_module(file, &u.module)
        && let Some(d) = self.model(f).def_in(Some(m), name)
      {
        return Some(Resolved::Def(f, d));
      }
    }
    if owner.is_none() {
      // Top-level code sees members of modules defined earlier in this file
      // (as the VM binds them after installing the module).
      for (i, m) in model.modules.iter().enumerate().rev() {
        if m.span.start < at
          && let Some(d) = model.def_in(Some(to_u32(i)), name)
        {
          return Some(Resolved::Def(file, d));
        }
      }
      // Top-level code in a script also sees definitions from earlier `(load ...)`.
      if model.script {
        let mut visited = vec![file];
        if let Some(res) = self.lookup_loaded(file, name, Some(at), &mut visited) {
          return Some(res);
        }
      }
    }
    let module = ModName {
      namespace: None,
      name: name.to_owned(),
    };
    self.find_module(file, &module).map(|(f, m)| Resolved::Module(f, m))
  }

  /// Resolves a bare top-level name `name` through files loaded by `file`
  /// before `before` (or anywhere in `file` when `before` is `None`).
  fn lookup_loaded(
    &self,
    file: FileId,
    name: &str,
    before: Option<u32>,
    visited: &mut Vec<FileId>,
  ) -> Option<Resolved> {
    let model = self.model(file);
    for (span, raw_path) in model.loads.iter().rev() {
      if let Some(at) = before
        && span.start >= at
      {
        continue;
      }
      let target = crate::navigation::load_target(self, file, raw_path);
      let Some(loaded) = self.lookup_path(&target) else {
        continue;
      };
      if visited.contains(&loaded) {
        continue;
      }
      visited.push(loaded);
      let lm = self.model(loaded);
      if let Some(d) = lm.def_in(None, name) {
        return Some(Resolved::Def(loaded, d));
      }
      for (i, _) in lm.modules.iter().enumerate().rev() {
        if let Some(d) = lm.def_in(Some(to_u32(i)), name) {
          return Some(Resolved::Def(loaded, d));
        }
      }
      for u in lm.uses.iter().rev().filter(|u| u.owner.is_none()) {
        let ok = u.imports.as_ref().is_none_or(|i| i.iter().any(|n| n.name == name));
        if ok
          && let Some((f, m)) = self.find_module(loaded, &u.module)
          && let Some(d) = self.model(f).def_in(Some(m), name)
        {
          return Some(Resolved::Def(f, d));
        }
      }
      if let Some(res) = self.lookup_loaded(loaded, name, None, visited) {
        return Some(res);
      }
    }
    None
  }

  /// Whether an earlier `use`, `load`, or broken `use` form in scope could
  /// supply bare `name` at `at`, so flagging `name` as undefined would risk a
  /// false positive.
  pub(crate) fn has_unresolved_import_for(&self, file: FileId, owner: Option<u32>, name: &str, at: u32) -> bool {
    let model = self.model(file);
    let in_module = model.uses.iter().filter(|u| owner.is_some() && u.owner == owner);
    let top = model.uses.iter().filter(|u| u.owner.is_none() && u.at < at);
    for u in in_module.chain(top) {
      let covers = u.imports.as_ref().is_none_or(|i| i.iter().any(|n| n.name == name));
      if covers && self.find_module(file, &u.module).is_none() {
        return true;
      }
    }
    // Check for an unparsed `use` keyword (inside a syntax error) before `at`.
    let tokens = &model.parse.tokens;
    for i in 0..tokens.len() {
      let start = tokens.starts[i];
      if start >= at {
        break;
      }
      if tokens.kinds[i] == kda_pact_syntax::SyntaxKind::UseKw
        && !model.uses.iter().any(|u| u.span.start <= start && start < u.span.end)
      {
        return true;
      }
    }
    if owner.is_none() && model.script {
      let mut visited = vec![file];
      if self.has_unresolved_load(file, Some(at), &mut visited) {
        return true;
      }
    }
    false
  }

  fn has_unresolved_load(&self, file: FileId, before: Option<u32>, visited: &mut Vec<FileId>) -> bool {
    let model = self.model(file);
    for (span, raw_path) in &model.loads {
      if let Some(at) = before
        && span.start >= at
      {
        continue;
      }
      let target = crate::navigation::load_target(self, file, raw_path);
      let Some(loaded) = self.lookup_path(&target) else {
        return true;
      };
      if visited.contains(&loaded) {
        continue;
      }
      visited.push(loaded);
      let lm = self.model(loaded);
      if lm
        .uses
        .iter()
        .any(|u| u.owner.is_none() && u.imports.is_none() && self.find_module(loaded, &u.module).is_none())
      {
        return true;
      }
      if self.has_unresolved_load(loaded, None, visited) {
        return true;
      }
    }
    false
  }

  pub(crate) fn resolve(&self, file: FileId, r: &Ref) -> Option<Resolved> {
    let model = self.model(file);
    let text = model.slice(&r.span);
    match &r.target {
      Target::Local(l) => Some(Resolved::Local(file, *l)),
      Target::Def(d) => Some(Resolved::Def(file, *d)),
      Target::Native => Some(Resolved::Native),
      Target::TypeName => Some(Resolved::TypeName),
      Target::Namespace => Some(Resolved::Namespace),
      Target::Module(m) => self.find_module(file, m).map(|(f, i)| Resolved::Module(f, i)),
      Target::Member(m) => self.member(file, m, text),
      Target::Global { owner } => self.global(file, *owner, text, r.span.start),
      Target::Dynamic(l) => model.locals[*l as usize]
        .interfaces
        .iter()
        .find_map(|i| self.member(file, i, text)),
    }
  }

  /// What the token at `offset` declares or refers to.
  pub(crate) fn symbol_at(&self, file: FileId, offset: u32) -> Option<Resolved> {
    let model = self.model(file);
    if let Some(r) = model.ref_at(offset) {
      return self.resolve(file, r);
    }
    if let Some(d) = model.def_named_at(offset) {
      return Some(Resolved::Def(file, d));
    }
    if let Some(l) = model.local_named_at(offset) {
      return Some(Resolved::Local(file, l));
    }
    if let Some(k) = model
      .keysets
      .iter()
      .position(|k| k.span.start <= offset && offset < k.span.end)
    {
      return Some(Resolved::Keyset(file, to_u32(k)));
    }
    model.module_named_at(offset).map(|m| Resolved::Module(file, m))
  }

  /// Every string naming the keyset `name`, definitions first (O(1) inverted index).
  pub(crate) fn keyset_refs(&self, name: &str) -> Vec<(FileId, u32)> {
    let mut out: Vec<(bool, FileId, u32)> = Vec::new();
    let files = self.keyset_files.get(name).map_or(&[][..], Vec::as_slice);
    for &id in files {
      let model = self.model(id);
      for (i, k) in model.keysets.iter().enumerate() {
        if k.name == name {
          out.push((!k.define, id, to_u32(i)));
        }
      }
    }
    out.sort_unstable();
    out.into_iter().map(|(_, f, k)| (f, k)).collect()
  }

  /// Every reference to `symbol` inside `file` alone (zero workspace scan).
  pub(crate) fn references_in_file(
    &self,
    file: FileId,
    symbol: Resolved,
    declaration: bool,
  ) -> Vec<crate::model::Span> {
    let mut out = Vec::new();
    let name = match symbol {
      Resolved::Local(f, l) => {
        if f != file {
          return out;
        }
        let local = self.local(f, l);
        if declaration {
          out.push(local.span.clone());
        }
        local.name.as_str()
      },
      Resolved::Def(f, d) => {
        let def = self.def(f, d);
        if declaration && f == file {
          out.push(def.name_span.clone());
        }
        def.name.as_str()
      },
      Resolved::Module(f, m) => {
        let decl = self.module_decl(f, m);
        if declaration && f == file {
          out.push(decl.name_span.clone());
        }
        decl.name.name.as_str()
      },
      Resolved::Keyset(f, k) => {
        let name = &self.model(f).keysets[k as usize].name;
        for ks in &self.model(file).keysets {
          if ks.name == *name && (declaration || !ks.define) {
            out.push(ks.span.clone());
          }
        }
        return out;
      },
      Resolved::Native | Resolved::TypeName | Resolved::Namespace => return out,
    };
    let model = self.model(file);
    if !model.mentions(name) {
      return out;
    }
    for r in &model.refs {
      if model.slice(&r.span) == name && self.resolve(file, r) == Some(symbol) {
        out.push(r.span.clone());
      }
    }
    out
  }

  /// Every reference to `symbol` in the workspace, by file, the
  /// declaration first when asked for.
  pub(crate) fn references(&self, symbol: Resolved, declaration: bool) -> Vec<(FileId, crate::model::Span)> {
    self.references_cancellable(symbol, declaration, &|| false)
  }

  /// Like [`Self::references`], returning early if `cancelled()` becomes true.
  pub(crate) fn references_cancellable(
    &self,
    symbol: Resolved,
    declaration: bool,
    cancelled: &dyn Fn() -> bool,
  ) -> Vec<(FileId, crate::model::Span)> {
    let mut out = Vec::new();
    let single_file;
    let (name, files): (&str, &[FileId]) = match symbol {
      Resolved::Local(f, l) => {
        let local = self.local(f, l);
        if declaration {
          out.push((f, local.span.clone()));
        }
        single_file = [f];
        (&local.name, &single_file)
      },
      Resolved::Def(f, d) => {
        let def = self.def(f, d);
        if declaration {
          out.push((f, def.name_span.clone()));
        }
        (&def.name, self.mentioning(&def.name))
      },
      Resolved::Module(f, m) => {
        let decl = self.module_decl(f, m);
        if declaration {
          out.push((f, decl.name_span.clone()));
        }
        (&decl.name.name, self.mentioning(&decl.name.name))
      },
      Resolved::Keyset(f, k) => {
        let name = &self.model(f).keysets[k as usize].name;
        for (file, i) in self.keyset_refs(name) {
          if cancelled() {
            return Vec::new();
          }
          let k = &self.model(file).keysets[i as usize];
          if declaration || !k.define {
            out.push((file, k.span.clone()));
          }
        }
        return out;
      },
      Resolved::Native | Resolved::TypeName | Resolved::Namespace => return out,
    };
    for &file in files {
      if cancelled() {
        return Vec::new();
      }
      let model = self.model(file);
      for r in &model.refs {
        if model.slice(&r.span) == name && self.resolve(file, r) == Some(symbol) {
          out.push((file, r.span.clone()));
        }
      }
    }
    out
  }
}
