//! `pact builtins`.

use kda_pact_ir::Builtin;
use kda_pact_repl::ReplNative;

/// Every native source code can name, with each argument count it accepts,
/// core natives first.
pub(crate) fn print() {
  crate::outln!("core natives:");
  for b in Builtin::ALL.iter().filter(|b| !b.is_overload()) {
    let overloads = Builtin::ALL.iter().filter(|o| o.overload_of() == Some(*b));
    let mut arities: Vec<usize> = std::iter::once(b).chain(overloads).map(|o| o.arity()).collect();
    arities.sort_unstable();
    let arities: Vec<String> = arities.iter().map(ToString::to_string).collect();
    crate::outln!("  {:<32} {}", b.name(), arities.join(", "));
  }
  crate::outln!("repl natives:");
  for n in ReplNative::ALL.iter().filter(|n| n.overload_of().is_none()) {
    let arities: Vec<String> = n.family().map(|f| f.arity().to_string()).collect();
    crate::outln!("  {:<32} {}", n.name(), arities.join(", "));
  }
}
