//! Embeds the reference's builtin documentation (`docs/builtins`, copied
//! from pact-5 5.4.1, which compiles the same files into its REPL and
//! language server) and the pages of the natives the reference lacks
//! (`docs/extensions`, laid out the same way) as one table sorted by page
//! name. The two stay apart so the copy can be checked against the
//! reference page for page.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() -> Result<(), Box<dyn Error>> {
  let mut docs: Vec<(String, String, PathBuf)> = Vec::new();
  pages("builtins", &mut docs)?;
  let reference = docs.len();
  pages("extensions", &mut docs)?;
  if let Some(page) = docs[reference..]
    .iter()
    .find(|e| docs[..reference].iter().any(|r| r.0 == e.0))
  {
    return Err(format!("{} documents a native the reference documents", page.2.display()).into());
  }
  docs.sort();
  table(&docs)
}

fn pages(root: &str, docs: &mut Vec<(String, String, PathBuf)>) -> Result<(), Box<dyn Error>> {
  let dir = Path::new(&env::var("CARGO_MANIFEST_DIR")?).join("docs").join(root);
  println!("cargo:rerun-if-changed={}", dir.display());
  for category in fs::read_dir(&dir)? {
    let category = category?.path();
    let Some(name) = category.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
      continue;
    };
    if !category.is_dir() {
      continue;
    }
    for file in fs::read_dir(&category)? {
      let file = file?.path();
      if file.extension().is_some_and(|e| e == "md")
        && let Some(stem) = file.file_stem().and_then(|s| s.to_str())
      {
        let file_name = file.file_name().and_then(|f| f.to_str()).unwrap_or(stem).to_owned();
        docs.push((
          stem.to_owned(),
          name.clone(),
          PathBuf::from(format!("{root}/{name}/{file_name}")),
        ));
      }
    }
  }
  Ok(())
}

fn table(docs: &[(String, String, PathBuf)]) -> Result<(), Box<dyn Error>> {
  let mut out =
    String::from("/// Page name, category and markdown.\npub(crate) static DOCS: &[(&str, &str, &str)] = &[\n");
  for (stem, category, path) in docs {
    // Relative to the crate, so the generated code stays valid wherever the
    // crate is built from.
    writeln!(
      out,
      "  ({stem:?}, {category:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/docs/{}\"))),",
      path.display()
    )?;
  }
  out.push_str("];\n");
  fs::write(Path::new(&env::var("OUT_DIR")?).join("builtin_docs.rs"), out)?;
  Ok(())
}
