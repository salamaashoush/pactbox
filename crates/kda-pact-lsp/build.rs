//! Embeds the reference's builtin documentation (`docs/builtins`, copied
//! from pact-5 5.4.1, which compiles the same files into its REPL and
//! language server) as a table sorted by page name.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() -> Result<(), Box<dyn Error>> {
  let root = Path::new(&env::var("CARGO_MANIFEST_DIR")?).join("docs/builtins");
  println!("cargo:rerun-if-changed={}", root.display());
  let mut docs: Vec<(String, String, PathBuf)> = Vec::new();
  for category in fs::read_dir(&root)? {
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
          PathBuf::from(format!("{name}/{file_name}")),
        ));
      }
    }
  }
  docs.sort();
  let mut out =
    String::from("/// Page name, category and markdown.\npub(crate) static DOCS: &[(&str, &str, &str)] = &[\n");
  for (stem, category, path) in &docs {
    // Relative to the crate, so the generated code stays valid wherever the
    // crate is built from.
    writeln!(
      out,
      "  ({stem:?}, {category:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/docs/builtins/{}\"))),",
      path.display()
    )?;
  }
  out.push_str("];\n");
  fs::write(Path::new(&env::var("OUT_DIR")?).join("builtin_docs.rs"), out)?;
  Ok(())
}
