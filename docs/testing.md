# Testing Pact code

`pact test` runs `.repl` scripts as test files. This page describes how a
script maps onto suites and tests, the result model every reporter reads,
the reporters, and the REPL natives this implementation adds for testing.

## Scripts, suites and tests

A script is stateful and runs top to bottom, so it is not a set of
independent tests. Each `.repl` file runs in a fresh session, files run in
parallel, and inside a file:

- A **suite** is a transaction (`begin-tx` to the `commit-tx` or
  `rollback-tx` that ends it), or a run of expectations outside any
  transaction with nothing but other forms between them (a *script*
  suite). Transactions are already how Pact authors group a scenario,
  so they are the groups; there is no grouping native.
- A **test** is a top-level `expect`, `expect-failure`, `expect-that`,
  `expect-emitted`, `typecheck` or `verify`. Its path is its label, or
  `tx -> label` inside a named transaction.

Discovery is static (`select::list_tests`), so every test is known before
the script runs: `pact test --list`, the language server's run lenses and
the VS Code Test Explorer all read it. Running follows it, which gives the
reporters what a per-file pass/fail cannot:

- A test an uncaught error kept from running is reported **skipped**, and
  the error belongs to the test or suite whose form raised it.
- An expectation recorded outside the discovered tests (in a script the
  test loads, or in a function a form calls) becomes a test of its own in
  the suite of the form that ran it.
- Running one test runs every form before it as setup and stops after
  it, since the forms before it are its fixture.

## The result model

`pactbox_repl::report` holds the one model every reporter reads:

    RunResult -> FileResult -> Suite -> TestCase

Each level has a status (`passed`, `failed`, `error`, `skipped`), a
duration, its gas when the session meters gas, and its location. A
failure (`Failure`) carries the expectation's text as the reference
prints it, plus a `Detail`: the expected and actual values rendered as
the REPL renders them, the paths where they differ (`.balance`,
`.amounts[1]`), and for a caught or uncaught error its message and stack
frames.

`test_runner::run_script` builds the model while the script runs and
sends `Event`s as each file, suite and test starts and finishes; files
run in parallel, so events of different files interleave while those of
one file stay in order. `run_files` runs many scripts on a thread pool
and stops them all at the first failure when asked (`fail_fast`). The
clock is a parameter, so a host without `std::time::Instant` (the
browser) passes its own.

The model is also JSON (`report::json`), which `--format json`,
`--format jsonl` and the playground share. Lines are one-based, columns
zero-based, durations in microseconds.

## Reporters

    pact test [PATHS] [--reporter tree|dot|summary]
              [--format human|json|jsonl|tap] [--junit PATH]
              [--filter PATTERN] [-n NAME] [FILE:LINE]
              [--fail-fast] [--watch] [--coverage] [--gas-report]

- `tree` (default): each file with its suites and tests as it finishes,
  then every failure in full (expected and received values, where they
  differ, the source lines; an error's located block), the slowest tests
  and a summary.
- `dot`: a character per test, then failures and the summary.
- `summary`: a line per file, then failures and the summary.
- `--format json`: the final report. It keeps the fields of earlier
  versions (`files[].status`, `failures`, `summary`, and for a selection
  `units`) and adds the model's `suites`, `tests` counts and a `units`
  list for whole-file runs too.
- `--format jsonl`: the event stream, one object per line, between
  `run-started` and `run-finished`.
- `--format tap`: TAP version 14.
- `--junit PATH`: JUnit XML for CI, a `testsuite` per file and a
  `testcase` per test; an error no test holds is a case of its own.
- `--filter PATTERN`: files whose path contains it run whole; of the
  others, only the tests and transactions whose path contains it.
- `--fail-fast`: running scripts stop before their next form
  and no more start.
- `--watch`: runs again when a script, or any file it loaded, changes,
  rerunning only the scripts the change touches.

Exit codes: 0 when everything passed, 1 when a test failed or errored, 2
when the arguments or files are wrong.

A project with a JS test runner (`@pactbox/vitest` or
`@pactbox/rstest`) runs it after the `.repl` files. Its tests run on
the network `[test] network` names, else the first local network;
`--network NAME` overrides it, and `--node URL` attaches them to a
running node serving that local network. A local network is forked per
worker and reverted around each test; a `pact devnet` is shared, one
file at a time, and reverted through its `/dev/*` routes; a node without
those routes (Haskell chainweb-node in development mode) is the remote
network its `/info` describes. On a remote network each worker deploys
the project into a principal namespace of its own, a test starts with
fresh accounts, and a test that uses `time` or `snapshot` is skipped;
tests and hooks get timeouts of 4 and 20 block times there, unless the
project sets its own. `docs/plans/js-testing-and-bundlers.md` section
5.8 has the detail.

## Against chainweb-node

A project, its tests and the playground run against a Haskell
chainweb-node 3.2.1 development network as well as against `pact devnet`.

The image, built once from the release binaries in
`../kadena-refs/bin` (`docker build -t cw-node:3.2.1 .` there, amd64,
emulated on Apple Silicon):

```
FROM ubuntu:22.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y \
  --no-install-recommends ca-certificates libmpfr6 libgmp10 libssl3 \
  libsnappy1v5 zlib1g liblz4-1 libbz2-1.0 libgflags2.2 zstd libzstd1 \
  sqlite3 curl && rm -rf /var/lib/apt/lists/*
COPY chainweb-3.2.1/chainweb-node chainweb-3.2.1/compact /cw/
COPY chainweb-mining-client-0.8/chainweb-mining-client-0.8/chainweb-mining-client /cw/
```

The network, on port 18490, with a block on every chain every two
seconds:

```
docker network create cwup
docker volume create cwup-db
docker run -d --name cwup-node --network cwup --platform linux/amd64 \
  -p 127.0.0.1:18490:1848 -v cwup-db:/db cw-node:3.2.1 /cw/chainweb-node \
  --chainweb-version=development --database-directory=/db --disable-pow \
  --enable-mining-coordination \
  --mining-public-key=f89ef46927f506c70b6a58fd322450a936311dc6ac91f4ec3d8ef949608dbf1f \
  --service-port=1848 --service-interface=0.0.0.0 --p2p-port=1789 \
  --enable-private --header-stream --allowReadsInLocal --log-level=warn \
  --disable-telemetry-logger
docker run -d --name cwup-miner --network cwup --platform linux/amd64 \
  --entrypoint /cw/chainweb-mining-client cw-node:3.2.1 \
  --public-key=f89ef46927f506c70b6a58fd322450a936311dc6ac91f4ec3d8ef949608dbf1f \
  --node=cwup-node:1848 --worker=constant-delay \
  --constant-delay-block-time=2 --thread-count=1 --log-level=warn --no-tls
```

How a project reaches it:

- Deploys: a local network in `pact.toml` with `port = 18490` and
  `chains = "twenty"`; `pact deploy --network <it>` defines the
  namespace, funds the development accounts and installs the modules
  through `sender00`, as on `pact devnet`.
- JS tests: `pact test --node http://127.0.0.1:18490`. The node has no
  `/dev/*` routes, so the tests run as on a remote network: a principal
  namespace and fresh funded accounts per worker, timeouts in blocks,
  and tests that need `snapshot` or `time` skipped.
- The playground: "A node by its URL…" in the network menu; it deploys
  to every chain the node's `/info` lists.

The Chainweb Revolution reference (chainweb-node `evm/main` and
kadena-reth) runs from pinned images through `just revolution-record`
and `just revolution-live`; `crates/pactbox-chainweb-fixtures/README.md` has
the details.

## Fuzzing

`fuzz/` holds a coverage-guided target for each decoder of bytes a peer or
a client sends: headers and work, payloads, SPV proofs, stored CBOR rows,
EVM RLP, commands, the P2P JSON bodies, and Pact source. `just fuzz
<target> <seconds>` seeds the target from the recorded fixtures and runs
it; it needs `cargo-fuzz` and a nightly toolchain. The nightly workflow
runs all of them, with the conformance tests on new seeds.

## Testing natives

Additions to the REPL must leave every existing script behaving as it did.
A new native is a host native the reference lacks: it is appended after
the reference's natives (whose positions a module hash encodes), it does
not take part in the native-shadowing check, and a script's own top-level
`defun` or `defconst` of the same name wins over it. Names stay in the
`expect-` family, which no script in the reference suites or the corpus
uses for its own definitions.

### Added: `expect-emitted`

    (expect-emitted doc event)
    (expect-emitted doc event params)

Passes when the events `env-events` would return include `event` (a
qualified name, or a bare one to match any module) with exactly `params`
when given. It reads the events without clearing them.

Why: checking events with `expect` means comparing the whole
`env-events` list, module hashes included, in order. Test suites work
around it with helper modules (marmalade-ng ships an `ev-analyzer`
module for exactly this). A failure lists what was emitted, and when one
event of that name was emitted with other parameters, where they differ.

### Not added, and why

- **Deep equality with a diff.** `expect` already compares structurally;
  what was missing was the diff, which the model now carries for every
  failed `expect` without a new native.
- **Approximate decimal equality.** Pact decimals are exact, and the
  chain rounds explicitly; `(expect "fee" 0.5 (round fee 12))` states the
  precision the contract itself enforces.
- **Named tests and groups apart from transactions, setup and
  teardown.** A transaction is the group, the forms before a test are its
  setup and `rollback-tx` is its teardown. A grouping native would be a
  second way to say what a transaction says.
- **skip, only and tags.** Selection belongs to the runner: `--name`,
  `FILE:LINE`, `--filter` and the editor's run lenses select without
  editing the script.
- **Snapshots.** A snapshot needs a writable store beside each script
  and an update mode in every host (CLI, language server, playground).
  The failure detail already prints the received value as a literal to
  paste into the `expect`, which keeps the expectation in the script
  where a reviewer reads it.
