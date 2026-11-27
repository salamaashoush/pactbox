//! Lowering errors, with the reference's on-chain message and its REPL
//! rendering, which differ in wording.

use std::fmt;

use kda_pact_value::{ModuleHash, ModuleName, NamespaceName, QualifiedName, Text, text_and_list};

use crate::term::Span;

/// The reference's limit on an on-chain error message, in characters.
const MESSAGE_LIMIT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LowerError {
  pub kind: LowerErrorKind,
  /// The span the reference reports; its start line is observable on chain.
  pub span: Span,
}

/// Which of the reference's error families an error belongs to. Both
/// surface on chain with the type `EvalError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCategory {
  Desugar,
  Execution,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LowerErrorKind {
  UnboundTermVariable(Text),
  UnboundTypeVariable(Text),
  NoSuchModuleMember(ModuleName, Text),
  NoSuchModule(ModuleName),
  NoSuchInterface(ModuleName),
  /// The member is the function name, or `: defcap mismatch for f`.
  ImplementationError {
    module: ModuleName,
    interface: ModuleName,
    member: Text,
  },
  NotImplemented {
    module: ModuleName,
    interface: ModuleName,
    member: Text,
  },
  RecursionDetected(ModuleName, Vec<Text>),
  NotAllowedWithinDefcap(&'static str),
  InvalidGovernanceRef(QualifiedName),
  InvalidDefInTermVariable(Text),
  InvalidModuleReference(ModuleName),
  EmptyBindingBody,
  LastStepWithRollback(QualifiedName),
  ExpectedFreeVariable(Text),
  InvalidManagedArg(Text),
  InvalidImports(ModuleName, Vec<Text>),
  InvalidImportModuleHash(ModuleName, ModuleHash),
  InvalidSyntax(&'static str),
  InvalidDefInSchemaPosition(Text),
  InvalidDynamicInvoke {
    name: Text,
    member: Text,
  },
  DuplicateDefinition(QualifiedName),
  InvalidBlessedHash(Text),
  InvalidManagerFun(QualifiedName),
  // Execution errors raised during lowering.
  EntityNotAllowedInDefPact(QualifiedName),
  InvalidKeysetNameFormat(Text),
  ModuleDoesNotExist(ModuleName),
  ExpectedModule(ModuleName),
  /// `Data.Char.digitToInt` aborting on a character of a number literal,
  /// raised where the reference first forces the literal, which is always
  /// during lowering. The transaction records it as an unknown exception
  /// without a position; the REPL prints the abort itself.
  InvalidDigit(char),
  /// A variable named like a native. Only the REPL and its shadowing check
  /// raise it; on chain the native simply wins.
  InvalidNativeShadowing(Text),
  /// A string literal `"<home>.<rest>"` under a binding that moves `home`,
  /// where `rest` is not a declared keyset or module: what it names cannot
  /// follow the binding. Never raised on chain, which lowers unbound.
  UndeclaredBoundName {
    namespace: NamespaceName,
    literal: Text,
  },
}

impl LowerErrorKind {
  #[must_use]
  pub fn category(&self) -> ErrorCategory {
    match self {
      Self::EntityNotAllowedInDefPact(_)
      | Self::InvalidKeysetNameFormat(_)
      | Self::ModuleDoesNotExist(_)
      | Self::ExpectedModule(_)
      | Self::InvalidDigit(_) => ErrorCategory::Execution,
      _ => ErrorCategory::Desugar,
    }
  }
}

impl LowerError {
  #[must_use]
  pub fn new(kind: LowerErrorKind, span: Span) -> Self {
    Self { kind, span }
  }

  #[must_use]
  pub fn category(&self) -> ErrorCategory {
    self.kind.category()
  }

  /// The message as it appears in a transaction result.
  #[must_use]
  pub fn message(&self) -> String {
    use LowerErrorKind as K;
    let s = |t: &str| t.to_owned();
    let pieces: Vec<String> = match &self.kind {
      K::UnboundTermVariable(t) => vec![s("Unbound variable:"), s(t)],
      K::UnboundTypeVariable(t) => vec![s("Unbound type variable:"), s(t)],
      K::NoSuchModuleMember(m, t) => vec![s("Module"), m.to_string(), s("has no such member:"), s(t)],
      K::NoSuchModule(m) => vec![s("Cannot find module: "), m.to_string()],
      K::NoSuchInterface(m) => vec![s("Cannot find interface: "), m.to_string()],
      K::ImplementationError {
        module,
        interface,
        member,
      } => vec![
        s("Module"),
        module.to_string(),
        s("does not correctly implement the function"),
        s(member),
        s("from the interface:"),
        interface.to_string(),
      ],
      K::NotImplemented {
        module,
        interface,
        member,
      } => vec![
        s("Interface member not implemented. Module"),
        module.to_string(),
        s("does not implement interface"),
        interface.to_string(),
        s("member:"),
        s(member),
      ],
      K::RecursionDetected(m, names) => {
        let mut p = vec![
          s("Recursive cycle detected in module"),
          m.to_string(),
          s("in the following functions:"),
        ];
        p.extend(comma_separated(names.iter()));
        p
      },
      K::NotAllowedWithinDefcap(form) => vec![s(form), s("form not allowed within a defcap declaration.")],
      K::InvalidGovernanceRef(q) => vec![
        s("Invalid governance. Must be a 0-argument defcap or a keyset. Found:"),
        q.to_string(),
      ],
      K::InvalidDefInTermVariable(n) => vec![s("Invalid definition in variable position:"), s(n)],
      K::InvalidModuleReference(m) => vec![
        s("Attempt to use an interface as a module reference failed:"),
        m.to_string(),
      ],
      K::EmptyBindingBody => vec![s("Bind expression lacks an accompanying body.")],
      K::LastStepWithRollback(q) => vec![s("Rollbacks aren't allowed on the last step in:"), q.to_string()],
      K::ExpectedFreeVariable(t) => vec![
        s("Expected free variable in expression, found locally bound variable: "),
        s(t),
      ],
      K::InvalidManagedArg(a) => vec![s("Invalid managed argument. No argument with the name:"), s(a)],
      K::InvalidImports(m, names) => {
        let mut p = vec![
          s("Invalid imports. Module or interface"),
          m.to_string(),
          s("does not implement the following members:"),
        ];
        p.extend(comma_separated(names.iter()));
        p
      },
      K::InvalidImportModuleHash(m, h) => vec![
        s("Import error for module"),
        m.to_string(),
        s(". The module hash has not been blessed:"),
        h.to_string(),
      ],
      K::InvalidSyntax(msg) => vec![s("Desugar syntax failure:"), s(msg)],
      K::InvalidDefInSchemaPosition(n) => vec![
        s("definition in defschema position:"),
        s(n),
        s("is not a valid schema."),
      ],
      K::InvalidDynamicInvoke { name, member } => vec![s("Invalid dynamic call:"), format!("{name}::{member}")],
      K::DuplicateDefinition(q) => vec![s("Duplicate definition:"), q.to_string()],
      K::InvalidBlessedHash(h) => vec![s("Invalid blessed hash, incorrect format:"), s(h)],
      K::InvalidManagerFun(q) => vec![
        q.to_string(),
        s("is not a valid managed capability manager function."),
        q.to_string(),
        s("must be a defun"),
      ],
      K::EntityNotAllowedInDefPact(_)
      | K::InvalidKeysetNameFormat(_)
      | K::ModuleDoesNotExist(_)
      | K::ExpectedModule(_)
      | K::InvalidDigit(_)
      | K::InvalidNativeShadowing(_)
      | K::UndeclaredBoundName { .. } => self.execution_pieces(),
    };
    thsep(&pieces)
  }

  /// The pieces of the errors that are not the desugarer's own: execution
  /// errors raised while lowering, and the REPL's and the binding's.
  fn execution_pieces(&self) -> Vec<String> {
    use LowerErrorKind as K;
    let s = |t: &str| t.to_owned();
    match &self.kind {
      K::EntityNotAllowedInDefPact(q) => vec![
        s("Pact 5 does not support entity expressions in defpact"),
        format!("{q}."),
        s(" Please ensure your defpact steps have the correct number of expressions"),
      ],
      K::InvalidKeysetNameFormat(k) => vec![s("Invalid keyset name format:"), abbrev(k, 20)],
      K::ModuleDoesNotExist(m) => vec![s("Cannot find module:"), m.to_string()],
      K::ExpectedModule(m) => vec![s("Expected module, found interface:"), m.to_string()],
      K::InvalidDigit(_) => vec![s("Unknown exception")],
      K::InvalidNativeShadowing(t) => vec![s("Variable"), t.to_string(), s("shadows native with same name")],
      K::UndeclaredBoundName { namespace, literal } => vec![
        s("String literal"),
        format!("{literal:?}"),
        s("names something in bound namespace"),
        namespace.0.to_string(),
        s("that is neither a declared keyset nor a module of it"),
      ],
      _ => Vec::new(),
    }
  }
}

/// The reference's `thsep`, which every on-chain error message is built
/// with: pieces joined by single spaces and cut at 256 characters, the piece
/// crossing the limit truncated and the rest dropped.
#[must_use]
pub fn thsep<S: AsRef<str>>(pieces: &[S]) -> String {
  let mut out = String::new();
  let mut used = 0;
  for (i, piece) in pieces.iter().enumerate() {
    for part in [(i > 0).then_some(" "), Some(piece.as_ref())].into_iter().flatten() {
      let len = part.chars().count();
      if used + len > MESSAGE_LIMIT {
        out.extend(part.chars().take(MESSAGE_LIMIT - used));
        return out;
      }
      used += len;
      out.push_str(part);
    }
  }
  out
}

/// `tCommaSep`: every piece but the last gains a trailing comma.
pub fn comma_separated<S: std::fmt::Display>(items: impl ExactSizeIterator<Item = S>) -> Vec<String> {
  let last = items.len().saturating_sub(1);
  items
    .enumerate()
    .map(|(i, n)| if i < last { format!("{n},") } else { n.to_string() })
    .collect()
}

/// `abbrevText`: the first `limit` characters, and `...` when longer.
#[must_use]
pub fn abbrev(t: &str, limit: usize) -> String {
  if t.chars().count() <= limit {
    t.to_owned()
  } else {
    format!("{}...", t.chars().take(limit).collect::<String>())
  }
}

fn strings(names: &[Text]) -> Vec<String> {
  names.iter().map(ToString::to_string).collect()
}

/// The reference REPL's rendering.
impl fmt::Display for LowerError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use LowerErrorKind as K;
    match &self.kind {
      K::UnboundTermVariable(t) => write!(f, "Unbound variable {t}"),
      K::UnboundTypeVariable(t) => write!(f, "Unbound type variable {t}"),
      K::NoSuchModuleMember(m, t) => write!(f, "Module {m} has no such member: {t}"),
      K::NoSuchModule(m) => write!(f, "Cannot find module:  {m}"),
      K::NoSuchInterface(m) => write!(f, "Cannot find interface:  {m}"),
      K::ImplementationError {
        module,
        interface,
        member,
      } => write!(
        f,
        "Module {module} does not correctly implement the function {member} from Interface {interface}"
      ),
      K::NotImplemented {
        module,
        interface,
        member,
      } => write!(
        f,
        "Interface member not implemented, module {module} does not implement interface {interface} member: {member}"
      ),
      K::RecursionDetected(m, names) => f.write_str(&text_and_list(
        &format!("Recursive cycle detected in Module {m} in the following functions: "),
        &strings(names),
      )),
      K::NotAllowedWithinDefcap(form) => write!(f, "{form} form not allowed within defcap"),
      K::InvalidGovernanceRef(q) => write!(
        f,
        "Invalid governance. Must be a 0-argument defcap or a keyset. Found {q}"
      ),
      K::InvalidDefInTermVariable(n) => write!(f, "Invalid definition in term variable position: {n}"),
      K::InvalidModuleReference(m) => write!(f, "Invalid Interface attempted to be used as module reference: {m}"),
      K::EmptyBindingBody => f.write_str("Bind expression lacks an accompanying body"),
      K::LastStepWithRollback(q) => write!(f, "rollbacks aren't allowed on the last step in: {q}"),
      K::ExpectedFreeVariable(t) => write!(f, "Expected free variable in expression, found locally bound:  {t}"),
      K::InvalidManagedArg(a) => write!(f, "Invalid Managed arg: no such arg with name {a}"),
      K::InvalidImports(m, names) => f.write_str(&text_and_list(
        &format!("Invalid imports, module or interface {m} does not implement the following members: "),
        &strings(names),
      )),
      K::InvalidImportModuleHash(m, h) => {
        write!(f, "Import error for module {m} , hash not blessed: {h}")
      },
      K::InvalidSyntax(msg) => write!(f, "Desugar syntax failure: {msg}"),
      K::InvalidDefInSchemaPosition(n) => write!(f, "Invalid def in defschema position: {n} is not a valid schema"),
      K::InvalidDynamicInvoke { name, member } => write!(f, "Invalid dynamic call: {name}::{member}"),
      K::DuplicateDefinition(q) => write!(f, "Duplicate definition: {q}"),
      K::InvalidBlessedHash(h) => write!(f, "Invalid blessed hash, incorrect format: {h}"),
      K::InvalidManagerFun(q) => write!(
        f,
        "{q} is not a valid managed capability manager function. {q} must be a defun"
      ),
      K::EntityNotAllowedInDefPact(q) => write!(
        f,
        "Pact 5 does not support entity expressions in defpact {q}. Please ensure your defpact steps have the correct number of expressions"
      ),
      K::InvalidKeysetNameFormat(k) => write!(f, "Invalid keyset name format: {k}"),
      K::ModuleDoesNotExist(m) => write!(f, "Cannot find module: {m}"),
      K::ExpectedModule(m) => write!(f, "Expected module, found interface: {m}"),
      K::InvalidDigit(c) => write!(f, "Char.digitToInt: not a digit {}", kda_pact_value::show::char(*c)),
      K::InvalidNativeShadowing(t) => write!(f, "Variable {t} shadows native with the same name"),
      K::UndeclaredBoundName { .. } => f.write_str(&self.message()),
    }
  }
}

impl std::error::Error for LowerError {}

#[cfg(test)]
mod tests {
  use super::thsep;

  #[test]
  fn thsep_cuts_at_the_limit() {
    let long = "x".repeat(300);
    let out = thsep(&["ab".to_owned(), long]);
    assert_eq!(out.chars().count(), 256);
    assert!(out.starts_with("ab x"));
    let out = thsep(&["a".repeat(256), "b".to_owned()]);
    assert_eq!(out, "a".repeat(256));
  }
}
