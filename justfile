set shell := ["bash", "-cu"]

oracle := env_var_or_default("PACT_ORACLE", justfile_directory() / "../kadena-refs/bin/pact-5.4.1/pact")

default: ready

# Format check, clippy with warnings as errors, and the test suite.
# pactbox-vm turns on pactbox-crypto's `precomputed-tables` for the whole
# workspace, so the build the browser runtime ships (the compact Ed448
# path, curve25519-dalek without its tables) is linted and tested by
# building pactbox-crypto alone, with the feature off.
ready:
  cargo fmt --check
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace
  cargo clippy --locked -p pactbox-crypto --all-targets -- -D warnings
  cargo test --locked -p pactbox-crypto --lib -- ed25519:: ed448::
  cargo test --locked -p pactbox-crypto --test ed448

# Every dependency resolves from a registry or from inside this repository,
# so a fresh clone builds alone, and no crate links at a second version
# unless `deny.toml` lists it with its reason; none has a published
# vulnerability a newer version fixes. Needs `cargo-deny`.
deps-check:
  #!/usr/bin/env bash
  set -euo pipefail
  cargo metadata --locked --format-version 1 | python3 -c '
  import json, os, sys
  meta = json.load(sys.stdin)
  root = os.path.realpath(meta["workspace_root"]) + os.sep
  outside = [
      p for p in meta["packages"]
      if p["source"] is None and not os.path.realpath(p["manifest_path"]).startswith(root)
  ]
  failures = sorted(
      "%s %s at %s" % (p["name"], p["version"], os.path.dirname(p["manifest_path"]))
      for p in outside
  )
  if failures:
      print("path dependencies outside the repository:\n  " + "\n  ".join(failures), file=sys.stderr)
      sys.exit(1)
  '
  cargo deny --locked check --hide-inclusion-graph -D unmatched-skip -D unnecessary-skip advisories bans

fix:
  cargo fmt
  cargo clippy --workspace --all-targets --fix --allow-dirty

test *args:
  cargo test --workspace {{args}}

revolution := "crates/pactbox-chainweb-fixtures/revolution"

# Re-records the Chainweb Revolution fixtures from the pinned chainweb-node
# and kadena-reth images (`pactbox-chainweb-fixtures/README.md`), and from a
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
  PACTBOX_CHAINWEB_FIXTURES="$out" cargo test --locked -p pactbox-chainweb-fixtures --test revolution

corpus := env_var_or_default("PACT_CORPUS", justfile_directory() / "../kadena-refs/pact-corpus")

# Differential tests against the reference pact binary.
conformance cases="20000" seed="0":
  cargo build --release -p pactbox-conformance
  ./target/release/pactbox-conformance lex-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}
  ./target/release/pactbox-conformance parse-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}
  ./target/release/pactbox-conformance corpus --oracle {{oracle}} --dir {{corpus}}
  ./target/release/pactbox-conformance num-fuzz --oracle {{oracle}} --cases {{cases}} --seed {{seed}}

# Coverage-guided fuzzing of one decoder of untrusted bytes (`fuzz/`), for
# `seconds`. Needs `cargo-fuzz` and a nightly toolchain; failing inputs
# land in fuzz/artifacts.
fuzz target seconds="60":
  mkdir -p fuzz/corpus/{{target}}
  python3 fuzz/seeds.py {{target}} fuzz/corpus/{{target}}
  cargo +nightly fuzz run --target {{host}} {{target}} -- -max_total_time={{seconds}} -max_len=65536 -rss_limit_mb=4096 -timeout=10

host := `rustc -vV | sed -n 's/^host: //p'`
profdata := `rustc --print sysroot` + "/lib/rustlib/" + host + "/bin/llvm-profdata"

# Built instrumented, trained on every `pactbox-bench` workload with and
# without gas and through the server, then rebuilt with the profile. Both
# builds take the same packages, so features unify the same way and every
# function's profile still matches its code. Needs the `llvm-tools` rustup
# component.
# A profile-guided `pact` and bench in target/pgo/production.
pgo:
  rm -rf target/pgo-data target/pgo
  RUSTFLAGS="-Cprofile-generate=$PWD/target/pgo-data" CARGO_TARGET_DIR=target/pgo-gen cargo build --profile production -p pactbox-cli -p pactbox-bench
  target/pgo-gen/production/pactbox-bench ours --ops 300
  target/pgo-gen/production/pactbox-bench ours --gas table --ops 300
  target/pgo-gen/production/pactbox-bench ours-server --ops 300
  {{profdata}} merge -o target/pgo-data/merged.profdata target/pgo-data
  # Named by content, so a compiler cache keyed on the flags cannot hand
  # back objects built with an older profile.
  cp target/pgo-data/merged.profdata target/pgo-data/merged-$(cksum < target/pgo-data/merged.profdata | cut -d' ' -f1).profdata
  RUSTFLAGS="-Cprofile-use=$(ls $PWD/target/pgo-data/merged-*.profdata)" CARGO_TARGET_DIR=target/pgo cargo build --profile production -p pactbox-cli -p pactbox-bench

# The browser build: `pactbox-toolchain-wasm` assembled into
# `@pactbox/toolchain-wasm` (`packages/toolchain/dist/wasm`),
# optimised with `wasm-opt -Oz`. Needs `wasm-pack`.
wasm:
  wasm-pack build crates/pactbox-toolchain-wasm --target web --weak-refs --out-dir ../../packages/toolchain/src/wasm --profile wasm --no-pack
  node packages/toolchain/build.mjs --tsc {{tsc}}
  @ls -l packages/toolchain/dist/wasm/wasm/pactbox_toolchain_wasm_bg.wasm | awk '{print "pactbox_toolchain_wasm_bg.wasm: " $5 " bytes"}'

# Cross-compile static Linux aarch64 binaries for the playground's unkernel VM.
# Needs `rustup target add aarch64-unknown-linux-musl` and `cargo-zigbuild`.
linux-bins:
  cargo zigbuild --release --target aarch64-unknown-linux-musl -p pactbox-cli -p pactbox-up -p pactbox-chainweb-node

# The toolchain, dev-wallet, zk, and evm wasm modules build for wasm32 and pass in Node.
wasm-check:
  cargo build --locked --target wasm32-unknown-unknown -p pactbox-toolchain-wasm -p pactbox-dev-wallet-wasm -p pactbox-zk-wasm -p pactbox-evm-wasm
  cargo clippy --locked --target wasm32-unknown-unknown -p pactbox-toolchain-wasm -p pactbox-dev-wallet-wasm -p pactbox-zk-wasm -p pactbox-evm-wasm -- -D warnings
  wasm-pack test --node crates/pactbox-toolchain-wasm
  wasm-pack test --node crates/pactbox-dev-wallet-wasm
  wasm-pack test --node crates/pactbox-zk-wasm
  wasm-pack test --node crates/pactbox-evm-wasm

tsc := env_var_or_default("TSC", "playground/node_modules/.bin/tsc")
dylib := if os() == "macos" { "libpactbox_runtime_node.dylib" } else if os() == "windows" { "pactbox_runtime_node.dll" } else { "libpactbox_runtime_node.so" }
toolchain_dylib := if os() == "macos" { "libpactbox_toolchain_node.dylib" } else if os() == "windows" { "pactbox_toolchain_node.dll" } else { "libpactbox_toolchain_node.so" }

# The toolchain pair, `@pactbox/toolchain-wasm` and
# `@pactbox/toolchain`, built into packages/toolchain/dist from one
# TypeScript source. Needs `wasm-pack`.
toolchain:
  wasm-pack build crates/pactbox-toolchain-wasm --target web --weak-refs --out-dir ../../packages/toolchain/src/wasm --profile wasm --no-pack
  cargo build --locked --release -p pactbox-toolchain-node
  node packages/toolchain/build.mjs --tsc {{tsc}} --addon target/release/{{toolchain_dylib}}

# The standalone development wallet (`@pactbox/dev-wallet`), zero compiler.
dev-wallet:
  wasm-pack build crates/pactbox-dev-wallet-wasm --target web --weak-refs --out-dir ../../packages/dev-wallet/src/wasm --profile wasm --no-pack
  node packages/dev-wallet/build.mjs --tsc {{tsc}}

# Wallet core, adapters, and standalone dev-wallet built and tested against both runtimes.
wallets-check: runtime dev-wallet
  #!/usr/bin/env bash
  set -euo pipefail
  toolchain='^(pactbox-(vm|repl|repl-targets|typecheck|codegen|network|project|lsp|fmt|verify|packages|server|wasm|toolchain|target|zk-ir|zk-kadena|target-midnight|zk-wasm|evm-wasm)|pactbox-chainweb-evm) '
  if cargo tree --locked -p pactbox-dev-wallet-wasm -e normal --prefix none --target all | grep -E "$toolchain"; then
    echo "pactbox-dev-wallet-wasm depends on the toolchain"; exit 1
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
# `@pactbox/toolchain-wasm` and `@pactbox/toolchain`.
toolchain-check: toolchain dev-wallet
  #!/usr/bin/env bash
  set -euo pipefail
  for package in wasm node; do
    PACT_TOOLCHAIN=packages/toolchain/dist/$package node --test packages/toolchain/test/contract.test.mjs
  done
  node --test packages/platforms.test.mjs

# The test runner core (`@pactbox/test`) and adapters (`@pactbox/vitest`, `@pactbox/rstest`).
test-packages-check: runtime toolchain
  #!/usr/bin/env bash
  set -euo pipefail
  node packages/test/build.mjs --tsc {{tsc}}
  node packages/vitest/build.mjs --tsc {{tsc}}
  node packages/rstest/build.mjs --tsc {{tsc}}
  node --test packages/test/test/core.test.mjs

# Bundler plugins (`@pactbox/unplugin` for Vite, Rsbuild, Rspack, webpack, Next) and `create-pactbox-app`.
unplugin-check: runtime toolchain
  #!/usr/bin/env bash
  set -euo pipefail
  node packages/unplugin/build.mjs --tsc {{tsc}}
  node packages/create-pactbox-app/build.mjs
  node --test packages/unplugin/test/unplugin.test.mjs packages/create-pactbox-app/test/cli.test.mjs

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
# `@pactbox/wallet-ui`, as wallets-check does.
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

# The runtime pair, `@pactbox/wasm` and `@pactbox/node`, built
# into packages/runtime/dist from one TypeScript source. Needs `wasm-pack`.
runtime:
  wasm-pack build crates/pactbox-runtime-wasm --target web --weak-refs --out-dir ../../packages/runtime/src/wasm --profile wasm --no-pack
  cargo build --locked --release -p pactbox-runtime-node
  node packages/runtime/build.mjs --tsc {{tsc}} --addon target/release/{{dylib}}

# The runtime pair's gates: the wasm under its 300 KB gzip budget, no
# toolchain crate in either native module, and one contract suite passing
# against both packages and a local network.
runtime-check: runtime
  #!/usr/bin/env bash
  set -euo pipefail
  size=$(gzip -9c packages/runtime/dist/wasm/wasm/pactbox_runtime_wasm_bg.wasm | wc -c | tr -d ' ')
  echo "pactbox_runtime_wasm_bg.wasm: $size bytes gzipped, budget 307200"
  toolchain='^(pactbox-(vm|repl|repl-targets|typecheck|codegen|network|project|lsp|fmt|verify|packages|server|wasm|toolchain|target|zk-ir|zk-kadena|target-midnight|zk-wasm|evm-wasm)|pactbox-chainweb-evm) '
  for crate in pactbox-runtime-wasm pactbox-runtime-node; do
    if cargo tree --locked -p "$crate" -e normal --prefix none --target all | grep -E "$toolchain"; then
      echo "$crate depends on the toolchain"; exit 1
    fi
  done
  cargo build --locked -p pactbox-cli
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

# Build the embedded Chainweb Explorer into `crates/pactbox-chainweb-indexer/explorer/` and report asset sizes.
explorer-build:
  #!/usr/bin/env bash
  set -euo pipefail
  (cd explorer && bun run build)
  dir="crates/pactbox-chainweb-indexer/explorer"
  for f in "$dir/assets/explorer.js" "$dir/assets/explorer.css"; do
    raw=$(wc -c < "$f" | tr -d ' ')
    gz=$(gzip -9c "$f" | wc -c | tr -d ' ')
    echo "$(basename "$f"): $raw bytes raw, $gz bytes gzipped"
  done

# Typecheck, lint, test, and build the Chainweb Explorer (<= 76,800 B gzipped, zero external URLs in index.html).
explorer-check:
  #!/usr/bin/env bash
  set -euo pipefail
  (cd explorer && bun run typecheck && bun run check && bun run test && bun run build)
  dir="crates/pactbox-chainweb-indexer/explorer"
  js_raw=$(wc -c < "$dir/assets/explorer.js" | tr -d ' ')
  js_gz=$(gzip -9c "$dir/assets/explorer.js" | wc -c | tr -d ' ')
  css_raw=$(wc -c < "$dir/assets/explorer.css" | tr -d ' ')
  css_gz=$(gzip -9c "$dir/assets/explorer.css" | wc -c | tr -d ' ')
  total_gz=$((js_gz + css_gz))
  echo "explorer.js:  $js_raw bytes raw, $js_gz bytes gzipped"
  echo "explorer.css: $css_raw bytes raw, $css_gz bytes gzipped"
  echo "combined:     $total_gz bytes gzipped, budget 76800"
  test "$total_gz" -le 76800
  if grep -Eqi '<[^>]*https?://' "$dir/index.html"; then
    echo "external http:// or https:// reference found in $dir/index.html" >&2
    exit 1
  fi
