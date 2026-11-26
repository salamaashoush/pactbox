set shell := ["bash", "-cu"]

oracle := env_var_or_default("PACT_ORACLE", "../kadena-refs/bin/pact-5.4.1/pact")

default: ready

# Format check, clippy with warnings as errors, and the test suite.
ready:
  cargo fmt --all --check
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace

fix:
  cargo fmt --all
  cargo clippy --workspace --all-targets --fix --allow-dirty

test *args:
  cargo test --workspace {{args}}

corpus := env_var_or_default("PACT_CORPUS", "../kadena-refs/pact-corpus")

# Differential tests against the reference pact binary.
conformance cases="20000" seed="0":
  cargo build --release -p kda-pact-conformance
  ./target/release/kda-pact-conformance lex-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}
  ./target/release/kda-pact-conformance parse-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}
  ./target/release/kda-pact-conformance corpus --oracle {{oracle}} --dir {{corpus}}
  ./target/release/kda-pact-conformance num-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}
