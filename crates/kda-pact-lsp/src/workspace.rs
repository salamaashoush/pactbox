//! Every Pact file the server knows: the open documents at the client's
//! versions and the rest of the workspace folders as on disk, each with its
//! model, and an index of the modules they declare.
//!
//! A file's model is rebuilt whenever its text changes and only then, so
//! the analysis of a document is cached per version; the module index is
//! updated for that one file.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lsp_types::Uri;

use crate::lines::to_u32;
use crate::model::{Def, FileModel, Local, ModName, ModuleDecl, Ref, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FileId(pub(crate) u32);

pub(crate) struct File {
  pub(crate) uri: Uri,
  pub(crate) path: Option<PathBuf>,
  /// The client's version while the document is open.
  pub(crate) version: Option<i32>,
  pub(crate) model: Arc<FileModel>,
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
}

#[derive(Default)]
pub(crate) struct Workspace {
  files: Vec<Option<File>>,
  by_key: BTreeMap<String, FileId>,
  /// Module and interface declarations by bare name.
  modules: BTreeMap<String, Vec<(FileId, u32)>>,
  pub(crate) roots: Vec<PathBuf>,
}

pub(crate) fn is_pact_file(path: &Path) -> bool {
  path.extension().is_some_and(|e| e == "pact" || e == "repl")
}

/// `.pact` files are programs; anything else is a REPL script.
fn is_script(path: &str) -> bool {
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

fn key(uri: &Uri) -> String {
  uri_to_path(uri).map_or_else(|| uri.as_str().to_owned(), |p| p.to_string_lossy().into_owned())
}

impl Workspace {
  pub(crate) fn file(&self, id: FileId) -> &File {
    self.files[id.0 as usize]
      .as_ref()
      .unwrap_or_else(|| unreachable!("a removed file has no id in use"))
  }

  pub(crate) fn model(&self, id: FileId) -> &FileModel {
    &self.file(id).model
  }

  pub(crate) fn files(&self) -> impl Iterator<Item = (FileId, &File)> {
    self
      .files
      .iter()
      .enumerate()
      .filter_map(|(i, f)| f.as_ref().map(|f| (FileId(to_u32(i)), f)))
  }

  pub(crate) fn lookup(&self, uri: &Uri) -> Option<FileId> {
    self.by_key.get(&key(uri)).copied()
  }

  pub(crate) fn lookup_path(&self, path: &Path) -> Option<FileId> {
    self.by_key.get(path.to_string_lossy().as_ref()).copied()
  }

  /// Adds or replaces the text of the file at `uri`.
  pub(crate) fn set(&mut self, uri: Uri, text: Arc<str>, version: Option<i32>) -> FileId {
    let model = FileModel::new(text, is_script(&key(&uri)));
    self.insert(uri, Arc::new(model), version)
  }

  fn insert(&mut self, uri: Uri, model: Arc<FileModel>, version: Option<i32>) -> FileId {
    let path = uri_to_path(&uri);
    let k = key(&uri);
    let id = if let Some(&id) = self.by_key.get(&k) {
      self.unindex(id);
      id
    } else {
      let id = FileId(to_u32(self.files.len()));
      self.files.push(None);
      self.by_key.insert(k, id);
      id
    };
    for (i, m) in model.modules.iter().enumerate() {
      self
        .modules
        .entry(m.name.name.clone())
        .or_default()
        .push((id, to_u32(i)));
    }
    self.files[id.0 as usize] = Some(File {
      uri,
      path,
      version,
      model,
    });
    id
  }

  pub(crate) fn remove(&mut self, id: FileId) {
    self.unindex(id);
    if let Some(f) = self.files[id.0 as usize].take() {
      self.by_key.remove(&key(&f.uri));
    }
  }

  fn unindex(&mut self, id: FileId) {
    let Some(f) = &self.files[id.0 as usize] else { return };
    for m in &f.model.modules {
      if let Some(entries) = self.modules.get_mut(&m.name.name) {
        entries.retain(|&(file, _)| file != id);
        if entries.is_empty() {
          self.modules.remove(&m.name.name);
        }
      }
    }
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

  /// Every `.pact` and `.repl` file under the roots.
  pub(crate) fn scan(&mut self) {
    let mut stack: Vec<PathBuf> = self.roots.clone();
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
    found.retain(|p| self.lookup_path(p).is_none_or(|id| self.file(id).version.is_none()));
    found.sort();
    // Reading and modelling are per file, so a large workspace is split
    // across threads and only the index is built on this one.
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let chunk = found.len().div_ceil(threads).max(1);
    let models: Vec<(Uri, Arc<FileModel>)> = std::thread::scope(|scope| {
      let workers: Vec<_> = found
        .chunks(chunk)
        .map(|paths| {
          scope.spawn(move || {
            paths
              .iter()
              .filter_map(|path| {
                let uri = path_to_uri(path)?;
                let text = std::fs::read_to_string(path).ok()?;
                let script = is_script(&path.to_string_lossy());
                Some((uri, Arc::new(FileModel::new(Arc::from(text), script))))
              })
              .collect::<Vec<_>>()
          })
        })
        .collect();
      workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    for (uri, model) in models {
      self.insert(uri, model, None);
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
        candidates
          .iter()
          .filter(matches)
          .min_by(|a, b| self.file(a.0).uri.as_str().cmp(self.file(b.0).uri.as_str()))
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

  /// A bare name that is neither local nor the module's own: an import of
  /// the enclosing module, a top-level import before it, or a module.
  fn global(&self, file: FileId, owner: Option<u32>, name: &str, at: u32) -> Option<Resolved> {
    let model = self.model(file);
    let imported = |u: &&crate::model::UseDecl| u.imports.as_ref().is_none_or(|i| i.iter().any(|n| n == name));
    let in_module = model.uses.iter().rev().filter(|u| owner.is_some() && u.owner == owner);
    let top = model.uses.iter().rev().filter(|u| u.owner.is_none() && u.at < at);
    for u in in_module.chain(top).filter(imported) {
      if let Some((f, m)) = self.find_module(file, &u.module)
        && let Some(d) = self.model(f).def_in(Some(m), name)
      {
        return Some(Resolved::Def(f, d));
      }
    }
    let module = ModName {
      namespace: None,
      name: name.to_owned(),
    };
    self.find_module(file, &module).map(|(f, m)| Resolved::Module(f, m))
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
    model.module_named_at(offset).map(|m| Resolved::Module(file, m))
  }

  /// Every reference to `symbol` in the workspace, by file, the
  /// declaration first when asked for.
  pub(crate) fn references(&self, symbol: Resolved, declaration: bool) -> Vec<(FileId, crate::model::Span)> {
    let mut out = Vec::new();
    let (name, files): (&str, Vec<FileId>) = match symbol {
      Resolved::Local(f, l) => {
        let local = self.local(f, l);
        if declaration {
          out.push((f, local.span.clone()));
        }
        (&local.name, vec![f])
      },
      Resolved::Def(f, d) => {
        let def = self.def(f, d);
        if declaration {
          out.push((f, def.name_span.clone()));
        }
        (&def.name, self.files().map(|(id, _)| id).collect())
      },
      Resolved::Module(f, m) => {
        let decl = self.module_decl(f, m);
        if declaration {
          out.push((f, decl.name_span.clone()));
        }
        (&decl.name.name, self.files().map(|(id, _)| id).collect())
      },
      Resolved::Native | Resolved::TypeName | Resolved::Namespace => return out,
    };
    for file in files {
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
