set shell := ["bash", "-cu"]

oracle := env_var_or_default("PACT_ORACLE", justfile_directory() / "../kadena-refs/bin/pact-5.4.1/pact")

default: ready

# Format check, clippy with warnings as errors, and the test suite.
ready:
  cargo fmt --check
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace

# Every dependency resolves from a registry or from inside this repository,
# so a fresh clone builds alone, and no crate links at a second version
# unless `deny.toml` lists it with its reason. Needs `cargo-deny`.
#
# The one exception is the moonproof crates below, read from a sibling
# `../moonproof` checkout until moonproof 0.3.0 is published. cargo-deny
# rejects unknown tables in `deny.toml`, so the list lives here. An entry
# that no longer resolves outside the repository fails too, so the list
# goes away with the path dependencies.
deps-check:
  #!/usr/bin/env bash
  set -euo pipefail
  cargo metadata --locked --format-version 1 | python3 -c '
  import json, os, sys
  allowed = {
      "moonproof-contracts",
      "moonproof-indexer-client",
      "moonproof-ir",
      "moonproof-keystore",
      "moonproof-ledger",
      "moonproof-macros",
      "moonproof-node-client",
      "moonproof-privacy-audit",
      "moonproof-prover",
      "moonproof-simulator",
      "moonproof-utils",
      "moonproof-vm",
      "moonproof-wallet",
      "moonproof-zkir-compiler",
  }
  meta = json.load(sys.stdin)
  root = os.path.realpath(meta["workspace_root"]) + os.sep
  outside = [
      p for p in meta["packages"]
      if p["source"] is None and not os.path.realpath(p["manifest_path"]).startswith(root)
  ]
  failures = sorted(
      "%s %s at %s" % (p["name"], p["version"], os.path.dirname(p["manifest_path"]))
      for p in outside
      if p["name"] not in allowed
  )
  unmatched = sorted(allowed - {p["name"] for p in outside})
  if failures:
      print("path dependencies outside the repository:\n  " + "\n  ".join(failures), file=sys.stderr)
  if unmatched:
      print("allowed outside paths that no longer resolve outside the repository:\n  " + "\n  ".join(unmatched), file=sys.stderr)
  if failures or unmatched:
      sys.exit(1)
  '
  cargo deny --locked check --hide-inclusion-graph -D unmatched-skip -D unnecessary-skip bans

fix:
  cargo fmt
  cargo clippy --workspace --all-targets --fix --allow-dirty

test *args:
  cargo test --workspace {{args}}

revolution := "crates/kda-chainweb-fixtures/revolution"

# Re-records the Chainweb Revolution fixtures from the pinned chainweb-node
# and kadena-reth images (`kda-chainweb-fixtures/README.md`), and from a
# running chainweb-node 3.2.1 development node at `devnet`. Needs Docker.
revolution-record devnet="http://127.0.0.1:18490":
  python3 {{revolution}}/record.py evm-development
  python3 {{revolution}}/record.py development
  python3 {{revolution}}/record.py defects
  python3 {{revolution}}/record.py blockhistory2
  python3 {{revolution}}/record.py devnet-3.2.1 --url {{devnet}}

# The Chainweb Revolution live checks: the pinned images and the 3.2.1
# node at `devnet` recorded into a scratch directory, then the replay
# tests run against that recording rather than the committed one. Needs
# Docker.
revolution-live devnet="http://127.0.0.1:18490":
  #!/usr/bin/env bash
  set -euo pipefail
  out=$(mktemp -d)
  trap 'rm -rf "$out"' EXIT
  python3 {{revolution}}/record.py evm-development --out "$out"
  python3 {{revolution}}/record.py development --out "$out"
  python3 {{revolution}}/record.py devnet-3.2.1 --url {{devnet}} --out "$out"
  KDA_CHAINWEB_FIXTURES="$out" cargo test --locked -p kda-chainweb-fixtures --test revolution

corpus := env_var_or_default("PACT_CORPUS", justfile_directory() / "../kadena-refs/pact-corpus")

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

# The browser build: `kda-pact-toolchain-wasm` assembled into
# `@pact-toolbox/toolchain-wasm` (`packages/toolchain/dist/wasm`),
# optimised with `wasm-opt -Oz`. Needs `wasm-pack`.
wasm:
  wasm-pack build crates/kda-pact-toolchain-wasm --target web --weak-refs --out-dir ../../packages/toolchain/src/wasm --profile wasm --no-pack
  node packages/toolchain/build.mjs --tsc {{tsc}}
  @ls -l packages/toolchain/dist/wasm/wasm/kda_pact_toolchain_wasm_bg.wasm | awk '{print "kda_pact_toolchain_wasm_bg.wasm: " $5 " bytes"}'

# Cross-compile static Linux aarch64 binaries for the playground's unkernel VM.
# Needs `rustup target add aarch64-unknown-linux-musl` and `cargo-zigbuild`.
linux-bins:
  cargo zigbuild --release --target aarch64-unknown-linux-musl -p kda-pact-cli -p kda-pactup -p kda-chainweb-node

# The toolchain, dev-wallet, zk, and evm wasm modules build for wasm32 and pass in Node.
wasm-check:
  cargo build --locked --target wasm32-unknown-unknown -p kda-pact-toolchain-wasm -p kda-pact-dev-wallet-wasm -p kda-pact-zk-wasm -p kda-pact-evm-wasm
  cargo clippy --locked --target wasm32-unknown-unknown -p kda-pact-toolchain-wasm -p kda-pact-dev-wallet-wasm -p kda-pact-zk-wasm -p kda-pact-evm-wasm -- -D warnings
  wasm-pack test --node crates/kda-pact-toolchain-wasm
  wasm-pack test --node crates/kda-pact-dev-wallet-wasm
  wasm-pack test --node crates/kda-pact-zk-wasm
  wasm-pack test --node crates/kda-pact-evm-wasm

tsc := env_var_or_default("TSC", "playground/node_modules/.bin/tsc")
dylib := if os() == "macos" { "libkda_pact_runtime_node.dylib" } else if os() == "windows" { "kda_pact_runtime_node.dll" } else { "libkda_pact_runtime_node.so" }
toolchain_dylib := if os() == "macos" { "libkda_pact_toolchain_node.dylib" } else if os() == "windows" { "kda_pact_toolchain_node.dll" } else { "libkda_pact_toolchain_node.so" }

# The toolchain pair, `@pact-toolbox/toolchain-wasm` and
# `@pact-toolbox/toolchain`, built into packages/toolchain/dist from one
# TypeScript source. Needs `wasm-pack`.
toolchain:
  wasm-pack build crates/kda-pact-toolchain-wasm --target web --weak-refs --out-dir ../../packages/toolchain/src/wasm --profile wasm --no-pack
  cargo build --locked --release -p kda-pact-toolchain-node
  node packages/toolchain/build.mjs --tsc {{tsc}} --addon target/release/{{toolchain_dylib}}

# The standalone development wallet (`@pact-toolbox/dev-wallet`), zero compiler.
dev-wallet:
  wasm-pack build crates/kda-pact-dev-wallet-wasm --target web --weak-refs --out-dir ../../packages/dev-wallet/src/wasm --profile wasm --no-pack
  node packages/dev-wallet/build.mjs --tsc {{tsc}}

# Wallet core, adapters, and standalone dev-wallet built and tested against both runtimes.
wallets-check: runtime dev-wallet
  #!/usr/bin/env bash
  set -euo pipefail
  toolchain='^(kda-pact-(vm|repl|repl-targets|typecheck|codegen|network|project|lsp|fmt|verify|packages|server|wasm|toolchain|target|zk-ir|zk-kadena|target-midnight|zk-wasm|evm-wasm)|kda-chainweb-evm) '
  if cargo tree --locked -p kda-pact-dev-wallet-wasm -e normal --prefix none --target all | grep -E "$toolchain"; then
    echo "kda-pact-dev-wallet-wasm depends on the toolchain"; exit 1
  fi
  for pkg in wallet wallet-ecko wallet-chainweaver wallet-walletconnect wallet-magic wallet-dev; do
    node "packages/$pkg/build.mjs" --tsc {{tsc}}
  done
  for rt in wasm node; do
    PACT_RUNTIME=packages/runtime/dist/$rt node --import ./packages/wallet/test/resolve-workspace.mjs --test packages/wallet/test/wallets.test.mjs packages/dev-wallet/test/dev-wallet.test.mjs
  done
  node packages/wallet-ui/build.mjs --tsc {{tsc}}
  node packages/react/build.mjs --tsc {{tsc}}
  node --import ./packages/wallet/test/resolve-workspace.mjs --test packages/wallet-ui/test/wallet-ui.test.mjs packages/react/test/react.test.mjs

# The toolchain pair's gate: one contract suite passing against both
# `@pact-toolbox/toolchain-wasm` and `@pact-toolbox/toolchain`.
toolchain-check: toolchain dev-wallet
  #!/usr/bin/env bash
  set -euo pipefail
  for package in wasm node; do
    PACT_TOOLCHAIN=packages/toolchain/dist/$package node --test packages/toolchain/test/contract.test.mjs
  done

# The test runner core (`@pact-toolbox/test`) and adapters (`@pact-toolbox/vitest`, `@pact-toolbox/rstest`).
test-packages-check: runtime toolchain
  #!/usr/bin/env bash
  set -euo pipefail
  node packages/test/build.mjs --tsc {{tsc}}
  node packages/vitest/build.mjs --tsc {{tsc}}
  node packages/rstest/build.mjs --tsc {{tsc}}
  node --test packages/test/test/core.test.mjs

# Bundler plugins (`@pact-toolbox/unplugin` for Vite, Rsbuild, Rspack, webpack, Next) and `create-pact-toolbox-app`.
unplugin-check: runtime toolchain
  #!/usr/bin/env bash
  set -euo pipefail
  node packages/unplugin/build.mjs --tsc {{tsc}}
  node packages/create-pact-toolbox-app/build.mjs
  node --test packages/unplugin/test/unplugin.test.mjs packages/create-pact-toolbox-app/test/cli.test.mjs

# No development secret key, as hex text or raw bytes, in the runtime pair
# or in any other built output given; `--project DIR` adds a project's
# derived keys to the development genesis keys.
secrets-check *args: runtime toolchain
  node packages/unplugin/build.mjs --tsc {{tsc}}
  node packages/unplugin/test/secrets-check.mjs packages/runtime/dist target/release/{{dylib}} {{args}}

# Every app template scaffolded with `pact new` against the workspace's
# packages, built for production by its own bundler (the vanilla one by
# Rspack and webpack too), and scanned for development secrets. Needs npm
# registry access, and barq beside the repository for
# `@pact-toolbox/wallet-ui`, as wallets-check does.
templates-check *templates: runtime toolchain dev-wallet
  #!/usr/bin/env bash
  set -euo pipefail
  for pkg in wallet wallet-ecko wallet-chainweaver wallet-dev test vitest rstest; do
    node "packages/$pkg/build.mjs" --tsc {{tsc}}
  done
  node packages/wallet-ui/build.mjs --tsc {{tsc}}
  node packages/react/build.mjs --tsc {{tsc}}
  node packages/unplugin/build.mjs --tsc {{tsc}}
  node packages/unplugin/test/templates-check.mjs {{templates}}

# The runtime pair, `@pact-toolbox/wasm` and `@pact-toolbox/node`, built
# into packages/runtime/dist from one TypeScript source. Needs `wasm-pack`.
runtime:
  wasm-pack build crates/kda-pact-runtime-wasm --target web --weak-refs --out-dir ../../packages/runtime/src/wasm --profile wasm --no-pack
  cargo build --locked --release -p kda-pact-runtime-node
  node packages/runtime/build.mjs --tsc {{tsc}} --addon target/release/{{dylib}}

# The runtime pair's gates: the wasm under its 300 KB gzip budget, no
# toolchain crate in either native module, and one contract suite passing
# against both packages and a local network.
runtime-check: runtime
  #!/usr/bin/env bash
  set -euo pipefail
  size=$(gzip -9c packages/runtime/dist/wasm/wasm/kda_pact_runtime_wasm_bg.wasm | wc -c | tr -d ' ')
  echo "kda_pact_runtime_wasm_bg.wasm: $size bytes gzipped, budget 307200"
  toolchain='^(kda-pact-(vm|repl|repl-targets|typecheck|codegen|network|project|lsp|fmt|verify|packages|server|wasm|toolchain|target|zk-ir|zk-kadena|target-midnight|zk-wasm|evm-wasm)|kda-chainweb-evm) '
  for crate in kda-pact-runtime-wasm kda-pact-runtime-node; do
    if cargo tree --locked -p "$crate" -e normal --prefix none --target all | grep -E "$toolchain"; then
      echo "$crate depends on the toolchain"; exit 1
    fi
  done
  cargo build --locked -p kda-pact-cli
  for package in wasm node; do
    PACT_RUNTIME=packages/runtime/dist/$package PACT_BIN=target/debug/pact node --test packages/runtime/test/contract.test.mjs
  done
  test "$size" -le 307200

# Documentation site (`site/`): generate the Pact 5 Builtins Reference,
# validate links/anchors/source parity, typecheck the theme, and build.
docs-generate:
  cd site && bun run generate

docs-dev:
  cd site && bun run dev

docs-build:
  cd site && bun run build

# Build both the docs site and the Browser Playground co-deployed at `/playground/`.
# Pass `preview_origin` (e.g. `https://preview.example.com` or `http://127.0.0.1:4174`)
# so live dApp previews run on their isolated origin.
docs-bundle base="/" preview_origin="http://127.0.0.1:4174":
  DOCS_BASE_PATH={{base}} sh -c 'cd site && bun run build'
  PLAYGROUND_BASE_PATH="{{base}}playground/" PLAYGROUND_PREVIEW_ORIGIN="{{preview_origin}}" sh -c 'cd playground && bun run build -- --outDir ../site/doc_build/playground --emptyOutDir'

# Serve the bundled docs + Playground locally on http://localhost:4173/ alongside
# its isolated dApp preview origin on http://127.0.0.1:4174.
docs-preview: (docs-bundle "/" "http://127.0.0.1:4174")
  #!/usr/bin/env bash
  set -euo pipefail
  (cd playground && bun run scripts/serve-preview-origin.mjs) &
  origin_pid=$!
  trap 'kill "$origin_pid" 2>/dev/null || true' EXIT
  cd site && bun run preview -- --port 4173

docs-check:
  cd site && bun run generate && bun run typecheck && bun run check && bun run build
