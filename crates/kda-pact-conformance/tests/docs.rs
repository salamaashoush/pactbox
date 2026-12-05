//! The reference's `DocsTests` checks every native has a page under its
//! `docs/builtins`. The REPL embeds a copy of those pages
//! (`kda-pact-repl`, `docs/builtins`; the language server's unit tests
//! check every native has one); here the copy must be the reference's, page
//! for page.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::path::Path;

  fn pages(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for category in std::fs::read_dir(root).unwrap() {
      let category = category.unwrap().path();
      if !category.is_dir() {
        continue;
      }
      for page in std::fs::read_dir(&category).unwrap() {
        let page = page.unwrap().path();
        let name = page.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        out.insert(name, std::fs::read_to_string(&page).unwrap());
      }
    }
    out
  }

  #[test]
  fn builtin_docs_are_the_references() {
    let Some(refs) = kda_pact_conformance::refs("builtin_docs_are_the_references") else {
      return;
    };
    let ours = pages(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../kda-pact-repl/docs/builtins"));
    let theirs = pages(&refs.join("pact-5/docs/builtins"));
    assert_eq!(ours.keys().collect::<Vec<_>>(), theirs.keys().collect::<Vec<_>>());
    for (name, text) in &theirs {
      assert!(ours[name] == *text, "{name} differs");
    }
  }
}
