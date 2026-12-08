use std::fmt;

/// One problem in a manifest, where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError {
  pub file: String,
  /// One-based, as editors count.
  pub line: usize,
  pub column: usize,
  /// The key path, `networks.testnet.chains[1]`; empty for the document.
  pub key: String,
  pub message: String,
}

impl fmt::Display for ManifestError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}:{}:{}: ", self.file, self.line, self.column)?;
    if !self.key.is_empty() {
      write!(f, "{}: ", self.key)?;
    }
    f.write_str(&self.message)
  }
}

/// Every problem found in a manifest, in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestErrors(pub Vec<ManifestError>);

impl fmt::Display for ManifestErrors {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (i, e) in self.0.iter().enumerate() {
      if i > 0 {
        f.write_str("\n")?;
      }
      write!(f, "{e}")?;
    }
    Ok(())
  }
}

impl std::error::Error for ManifestErrors {}
