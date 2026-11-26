# Performance

How fast our Pact pipeline runs compared with the reference (pact 5.4.1),
where our time goes, and what to change first. Numbers here were measured
on 2026-11-26, after the second round of changes; rerun the harness
before quoting them.

In short, after the second round of changes: driven through the same
HTTP client, our server is 4.7 to 13 times faster than the reference's on
contract transactions (coin, marmalade, module deployment) and 3.6 to 25
times on pure computation, against the reference's first-round figures;
in batched throughput it is 8 to 33 times faster. In process, a coin
transfer takes 48 us (it took 128), 41 per cent of it verifying the
ed25519 signature, and a marmalade transfer 65 us (it took 388). Each
request through our server still costs about 40 us of thread hand-offs,
now most of a single request's latency. "Changes in the second round"
below gives each change's effect and the evaluator's design.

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
| unit | 43.2 | 87.7 | 2.0 | 18,114 | 8,728 | - | - | 4.3 |
| coin-transfer | 94.6 | 527.7 | 5.6 | 10,209 | 1,862 | 19,629 | 2,380 | 47.6 |
| coin-balance | 48.0 | 460.6 | 9.6 | 18,371 | 2,119 | - | - | 6.5 |
| deploy-coin | 587.7 | 3,317.7 | 5.6 | 1,661 | 299 | - | - | 507.5 |
| marmalade-mint | 120.9 | 2,398.6 | 19.8 | 7,841 | 388 | 15,279 | 507 | 55.5 |
| marmalade-transfer | 150.0 | 1,925.1 | 12.8 | 5,646 | 453 | 12,789 | 382 | 65.3 |
| deploy-corpus (mean) | 315.1 | 1,179.2 | 3.7 | 3,172 | 848 | - | - | 165.9 |
| defpact (3 commands) | 147.2 | 369.7 | 2.5 | 5,904 | 2,535 | - | - | 23.2 |
| keyset | 155.9 | 186.1 | 1.2 | 6,186 | 5,079 | - | - | 113.0 |
| loop-list | 1,420.7 | 7,096.3 | 5.0 | 699 | 139 | - | - | 1,358.7 |
| loop-string | 843.3 | 3,700.3 | 4.4 | 1,185 | 286 | - | - | 767.9 |
| loop-decimal | 4,695.0 | 130,549.1 | 27.8 | 212 | 6 | - | - | 4,491.4 |
| loop-object | 958.2 | 4,240.5 | 4.4 | 1,039 | 244 | - | - | 833.0 |
| loop-defun | 1,056.7 | 5,045.5 | 4.8 | 939 | 204 | - | - | 985.8 |

Ops/s are over the summed latencies. Batched is `/send` with 100 commands
per request, which amortises the per-request cost; it is each server's
best throughput for committed transactions.

Other agents' builds ran throughout (load average 7 to 9), and the
reference suffered more from it than in the first round: its `unit` took
87.7 us against 42.2 then, coin-transfer 527.7 against 447.4. Against the
first round's reference figures, from a quieter machine, our server is
4.7 times faster on coin-transfer, 8.0 on coin-balance, 5.0 on
deploy-coin, 13.3 on marmalade-mint, 11.1 on marmalade-transfer, 2.9 on
deploy-corpus (mean), 2.5 on the defpact, 1.15 on keyset and 3.6 to 24.6
on the loops; those are the ratios to quote.

Our server adds about 40 us per request to the in-process path, as
before (thread wake-ups between the client, the tokio worker and the
evaluator thread, not CPU). It is now most of a single request's latency:
a coin transfer is 48 us in process and 95 through the server. Batches
amortise it: 19,600 coin transfers per second against the reference's
2,400.

### REPL scripts (per operation with start-up amortised, microseconds)

| workload | ops | ours | reference | speed-up | ours setup ms | reference setup ms | ours peak RSS MiB | reference peak RSS MiB |
|---|---|---|---|---|---|---|---|---|
| unit | 2000 | 7.2 | 30.3 | 4.1 | 4 | 29 | 7 | 86 |
| coin-transfer | 2000 | 21.8 | 734.5 | 33.5 | 6 | 44 | 11 | 117 |
| coin-balance | 2000 | 9.3 | 539.9 | 57.9 | 6 | 43 | 10 | 97 |
| deploy-coin | 300 | 436.8 | 4,731.1 | 10.8 | 4 | 31 | 32 | 339 |
| marmalade-mint | 2000 | 33.7 | 3,111.1 | 92.2 | 11 | 129 | 18 | 176 |
| marmalade-transfer | 2000 | 35.6 | 3,258.2 | 91.4 | 12 | 142 | 17 | 144 |
| defpact | 600 | 28.4 | 189.2 | 6.6 | 4 | 29 | 8 | 90 |
| keyset | 2000 | 17.4 | 117.4 | 6.7 | 4 | 30 | 11 | 150 |
| loop-list | 100 | 1,413.3 | 53,170.5 | 37.6 | 4 | 30 | 6 | 84 |
| loop-string | 100 | 749.1 | 15,045.7 | 20.0 | 4 | 29 | 6 | 73 |
| loop-decimal | 100 | 4,577.7 | 167,350.6 | 36.5 | 4 | 29 | 6 | 81 |
| loop-object | 100 | 904.5 | 27,648.3 | 30.5 | 4 | 31 | 6 | 75 |
| loop-defun | 100 | 1,023.0 | 32,368.5 | 31.6 | 4 | 30 | 6 | 80 |

Both REPLs refuse a module whose definitions shadow a native, which the
chain deploys, so `deploy-corpus` has no REPL row. The REPL setup column
includes process start: ours starts and runs a marmalade setup in 12 ms,
the reference in 129 to 142 ms. Peak resident memory is 6 to 32 MiB for us
and 73 to 339 MiB for the reference.

### Ours: backends, gas and allocations (p50 microseconds)

| workload | SQLite, free gas | memory, free gas | SQLite, table gas | allocs/op SQLite | KiB/op SQLite | allocs/op memory | KiB/op memory | peak live KiB |
|---|---|---|---|---|---|---|---|---|
| unit | 4.7 | 4.7 | 4.5 | 150 | 9 | 148 | 9 | 3 |
| coin-transfer | 47.4 | 41.6 | 50.6 | 590 | 54 | 513 | 48 | 11 |
| coin-balance | 6.9 | 6.0 | 7.4 | 233 | 18 | 220 | 17 | 4 |
| deploy-coin | 550.4 | 544.4 | 542.5 | 4,306 | 1,949 | 4,305 | 1,987 | 458 |
| marmalade-mint | 56.7 | 49.4 | 60.1 | 796 | 83 | 692 | 75 | 13 |
| marmalade-transfer | 68.8 | 54.7 | 69.3 | 976 | 104 | 772 | 87 | 15 |
| deploy-corpus | 54.2 | 49.8 | 57.3 | 1,391 | 532 | 1,378 | 541 | 972 |
| defpact | 23.0 | 17.2 | 22.2 | 577 | 38 | 557 | 39 | 3 |
| keyset | 119.6 | 116.9 | 116.6 | 412 | 36 | 410 | 36 | 12 |
| loop-list | 1,388.1 | 1,478.2 | 1,649.3 | 255 | 1,242 | 253 | 1,242 | 555 |
| loop-string | 762.3 | 755.4 | 820.2 | 32,227 | 1,074 | 32,225 | 1,074 | 197 |
| loop-decimal | 4,708.5 | 4,728.3 | 4,779.5 | 150,323 | 8,967 | 150,321 | 8,967 | 244 |
| loop-object | 931.2 | 894.5 | 1,039.2 | 15,231 | 1,244 | 15,229 | 1,244 | 244 |
| loop-defun | 1,007.6 | 1,103.0 | 1,196.6 | 5,218 | 377 | 5,218 | 377 | 240 |

Measured at load average 7, on the final code, so a few per cent noisier
than the round's other tables. Peak live KiB is the most heap any one
operation held above its starting point. With decoded modules cached, the
SQLite and memory columns differ only by row reads and writes: 1.1 to 1.3
times on transactions, against 5 to 9 times before. The table gas model
adds nothing measurable to transactions and 10 to 19 per cent to the
loops.

### Criterion

`cargo bench -p kda-pact-bench` ran before `GasArgs` lost its owned
fields, and agrees with the harness (SQLite, free gas, mean with 95 per
cent interval): unit 4.15 us [4.11, 4.19], coin-transfer 47.3 [47.1, 47.5],
coin-balance 6.54 [6.53, 6.56], deploy-coin 549 [530, 571],
marmalade-mint 73.8 [65.3, 84.0], marmalade-transfer 83.3 [79.3, 88.0],
defpact 23.3 [23.1, 23.4], keyset 114.2 [113.9, 114.6]. Loop-list takes 1.58
ms, loop-string 0.91, loop-decimal 4.80, loop-object 0.89, loop-defun
1.00. Parsing coin-v5 takes 64.0 us; parsing, lowering and type checking
it with its interfaces 588 us. The marmalade intervals are wide because
criterion's iterations keep growing the ledger table (see the read cost
below).

### Front end

From the first round; this round changed nothing the front end runs.

- Parsing all 17,125 corpus files (203 MiB): 820 ms, 20,900 files/s,
  247 MiB/s (1,410 files report a syntax error).
- Parsing, lowering and type checking the 291 latest chain-0 modules
  (2.1 MiB) after a preamble that loads the interfaces they use: 36.8 ms
  net of the preamble, 7,900 modules/s; 178 have no diagnostics. The
  reference has no equivalent path (its checker is not ours), so this is
  not compared.

## Changes in the second round

Each row is the state after that change and the ones above it: p50
microseconds in process (`ours`, SQLite, free gas), allocations per
operation where they were counted. Rows were measured while other builds
ran (load average 4 to 9), so differences under about 5 per cent are
noise. Allocations were counted at the baseline, after the first row,
after the compiled evaluator (which includes the module cache) and at the
end. The last row ran at load average 7.4 and is within noise of the
one before; with the table gas model it took loop-list from 1,781 to
1,649 us.

| change | coin-transfer | coin-balance | marmalade-transfer | deploy-coin | deploy-corpus (mean) | loop-list | loop-decimal | loop-object | loop-defun |
|---|---|---|---|---|---|---|---|---|---|
| baseline | 127.6 | 70.8 | 387.7 | 614.9 | 272.7 | 2,919.8 | 21,031.8 | 1,752.0 | 2,080.9 |
| allocs/op | 2,325 | 1,751 | 8,370 | 8,912 | 5,767 | 115,247 | 980,255 | 75,220 | 80,241 |
| decimal normalisation, transitive-dependency gas (5, 6) | 128.0 | 72.6 | 385.0 | 501.7 | 184.3 | 2,915.8 | 5,912.7 | 1,766.1 | 2,041.7 |
| allocs/op | 2,325 | 1,751 | 8,370 | 4,493 | 1,712 | 115,247 | 240,311 | 75,220 | 80,241 |
| decoded modules cached in `SqliteDb` (1) | 68.5 | 12.1 | 114.0 | 492.5 | - | - | - | - | - |
| compiled evaluator: frame slots, direct native calls, no per-expression allocation (3, 4) | 65.9 | 12.4 | 110.9 | 501.0 | 176.7 | 1,757.6 | 4,778.0 | 1,004.3 | 1,355.2 |
| allocs/op | 653 | 286 | 1,151 | 4,302 | 1,400 | 252 | 150,320 | 15,228 | 10,219 |
| SQLite statements prepared once | 49.5 | 9.3 | 81.5 | - | - | - | - | - | - |
| merged definition maps reused across transactions (2) | 46.1 | 6.5 | 65.4 | 486.7 | 161.7 | 1,413.8 | 4,440.3 | 848.4 | 1,186.9 |
| defuns applied without a closure | 47.6 | 6.5 | 65.3 | 507.5 | 165.9 | 1,358.7 | 4,491.4 | 833.0 | 985.8 |
| allocs/op | 590 | 233 | 976 | 4,306 | 1,391 | 255 | 150,323 | 15,231 | 5,218 |
| charges hold references, so gas off costs nothing (9) | 47.4 | 6.9 | 68.8 | 550.4 | 182.1 | 1,388.1 | 4,708.5 | 931.2 | 1,007.6 |

Overall: coin-transfer 2.7 times faster, coin-balance 10.9, marmalade-mint
6.5 (362.5 to 55.5 us), marmalade-transfer 5.9, deploy-coin 1.2,
deploy-corpus 1.6 (mean), defpact 1.8 (41.5 to 23.2), loop-list 2.1,
loop-string 1.4 (1,099.6 to 767.9), loop-decimal 4.7, loop-object 2.1,
loop-defun 2.1. Memory traffic fell with the allocations: coin-transfer
664 to 54 KiB per operation, loop-list 14,327 to 1,242, loop-decimal
58,592 to 8,967. `unit` and `keyset` are unchanged (4.4 and 113 us);
`unit` makes 7 more allocations, the compiled form of its one-literal
term.

### What each change is

- **Decimal normalisation** (`kda-pact-num`). `normalize` bounds the
  zeros it can strip by the mantissa's trailing binary zeros, which costs
  nothing, then strips 19 digits per division and the rest by halving
  steps, instead of one `quot_rem` by 10 per digit; a mantissa that ends
  in an odd digit is done without dividing. Big-integer operations borrow
  their operands instead of cloning them, and powers of ten up to 10^510
  are computed once. A property test checks places and mantissa against
  stripping one zero at a time (`tests/normalize.rs`), and `num-fuzz`
  against the reference binary passes 20,000 cases.
- **Transitive-dependency gas** (`gas::restrict_keys_cost`). The cost is
  worked out only when gas is metered (`charge_with`), and in the
  reference's `Double` arithmetic: `kda_pact_num::Double` performs each
  operation with MPFR at 53 bits, round to nearest, which is binary64 for
  these magnitudes. `ln_cost` and `sqrt_cost` use it too, so the 50-digit
  decimal logarithm is gone. Before switching, five deployments of 9 to
  500 definitions were recorded from the reference's gas log
  (`gas_log.expected.jsonl`); unit tests pin costs computed with the
  platform's `log`, including the pair nearest an integer
  (`645141, 14026`: 54001.0000000002) of every `m <= 20000, n <= 10^6`.
  The decimal series and binary64 agree on all of them, so nothing
  recorded changed.
- **Module cache** (`kda-pact-db-sqlite`). `SqliteDb` keeps each module
  as last committed, decoded, with the size of its stored row, so the
  VM's `ModuleOp::Load` charge is unchanged. A write drops the entry, and
  a module written in the open transaction is read from SQLite until the
  transaction ends, so a rolled-back or `/local` upgrade is never cached.
  Writes never fill it: after a reopen a new row can be shadowed by an
  older one with a higher id. With `Pragmas::Unchanged` another connection
  may write, so `PRAGMA data_version` is checked before a cached module is
  served; `Pragmas::Fast` holds an exclusive lock from the first read.
  Tests cover upgrades, rollbacks, `/local`, another connection and the
  shadowing quirk.
- **SQLite statements** (`kda-pact-db-sqlite`). A profile showed every
  cached `SELECT` re-prepared on every execution: SQLite 3.54 marks a
  parameter compared with `=` as plan-relevant, and rebinding it expires
  the statement. The connection now enables the query planner stability
  guarantee (`SQLITE_DBCONFIG_ENABLE_QPSG`); every query orders its rows,
  so no result can change. `BEGIN`, `COMMIT` and `ROLLBACK` are prepared
  once instead of parsed per transaction.
- **Compiled evaluator** (`kda-pact-vm`, `compile`). Described below.
- **Merged definitions** (`kda-pact-vm`, `state::Defs`). The loaded
  definitions map is shared copy-on-write, and the machine remembers the
  map each merge produced, keyed by the map merged into and the stored
  module (kept alive by the entry). A transaction running the same code
  as an earlier one loads the same modules in the same order, so its
  merges are lookups; the map, `len()` for `MergeDeps` and every lookup
  are what sequential inserts give. Saving and restoring the loaded state
  around governance and constant evaluation is a reference count instead
  of a map copy. At most 256 results are kept.
- **Charges without owned data** (`gas::GasArgs`). Integer operands,
  transcendental operands and Keccak chunk lengths are borrowed, so a
  charge has no destructor and an unmetered one compiles to the
  `gas.active()` test; before, each native call dropped a `GasArgs`
  through its drop glue even with gas off.
- **Defuns applied without a closure**. An application whose head is a
  top-level defun resolves it before the arguments, as evaluating the
  name did, and applies it directly; the closure is built only for a
  zero-argument partial application, which returns it.

### The compiled evaluator

Each IR body (a defun's, defcap's or defpact step's, a transaction's
term) is compiled once into an arena of nodes: de Bruijn indices become
frame slots, literals become values, `create-user-guard` and
`enforce-one` targets are resolved, and an application whose head is a
native given exactly its arity becomes a direct call. A function runs in
a frame of slots on one value stack: parameters first, then captured
variables and `let` binders, each with its own slot, so a frame needs no
allocation and a variable is an index. A lambda copies the variables it
captures when it is created; Pact values are immutable and Pact has no
recursion, so this cannot be told apart from the shared environment list
it replaces, and frames are bounded by the call chain. Arguments travel
inline (`SmallVec` of four), and a native called directly gets them as a
slice without a closure, a span clone or a second vector.

It is a tree of resolved nodes walked by `match`, not bytecode and not
boxed Rust closures:

- Natives that take functions (`map`, `fold`, `filter`, `with-read`,
  `select`, `compose`, capabilities and guards) call back into the
  evaluator from Rust. A bytecode loop that avoids native recursion would
  need each of them turned into a resumable state machine, a rewrite of
  most natives for no gain on what the profile showed, which was
  allocation and environment walking, not dispatch.
- One node per IR expression keeps the reference's charge points, error
  spans and coverage counts in the same order by construction; the
  direct calls replay what the closure path did (the native's coverage,
  the mapped call site, the `Native` charge after the arguments).
- Boxed closures allocate per node and dispatch indirectly, and cannot be
  inspected; an enum `match` is as fast and stays debuggable. The tree is
  the input a bytecode pass would start from if dispatch becomes the cost.

`stacker` now runs at function entries and every sixteenth level of
nesting below one, instead of on every expression; the deep-nesting test
still passes on the test thread's stack.

Definitions compile on first use and stay compiled across transactions in
a cache keyed by the decoded definition (the address of its `Arc<Module>`
or `Arc<Def>`, which the entry keeps alive so the address cannot be
reused). With the module cache that is once per module version. It is not
keyed by module hash: two stored rows of one hash can carry different
spans, and spans reach error text. Entries whose module nothing else
holds are dropped whenever the cache has doubled. Transaction code is
compiled per transaction. The IR stays the source of truth: nothing is
stored compiled.

### Parity evidence

- `cargo test --workspace`: all pass, including the VM conformance
  recordings (results, events, log hashes, gas totals and gas logs from
  pact 5.4.1, now with five more deployment logs), the oracle-recorded
  SQLite storage and log-hash tests, and the REPL suites.
- The official `pact-tests` top level: 62 of 62 files, 1,387 expectations.
- `num-fuzz` against the reference binary: 20,000 cases, no mismatch.
- New tests: decimal normalisation against the old algorithm, double
  gas formulas, module cache invalidation, and closures capturing across
  frames, checked against the reference's server (where its REPL differs:
  a lambda returning a closure fails on chain).

## Where our time goes

Shares of samples per phase after the second round (macOS `sample`,
inclusive), allocator time charged to the phase that called it.

- **coin-transfer, SQLite.** Ed25519 verification 41 per cent (51.5
  inclusive of `Command::verify` and its JSON), evaluation 36: of that,
  user-table writes 9.2 (each reads the old row first, as the reference
  does) and reads 7.3, both mostly SQLite. Command JSON decode 4.3,
  lowering 2, compiling the transaction's term 0.3. Module loading is
  gone from the profile; `lookup_module_data` is 1.5.
- **marmalade-transfer, SQLite.** Evaluation 48 per cent, ed25519 29.
  User-table reads are 12: a user table is unique on `(txid, rowkey)`
  with no index on `rowkey`, so `WHERE rowkey = ? ORDER BY txid DESC
  LIMIT 1` walks the `(txid, rowkey)` index from the newest row back until
  it meets the key. The schema is the reference's and a test requires it
  byte for byte, so this is left as a proposal. Top-level name lookups
  (`top_level_value`, a B-tree search by fully qualified name) are 2.2.
- **deploy-corpus.** Lowering is the largest share (desugaring 15 per
  cent, definition ordering and dependency components 7, the new `@model`
  lowering 2.4), then module installation 23.5 (module hash 5), signature
  verification 17, command JSON 6.5, and the transaction-log hash 4.7.
- **Loops (`loop-list`).** All interpreter: node dispatch (`eval_node`)
  18 per cent, native calls 11, closure application 10, value clones and
  drops 12, `filter` 6. Allocation is no longer visible (255 per
  operation, the result lists). With the table gas model the same loops
  run 25 to 30 per cent slower: every native call prices its arguments.

## Proposals

Proposals 1, 3, 4, 5 and 6 of the first round are done, and 2 as far as
it is internal to the VM; 9 is done for the free gas path (`GasArgs`
holds references, so building and dropping one costs nothing). The rest,
ranked by expected gain on chain transactions. Every change keeps the
reference's charges, their amounts and their order relative to anything
that can fail.

1. **Ed25519 public-key decompression cache** (`kda-pact-crypto`, was
   8). Now 29 to 41 per cent of a contract transaction and 87 of
   `keyset`. Decompressing the key costs a field square root per
   verification; senders repeat, so a small cache keyed by the key bytes
   removes it. Batch verification stays out: it checks the cofactored
   equation, which accepts signatures donna rejects. Expected 15 to 25
   per cent of verification.
2. **An index on `rowkey` for user tables** (`kda-pact-db-sqlite`;
   needs a decision, it changes the schema the reference writes). A
   unique index on `(rowkey, txid)` turns each read into a seek. The
   reference reads such a database unchanged, but the replay test
   requires its schema byte for byte, and the reference's own writes
   would not maintain the index. Worth 7 to 12 per cent of contract
   transactions now, growing with the table.
3. **Resolve top-level names at lowering** (needs IR changes, next
   round's version of proposal 2). `NameKind::TopLevel` carries a module
   name, hash and definition name, so every call or constant reference
   is a B-tree search by fully qualified name in the merged map (2 to 4
   per cent of transactions) and every transaction still builds or looks
   up merged maps. Lowering could record, per module, the table of
   definitions it depends on (its own and its pinned dependencies, as
   `StoredModule::deps` already holds them) and resolve each name to an
   index into that table; the compiled body would then hold the
   definition itself. `ModuleOp::MergeDeps` needs only the counts, which
   stay. What must be kept: a name the module's table lacks (a Pact 4
   module whose dependencies were recorded shallowly) still resolves
   through the merged map, and errors keep naming the full name.
4. **Parse each command once** (`kda-pact-api`, `kda-pact-server`, was
   7). `Command::verify` parses the code and `Machine::exec` parses it
   again: 10 per cent of deployment.
5. **Metered gas on the hot path** (`kda-pact-vm`, `charge_metered`).
   With the table model, loops are 25 to 30 per cent slower than with
   gas off. Natives' flat costs could be a table lookup, and mapping a
   native's span to its call site compares spans on every charge.
6. **Spans shared with the IR** (`kda-pact-ir`). Compiled code copies
   each expression's span (24 bytes); if the IR kept spans in an
   `Arc<[Span]>` per body, the compiled form could share them.
7. **Command JSON** (`kda-pact-api`, was 10). Decoding builds
   `JsonPath` segments on every field; build them only on failure.
8. **Fewer thread hand-offs per request** (`kda-pact-server`, was 11).
   About 40 us per request, now most of a single request's latency (a
   coin transfer is 48 us in process and 95 through the server).

The bench's `Node` repeats what `kda-pact-server`'s `exec::execute` does
(payload to `TxEnv`, signers to `QualCap`s, result to `CommandResult`),
because that function is crate-private. Making it public, or moving it
next to the command types, would leave one implementation for the bench
and the server to share.

The test protecting each change is the existing conformance suite plus
the gas goldens; the harness here is the evidence that it helped.
