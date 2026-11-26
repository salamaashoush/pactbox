# Performance

How fast our Pact pipeline runs compared with the reference (pact 5.4.1),
where our time goes, and what to change first. Numbers here were measured
on 2026-11-26; rerun the harness before quoting them.

In short: driven through the same HTTP client, our server is 2.5 to 4.2
times faster than the reference's on contract transactions (coin,
marmalade, module deployment), 2 to 5.6 times faster on pure computation,
and 2.6 to 4.5 times faster in batched throughput. Both servers spend about
42 us per request on HTTP and thread hand-offs. Half or more of our own
time on a SQLite database goes to decoding the same stored module again in
every transaction, and the interpreter spends 30 to 40 per cent of loop
time in the allocator.

## Method

### Harness

`crates/kda-pact-bench` defines each workload once as signed commands
(setup commands, then one or more commands per operation) and runs them
through four drivers:

- **Servers over HTTP**: the reference's `pact -s` (a child process) and
  ours (`kda-pact-server::serve_blocking` on a thread of the bench
  process), each with an in-memory database, driven by the same client:
  one HTTP/1.1 request per command on a kept-alive connection, sent in
  one write, sequentially. Each `/send` is followed later by `/poll` to
  check that every command succeeded; `/local` results are checked as they
  arrive. Both servers run each command with free gas, verify signatures
  and record the request in their history.
- **Ours in process** (`Node`): what a server does with a request, minus
  HTTP and the request history. The command JSON is decoded and
  verified (payload, code, hash, ed25519 signatures), run with
  `Machine::exec` or `Machine::continue_pact` over `SqliteDb` in memory
  (or `MemoryDb`), and its result encoded as command-result JSON. Free gas
  unless stated.
- **REPL**: the same transactions rendered as a `.repl` script
  (`env-data`, `env-sigs`, `env-hash`, `begin-tx`, code, `commit-tx` or
  `rollback-tx`), run by both binaries under `/usr/bin/time -l`. A run of
  the setup alone and a run of setup plus every operation, each best of 3;
  their difference over the operation count is the cost of one operation
  with process start and setup amortised.

Our numbers come from per-operation `Instant` timings (first 10 per cent,
at most 50, discarded as warm-up) summarised as mean and percentiles in
integer nanoseconds. The criterion bench (`benches/pipeline.rs`) times the
same workloads through `Node` with criterion's statistics. Allocation
counts come from a build with `--features count-allocations`, which
installs `allocation-counter`'s counting allocator; timings from that build
are not used. Profiles are macOS `sample` call graphs of
`kda-pact-bench profile` (release with line tables), attributed to phases
by the innermost matching frame, with allocator time charged to its caller.

```sh
cargo build --release -p kda-pact-bench -p kda-pact-cli
target/release/kda-pact-bench ours [WORKLOAD...] [--backend sqlite|memory] [--gas free|table]
target/release/kda-pact-bench server [WORKLOAD...]        # the reference's
target/release/kda-pact-bench ours-server [WORKLOAD...]   # ours, same client
target/release/kda-pact-bench repl [WORKLOAD...] --runs 3
target/release/kda-pact-bench frontend
cargo run --release -p kda-pact-bench --features count-allocations -- ours
cargo bench -p kda-pact-bench
```

### Workloads

Inputs come from `../kadena-refs`: coin-v5 and marmalade from
`pact-5/pact-tests/pact-tests`, mainnet modules from `pact-corpus`.

- `unit`: `1` through `/local`, the fixed cost of a request.
- `coin-transfer`: setup deploys fungible-v2, fungible-xchain-v1 and
  coin-v5, then funds eight accounts through `coin.coinbase` under
  `coin.COINBASE` in the deploying transaction (module admin is held
  there). Each operation is `(coin.transfer a b 1.0)` signed by the
  sender's ed25519 key scoped to `coin.TRANSFER`.
- `coin-balance`: `coin.get-balance` through `/local`.
- `deploy-coin`: coin-v5 deployed through `/local`, which rolls it back.
- `marmalade-mint`, `marmalade-transfer`: the marmalade-v2 setup from the
  reference's `marmalade.repl` (root modules, `ns`, kip and util
  interfaces, ledger, policy manager, concrete policies, ledger upgrade) as
  28 signed transactions, a token with no policies, then
  `marmalade-v2.ledger.mint` scoped to `MINT`, or `transfer` scoped to
  `TRANSFER` between two `k:` accounts.
- `deploy-corpus`: on top of the marmalade setup plus every namespace the
  chain-0 corpus uses, each of the 291 latest chain-0 modules is deployed
  through `/local`. The 136 that deploy on their own (their dependencies
  are in the setup) are the operations; all 136 succeed on both
  implementations.
- `defpact`: a three-step defpact with `yield` and `resume`; an operation
  is the exec and two continuation commands.
- `keyset`: `(enforce-guard (read-keyset 'ks))` of a five-key `keys-all`
  keyset, signed by all five keys, through `/local`.
- `loop-list`: `map`, `filter`, `fold` over `(enumerate 1 10000)`.
- `loop-string`: `format`, `int-to-str`, `take`, `concat` over 2,000.
- `loop-decimal`: `(round (+ (* a 1.000001) (/ (dec x) 7.0)) 12)` folded
  over 5,000.
- `loop-object`: build `{'a: x, 'b: (* x 2)}` and read `'b`, 5,000 times.
- `loop-defun`: 5,000 calls of a module's typed `defun` from a lambda.

### What is comparable

- **Server table**: the comparable numbers. Same commands, same client,
  same endpoints; both sides decode, verify signatures, parse, run the
  chain evaluator with free gas over in-memory SQLite, record the request
  and encode a result. The `unit` row is the fixed cost of a request. The
  in-process column shows what our server's HTTP and history add.
- **REPL table**: comparable as scripts, but the reference REPL runs a
  separate, slower evaluator than its server (`loop-list` takes 59 ms per
  operation in its REPL and 7 ms in its server), checks no signatures, and
  uses its in-memory database. These ratios therefore overstate our lead on
  the chain path; use them for start-up, setup and memory.
- **Ours-only tables** (backends, gas, allocations, profiles, criterion):
  not comparable with the reference.

The machine is an Apple M5 Max (18 cores, 48 GiB), macOS, rustc 1.100.0,
release profile (`opt-level = 3`, no LTO), and the reference's arm64
binary. Other builds ran on the machine during the runs (load average 3 to
6); medians are therefore the figures to trust. Two earlier reference runs
are discarded: one at load average 12, and one whose client wrote each
request in several small TCP writes, which added about 50 us per request
(the reference's `unit` measured 93 us instead of 42).

## Results

### Server path (per operation, microseconds, p50)

| workload | ours | reference | speed-up | ours ops/s | reference ops/s | ours batched ops/s | reference batched ops/s | ours in process |
|---|---|---|---|---|---|---|---|---|
| unit | 46.7 | 42.2 | 0.9 | 18,992 | 20,924 | - | - | 4.2 |
| coin-transfer | 180.7 | 447.4 | 2.5 | 5,504 | 2,209 | 7,358 | 2,823 | 128.9 |
| coin-balance | 114.2 | 384.8 | 3.4 | 7,484 | 2,563 | - | - | 74.9 |
| deploy-coin | 697.9 | 2,946.4 | 4.2 | 1,407 | 335 | - | - | 643.0 |
| marmalade-mint | 434.1 | 1,610.6 | 3.7 | 2,249 | 562 | 2,784 | 620 | 369.2 |
| marmalade-transfer | 500.1 | 1,660.5 | 3.3 | 1,960 | 549 | 2,475 | 592 | 385.2 |
| deploy-corpus (mean) | 374.9 | 900.9 | 2.4 | 2,666 | 1,109 | - | - | 279.2 |
| defpact (3 commands) | 171.1 | 365.3 | 2.1 | 5,586 | 2,658 | - | - | 43.8 |
| keyset | 149.3 | 179.1 | 1.2 | 6,559 | 5,476 | - | - | 111.0 |
| loop-list | 2,949.4 | 6,138.5 | 2.1 | 339 | 161 | - | - | 2,928.0 |
| loop-string | 1,176.2 | 3,013.4 | 2.6 | 849 | 347 | - | - | 1,098.7 |
| loop-decimal | 20,730.0 | 115,693.4 | 5.6 | 48 | 8 | - | - | 21,259.2 |
| loop-object | 1,836.7 | 3,442.5 | 1.9 | 546 | 297 | - | - | 1,778.5 |
| loop-defun | 2,126.7 | 4,316.9 | 2.0 | 460 | 229 | - | - | 2,055.9 |

Ops/s are over the summed latencies. Batched is `/send` with 100 commands
per request, which amortises the per-request cost; it is each server's
best throughput for committed transactions. The p50 of `deploy-corpus` is
close on both sides (371 against 412 us) because most corpus modules are
small and the per-request cost dominates them; the mean is the fairer
figure.

Net of the per-request cost (42 us for the reference, 4 us in process for
us), the engines compare as follows. Coin-transfer 405 against 125 us (3.2 times),
coin-balance 343 against 71 (4.8), deploy-coin 2,904 against 639 (4.5),
marmalade-mint 1,568 against 365 (4.3), marmalade-transfer 1,618 against
381 (4.2), the defpact's three commands 239 against 31 (7.7), and keyset
137 against 107 (1.3; five ed25519 verifications, about 25 against 21 us
each).

Our server adds about 42 us per request to the in-process path, the
reference's whole fixed cost. A profile of `unit` requests shows the
server almost idle: the time is thread wake-ups between the client, the
tokio worker and the evaluator thread (`__psynch_cvwait`,
`semaphore_wait_trap`), not CPU. It costs single-request latency only;
batches amortise it.

Tail latency: the reference's p99 is 1.3 to 1.7 times its p50 on
transactions and its maximum reaches 3.1 ms on coin-transfer (GHC
collections); ours is 1.1 to 1.3 times, maximum 257 us.

### REPL scripts (per operation with start-up amortised, microseconds)

| workload | ops | ours | reference | speed-up | ours setup ms | reference setup ms | ours peak RSS MiB | reference peak RSS MiB |
|---|---|---|---|---|---|---|---|---|
| unit | 2000 | 5.6 | 22.6 | 3.9 | 3 | 30 | 6 | 86 |
| coin-transfer | 2000 | 27.7 | 686.9 | 24.7 | 4 | 31 | 10 | 117 |
| coin-balance | 2000 | 11.8 | 502.4 | 42.2 | 5 | 29 | 9 | 97 |
| deploy-coin | 300 | 512.5 | 4,248.1 | 8.2 | 3 | 28 | 32 | 339 |
| marmalade-mint | 2000 | 46.6 | 2,927.1 | 62.7 | 12 | 105 | 17 | 176 |
| marmalade-transfer | 2000 | 54.8 | 3,137.8 | 57.2 | 13 | 122 | 16 | 144 |
| defpact | 600 | 35.2 | 267.2 | 7.5 | 6 | 30 | 7 | 90 |
| keyset | 2000 | 20.4 | 157.0 | 7.6 | 5 | 32 | 11 | 150 |
| loop-list | 100 | 3,920.7 | 59,028.2 | 15.0 | 5 | 32 | 7 | 84 |
| loop-string | 100 | 1,198.3 | 12,446.6 | 10.3 | 3 | 29 | 5 | 73 |
| loop-decimal | 100 | 21,865.6 | 156,925.1 | 7.1 | 3 | 30 | 6 | 81 |
| loop-object | 100 | 1,787.2 | 25,395.2 | 14.2 | 3 | 30 | 5 | 75 |
| loop-defun | 100 | 2,196.3 | 28,367.5 | 12.9 | 3 | 28 | 6 | 80 |

Both REPLs refuse a module whose definitions shadow a native, which the
chain deploys, so `deploy-corpus` has no REPL row. The REPL setup column
includes process start: ours starts and runs a marmalade setup in 13 ms,
the reference in 105 to 122 ms. Peak resident memory is 5 to 32 MiB for us
and 73 to 339 MiB for the reference.

### Ours: backends, gas and allocations (p50 microseconds)

| workload | SQLite, free gas | memory, free gas | SQLite, table gas | allocs/op SQLite | KiB/op SQLite | allocs/op memory | KiB/op memory | peak live KiB |
|---|---|---|---|---|---|---|---|---|
| unit | 4.2 | 4.1 | 4.8 | 143 | 8 | 143 | 8 | 3 |
| coin-transfer | 128.9 | 46.6 | 137.7 | 2,324 | 664 | 789 | 88 | 13 |
| coin-balance | 74.9 | 8.2 | 76.6 | 1,751 | 598 | 280 | 28 | 12 |
| deploy-coin | 643.0 | 563.3 | 672.9 | 8,581 | 2,169 | 8,484 | 2,187 | 459 |
| marmalade-mint | 369.2 | 62.5 | 360.7 | 8,017 | 2,410 | 1,023 | 124 | 32 |
| marmalade-transfer | 385.2 | 71.4 | 390.8 | 8,370 | 2,452 | 1,276 | 157 | 32 |
| deploy-corpus | 250.6 | 222.8 | 251.1 | 6,190 | 902 | 5,839 | 785 | 1,314 |
| defpact | 43.8 | 16.7 | 42.8 | 791 | 96 | 593 | 46 | 10 |
| keyset | 111.0 | 113.0 | 111.8 | 409 | 36 | 409 | 36 | 12 |
| loop-list | 2,928.0 | 3,288.3 | 3,128.4 | 115,247 | 14,327 | 115,247 | 14,327 | 554 |
| loop-string | 1,098.7 | 1,248.1 | 1,138.5 | 54,220 | 3,933 | 54,220 | 3,933 | 196 |
| loop-decimal | 21,259.2 | 21,473.0 | 22,362.8 | 980,255 | 58,592 | 980,255 | 58,592 | 243 |
| loop-object | 1,778.5 | 1,746.9 | 1,929.8 | 75,220 | 8,743 | 75,220 | 8,743 | 243 |
| loop-defun | 2,055.9 | 2,358.8 | 2,179.5 | 80,241 | 9,797 | 80,214 | 9,791 | 240 |

Peak live KiB is the most heap any one operation held above its starting
point. The memory backend keeps modules decoded, so the SQLite and memory
columns differ by what module loading costs: 9 times for `coin-balance`,
5.4 times for `marmalade-transfer`. The table gas model adds 2 to 8 per
cent.

### Criterion

`cargo bench -p kda-pact-bench` (SQLite, free gas, mean with 95 per cent
interval) agrees with the harness: unit 4.09 us [4.06, 4.12],
coin-transfer 129.2 [129.0, 129.5], coin-balance 97.6 [91.2, 104.4],
deploy-coin 641 [625, 662], marmalade-mint 372 [367, 379],
marmalade-transfer 386 [384, 388], defpact 42.9 [42.8, 43.0], keyset 111.6
[110.9, 112.4]; loop-list 2.96 ms, loop-string 1.12, loop-decimal 23.8,
loop-object 2.07, loop-defun 2.48. Parsing coin-v5 takes 76.7 us; parsing,
lowering and type checking it with its interfaces 691 us.

### Front end

- Parsing all 17,125 corpus files (203 MiB): 820 ms, 20,900 files/s,
  247 MiB/s (1,410 files report a syntax error).
- Parsing, lowering and type checking the 291 latest chain-0 modules
  (2.1 MiB) after a preamble that loads the interfaces they use: 36.8 ms
  net of the preamble, 7,900 modules/s; 178 have no diagnostics. The
  reference has no equivalent path (its checker is not ours), so this is
  not compared.

## Where our time goes

Shares of samples per phase, allocator time charged to the phase that
called it.

- **coin-transfer, SQLite.** Loading coin from the database is half of the
  transaction: `read_stored_module` 37 per cent inclusive (CBOR decode of
  the stored module 34 per cent, the SQLite read of its blob most of the
  rest), dropping the previous transaction's decoded modules in
  `reset_state` 8.6 per cent and the IR drop 7.6 per cent. Ed25519
  verification 13.4, the interpreter 12.4, command JSON decode 4.2. The
  allocator's own time is 21 per cent of all samples.
- **coin-transfer, memory.** Ed25519 verification 43.5 per cent (52.7
  inclusive of `Command::verify`), interpreter 30.7, command JSON decode
  9.9. `merge_loaded` 5.3 per cent: every transaction copies every
  definition of coin and its dependencies into a
  `BTreeMap<FullyQualifiedName, DefRef>`.
- **marmalade-transfer, SQLite.** Module loading is about 79 per cent:
  CBOR decode 53.5, IR drop 11.7, SQLite 14.0. The interpreter is 9.9.
- **marmalade-transfer, memory.** Interpreter 46.9 per cent, ed25519 27.7.
  `merge_loaded` 16.2 per cent inclusive, its B-tree inserts mostly
  `memcmp` of module names, definition names and 32-byte hashes, and
  module lookup 18.4 per cent inclusive.
- **deploy-coin.** Parsing 28.7 per cent, of which half is a second parse
  of the same code: `Command::verify` parses it (624 samples) and
  `Machine::exec` parses it again (597). Lowering 22.5, decimal arithmetic
  17.9, module hash, size and encode 10.8, Blake2 7.9.
- **deploy-corpus.** Decimal arithmetic 38.8 per cent, all in
  `gas::restrict_keys_cost`, which `install_module` evaluates through
  `charge` (not `charge_with`), so it runs with gas off too, and which
  computes `ln` as a 50-digit decimal series with a full `Decimal::div`
  per term. Parsing 19.9, lowering 15.4.
- **defpact.** Commands are tiny, so fixed costs dominate: command JSON
  decode 38 per cent (13.8 of it allocator), result encoding 12.9, Blake2
  12.1.
- **keyset.** Ed25519 87 per cent; `pow2k` and field multiplication in
  point decompression and the final compression.
- **Loops.** The interpreter is 80 to 86 per cent and the allocator 30 to
  38 per cent of everything. In `loop-list`: allocations inside
  `Machine::apply` 11.8 per cent (argument vectors, `Locals` cells),
  `eval_expr` 11.4 plus 7.2 allocator, `call_native_at` 6.1 plus 3.6,
  `native_closure` 6.2 (an `Rc<Closure::Native>` and a span clone for every
  builtin in head position, mostly allocator), value drops through `take_owned_children` 5.4,
  `charge_logged` 4.8 with gas off (building and dropping `GasArgs`),
  `stacker::maybe_grow` 2.9 on every expression, `Code::body` 2.2
  (re-selecting the body through `DefView` on every expression). A list
  operation over 10,000 elements makes 115,000 allocations.
- **loop-decimal.** 88 per cent in `kda-pact-num`: `Decimal::div` scales
  the numerator by 10^255, divides, then `normalize` strips trailing zeros
  one `quot_rem` by 10 at a time, each allocating a big integer; 196
  allocations per loop iteration.

## Proposals

Ranked by expected gain on chain transactions. Every change keeps the
reference's charges, their amounts and their order relative to anything
that can fail.

1. **Cache decoded modules across transactions** (`kda-pact-db-sqlite`,
   then the compiled-module cache `architecture.md` plans). Today every
   transaction decodes each module it touches from CBOR and drops it at
   the next `reset_state`. `SqliteDb` is the only writer of its modules
   table, so it can keep `Arc<StoredModule>` and the stored size per
   module name, filled on read and write and discarded on rollback; the
   VM keeps charging `ModuleOp::Load` with the same byte size at the same
   point. Expected: SQLite numbers drop to the memory backend's,
   `coin-transfer` 129 to about 50 us (2.6 times), `coin-balance` 75 to
   about 9 us, `marmalade-transfer` 385 to about 75 us (5 times), and two
   thirds fewer allocations. Keying by module hash then lets compiled
   code (proposal 4) be shared across transactions and threads.
2. **Stop flattening definitions per transaction** (`machine.rs`
   `merge_loaded`, `state.rs` `Loaded::defs`). Resolve a name once, at
   lowering, to a module slot and definition index in an immutable
   per-module table shared through the cache, and keep loaded modules as a
   small map of `Arc`s. `ModuleOp::MergeDeps(loaded, new)` only needs the
   two counts, which stay available. Expected 10 to 20 per cent on
   transactions that touch large dependency graphs (16 per cent of
   `marmalade-transfer`), and an end to per-call `FullyQualifiedName`
   construction and B-tree lookups in `top_level_value`.
3. **Direct native calls** (`eval_app`, `apply_native`). When the head is
   `Expr::Builtin` and the call is saturated, evaluate the arguments into
   an inline buffer and call the native without building an
   `Rc<Closure::Native>`, an empty argument `Vec`, a second `Vec` in
   `apply_native` and a span clone. The `Native` charge stays after the
   arguments are evaluated, as now; partial application keeps the closure
   path. Expected 15 to 25 per cent on loops and a third of their
   allocations.
4. **Resolved slots instead of de Bruijn lists, then a compiled
   evaluator** (`value.rs` `Locals`, `machine.rs`). Locals are an `Rc`
   linked list: one allocation per bound value and an O(depth) walk per
   variable. Slots in a frame vector, with closures capturing the slots
   they use, remove both; holding the body reference in the frame removes
   `Code::body`, and checking the stack at frame push rather than in every
   `eval` removes `stacker` from the hot path. Together with 3 this is the
   closure-compiled or bytecode evaluator the architecture describes; the
   gas points are applications, natives and constructions, which a
   compiled form keeps. Expected 2 to 3 times on loops and 20 to 40 per
   cent of interpreter time on contracts.
5. **Decimal normalisation** (`kda-pact-num` `Decimal::normalize`,
   `from_ratio`). Strip trailing zeros in large steps (divide by 10^19
   while divisible, then smaller powers) or with GMP's factor removal
   through `rug`, which is already linked, instead of up to 255 divisions
   by 10. The value is identical, so nothing observable changes. Expected
   5 to 10 times on division-heavy decimal code.
6. **Transitive-dependency gas** (`gas::restrict_keys_cost`,
   `interpret.rs`). Charge it through `charge_with` so nothing is computed
   when gas is off. Then replace the 50-digit decimal `ln` series: the
   reference computes `ceiling (m * log (n / m + 1)) * 200` in `Double`,
   which MPFR at 53 bits (already linked for `ln` and `exp`) reproduces
   operation by operation; the current series only approximates that
   rounding, so pin both against recorded reference costs before
   switching. Expected 1.3 to 1.6 times on deployment (39 per cent of
   `deploy-corpus`, 18 of `deploy-coin`).
7. **Parse each command once** (`Machine::exec`). `Command::verify`
   already returns the `Parse`; an entry point that takes it (with the
   line index) saves 10 per cent of deployment and about 1 per cent of
   other transactions.
8. **Ed25519 public-key decompression cache** (`kda-pact-crypto`).
   Decompressing the key costs a field square root per verification;
   senders repeat, so a small cache keyed by the key bytes removes it.
   Batch verification is not an option: it checks the cofactored equation,
   which accepts signatures donna rejects. Expected 15 to 25 per cent of
   verification, which is 13 to 87 per cent of our transaction time; we
   are only slightly ahead of the reference here (21 against 25 us per
   signature).
9. **Gas bookkeeping with gas off** (`charge_logged`). Every application
   and native call builds a `GasArgs`, a large enum holding `Cow`s, moves
   it into `charge_logged` and drops it there, even though the first thing
   it does is return when gas is off. Test `gas.active()` inline at the
   call site, as `charge_with` does. About 5 per cent of loop time with
   free gas; with the table model the gas share is 11 per cent of
   `loop-list`, worth a look once 3 and 4 have shrunk the rest.
10. **Command JSON** (`kda-pact-api`). Decoding builds `JsonPath` segments
    for error messages on every field; build the path only when decoding
    fails. A few microseconds per command, a third of a continuation's
    cost.
11. **Fewer thread hand-offs per request** (`kda-pact-server`). Each
    request crosses from the connection's tokio worker to the evaluator
    thread and back, about 42 us of wake-up latency against 4 us of work
    for a trivial command. Answering `/local` and single-command `/send`
    with less cross-thread signalling (or spinning briefly before
    parking) would make our single-request latency a fraction of the
    reference's instead of equal to it. Throughput under batching is
    unaffected.

The bench's `Node` repeats what `kda-pact-server`'s `exec::execute` does
(payload to `TxEnv`, signers to `QualCap`s, result to `CommandResult`),
because that function is crate-private. Making it public, or moving it
next to the command types, would leave one implementation for the bench
and the server to share.

The test protecting each change is the existing conformance suite plus
the gas goldens; the harness here is the evidence that it helped.
