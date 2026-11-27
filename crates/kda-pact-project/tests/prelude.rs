//! `[networks.<local>] prelude`: on by default, off when the manifest says,
//! and only a local network has it.

use kda_pact_project::{Manifest, NetworkKind};

const PROJECT: &str = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n";

fn local_prelude(network: &str) -> Option<bool> {
  let manifest = Manifest::parse("pact.toml", &format!("{PROJECT}\n{network}")).unwrap_or_else(|e| panic!("{e}"));
  match &manifest.networks.get("local")?.kind {
    NetworkKind::Local(l) => Some(l.prelude),
    NetworkKind::Remote(_) => None,
  }
}

#[test]
fn a_local_network_has_the_prelude_unless_it_turns_it_off() {
  let local = "[networks.local]\nchains = 3\nnamespace = \"free\"\n";
  assert_eq!(local_prelude(local), Some(true));
  assert_eq!(local_prelude(&format!("{local}prelude = false\n")), Some(false));
}

#[test]
fn only_a_local_network_has_a_prelude_and_it_is_a_boolean() {
  let remote = "[networks.testnet]\nurl = \"https://example.com\"\nnetwork-id = \"testnet04\"\nnamespace = \"free\"\nprelude = false\n";
  let e = Manifest::parse("pact.toml", &format!("{PROJECT}\n{remote}"))
    .err()
    .map(|e| e.to_string());
  assert!(
    e.as_deref()
      .is_some_and(|e| e.contains("only a local network has `prelude`")),
    "{e:?}"
  );
  let wrong = "[networks.local]\nchains = 3\nnamespace = \"free\"\nprelude = \"no\"\n";
  let e = Manifest::parse("pact.toml", &format!("{PROJECT}\n{wrong}"))
    .err()
    .map(|e| e.to_string());
  assert!(e.as_deref().is_some_and(|e| e.contains("prelude")), "{e:?}");
}
