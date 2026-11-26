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

profdata := `rustc --print sysroot` + "/lib/rustlib/" + `rustc -vV | sed -n 's/^host: //p'` + "/bin/llvm-profdata"

# Built instrumented, trained on every `kda-pact-bench` workload with and
# without gas and through the server, then rebuilt with the profile. Both
# builds take the same packages, so features unify the same way and every
# function's profile still matches its code. Needs the `llvm-tools` rustup
# component.
# A profile-guided `pact` and bench in target/pgo/production.
pgo:
  rm -rf target/pgo-data target/pgo
  RUSTFLAGS="-Cprofile-generate=$PWD/target/pgo-data" CARGO_TARGET_DIR=target/pgo-gen cargo build --profile production -p kda-pact-cli -p kda-pact-bench
  target/pgo-gen/production/kda-pact-bench ours --ops 300
  target/pgo-gen/production/kda-pact-bench ours --gas table --ops 300
  target/pgo-gen/production/kda-pact-bench ours-server --ops 300
  {{profdata}} merge -o target/pgo-data/merged.profdata target/pgo-data
  # Named by content, so a compiler cache keyed on the flags cannot hand
  # back objects built with an older profile.
  cp target/pgo-data/merged.profdata target/pgo-data/merged-$(cksum < target/pgo-data/merged.profdata | cut -d' ' -f1).profdata
  RUSTFLAGS="-Cprofile-use=$(ls $PWD/target/pgo-data/merged-*.profdata)" CARGO_TARGET_DIR=target/pgo cargo build --profile production -p kda-pact-cli -p kda-pact-bench

# SQLite, which `kda-pact-network` links for its on-disk backend, is C and
# needs a clang that targets wasm32: Homebrew's LLVM on macOS (Apple's
# clang has no wasm32 target), the system clang elsewhere.
wasm_cc := if os() == "macos" { "$(brew --prefix llvm)/bin/clang" } else { "clang" }
wasm_ar := if os() == "macos" { "$(brew --prefix llvm)/bin/llvm-ar" } else { "llvm-ar" }

# The browser build: `kda-pact-wasm` and its bindings into
# `playground/src/wasm`, optimised with `wasm-opt -Oz`. Needs `wasm-pack`.
wasm:
  CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-{{wasm_cc}}}" AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-{{wasm_ar}}}" wasm-pack build crates/kda-pact-wasm --target web --out-dir ../../playground/src/wasm --profile wasm --no-pack
  @ls -l playground/src/wasm/kda_pact_wasm_bg.wasm | awk '{print "kda_pact_wasm_bg.wasm: " $5 " bytes"}'

# The toolchain builds for wasm32 and the playground API passes its tests
# in Node.
wasm-check:
  CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-{{wasm_cc}}}" AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-{{wasm_ar}}}" cargo build --locked --target wasm32-unknown-unknown -p kda-pact-wasm
  CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-{{wasm_cc}}}" AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-{{wasm_ar}}}" cargo clippy --locked --target wasm32-unknown-unknown -p kda-pact-wasm -- -D warnings
  CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-{{wasm_cc}}}" AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-{{wasm_ar}}}" wasm-pack test --node crates/kda-pact-wasm
