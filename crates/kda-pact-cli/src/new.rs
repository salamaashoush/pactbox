//! `pact new`: a project directory from `kda-pact-project`'s scaffold.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use clap::Args;
use kda_pact_project::scaffold;

#[derive(Args)]
pub(crate) struct NewArgs {
  /// The project's name: its directory, its home namespace and its
  /// module's name.
  name: String,
}

pub(crate) fn run(args: &NewArgs) -> ExitCode {
  let files = match scaffold(&args.name) {
    Ok(files) => files,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::FAILURE;
    },
  };
  let root = Path::new(&args.name);
  if root.exists() {
    eprintln!("pact: {} already exists", root.display());
    return ExitCode::FAILURE;
  }
  for file in &files {
    let path = root.join(&file.path);
    let written = path
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&path))
      .and_then(|mut f| f.write_all(file.contents.as_bytes()));
    if let Err(e) = written {
      eprintln!("pact: {}: {e}", path.display());
      return ExitCode::FAILURE;
    }
  }
  crate::outln!("Created {}/", args.name);
  for file in &files {
    crate::outln!("  {}", file.path);
  }
  crate::outln!("Run its tests with: cd {} && pact test", args.name);
  ExitCode::SUCCESS
}
