use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

/// The reference `pact` binary, run on files written to a private directory.
#[derive(Clone, Debug)]
pub(crate) struct Oracle {
  binary: PathBuf,
  work: PathBuf,
}

impl Oracle {
  pub(crate) fn new(binary: PathBuf, work: PathBuf) -> io::Result<Self> {
    fs::create_dir_all(&work)?;
    Ok(Self { binary, work })
  }

  /// Runs `source` as `case.repl` in a directory owned by `worker`, and
  /// returns stdout and stderr together, as a terminal would show them.
  pub(crate) fn run_repl(&self, worker: usize, source: &str) -> io::Result<String> {
    let dir = self.work.join(format!("w{worker}"));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("case.repl"), source)?;
    let out = Command::new(&self.binary).arg("case.repl").current_dir(&dir).output()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
  }

  /// Feeds `input` to the interactive REPL and returns what it printed.
  pub(crate) fn run_stdin(&self, input: &str) -> io::Result<String> {
    use std::io::Write;
    let mut child = Command::new(&self.binary)
      .current_dir(&self.work)
      .stdin(std::process::Stdio::piped())
      .stdout(std::process::Stdio::piped())
      .stderr(std::process::Stdio::piped())
      .spawn()?;
    // Write from another thread: the REPL answers while it reads, and a full
    // stdout pipe would otherwise block both sides.
    let writer = child.stdin.take().map(|mut stdin| {
      let input = input.to_owned();
      std::thread::spawn(move || stdin.write_all(input.as_bytes()))
    });
    let out = child.wait_with_output()?;
    if let Some(w) = writer {
      w.join().map_err(|_| io::Error::other("stdin writer panicked"))??;
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
  }

  pub(crate) fn work_dir(&self) -> &Path {
    &self.work
  }
}
