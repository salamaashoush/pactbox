//! The reference's builtin documentation, and pages in its format for the
//! natives it lacks: one markdown page per native, which the REPL prints
//! for a native named alone and the language server reads for hovers,
//! completion and signature help.

include!(concat!(env!("OUT_DIR"), "/builtin_docs.rs"));

/// A page: its name, category and markdown.
pub type Page = (&'static str, &'static str, &'static str);

/// The page a native is documented on. Operators are filed under words and
/// some natives share a page (`builtinToNormalizedName`).
fn page_name(native: &str) -> &str {
  match native {
    "!=" => "neq",
    "&" => "bitwise-and",
    "*" => "mult",
    "+" => "add",
    "-" => "sub",
    "/" => "div",
    "<" => "lt",
    "<=" => "leq",
    "=" => "eq",
    ">" => "gt",
    ">=" => "geq",
    "^" => "pow",
    "and?" => "and-q",
    "not?" => "not-q",
    "or?" => "or-q",
    "|" => "bitwise-or",
    "~" => "bitwise-reverse",
    "begin-named-tx" => "begin-tx",
    "continue-pact-rollback-yield" | "continue-pact-rollback-yield-object" | "continue-pact-with-rollback" => {
      "continue-pact"
    },
    "enforce-pact-version-range" => "enforce-pact-version",
    "env-set-gas" => "env-gas",
    "expect-failure-match" => "expect-failure",
    other => other,
  }
}

/// The native a page documents: the inverse of [`page_name`] for operators
/// (`normalizedNameToBuiltin`).
#[must_use]
pub fn native_of(page: &str) -> &str {
  match page {
    "neq" => "!=",
    "bitwise-and" => "&",
    "mult" => "*",
    "add" => "+",
    "sub" => "-",
    "div" => "/",
    "lt" => "<",
    "leq" => "<=",
    "eq" => "=",
    "gt" => ">",
    "geq" => ">=",
    "pow" => "^",
    "and-q" => "and?",
    "not-q" => "not?",
    "or-q" => "or?",
    "bitwise-or" => "|",
    "bitwise-reverse" => "~",
    other => other,
  }
}

/// The page `native` is documented on. The reference files `keys` twice,
/// under Database and Keysets; its table keeps the Keysets page, the last
/// in this order.
#[must_use]
pub fn page(native: &str) -> Option<&'static Page> {
  let name = page_name(native);
  let end = DOCS.partition_point(|&(page, ..)| page <= name);
  end.checked_sub(1).map(|i| &DOCS[i]).filter(|e| e.0 == name)
}

/// The markdown of the page `native` is documented on.
#[must_use]
pub fn markdown(native: &str) -> Option<&'static str> {
  page(native).map(|e| e.2)
}

/// Every page, sorted by name.
#[must_use]
pub fn pages() -> &'static [Page] {
  DOCS
}

/// The page the REPL prints for `name` written alone at the top level
/// (`topLevelHasDocs`): a native whose name its page carries, so not one
/// that shares another's page (`begin-named-tx`).
#[must_use]
pub fn bare(name: &str) -> Option<&'static str> {
  page(name).filter(|e| native_of(e.0) == name).map(|e| e.2)
}
