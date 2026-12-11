# Performance

How fast our Pact pipeline runs compared with the reference (pact 5.4.1),
where our time goes, and what to change first. Numbers here were measured
on 2026-11-26, after the third round of changes; rerun the harness
before quoting them.

In short, after the third round: driven through the same HTTP client, our
profile-guided server (`just pgo`) is 7.7 to 24 times faster than the
reference's on contract transactions (coin, marmalade, module deployment)
and 5.7 to 37 times on pure computation, against the reference's
first-round figures; batched, it commits 11 to 41 times as many
transactions per second. In process, a coin transfer takes 32 us with
profile-guided optimisation and 38 without (128 before the second round),
half of it ed25519 field arithmetic; a marmalade transfer takes 47 us
(388). A request through our server costs about 20 us more than in
process, down from 40. "Changes in the third round" and "Changes in the
second round" below give each change's effect.

## Method

### Harness

`crates/pactbox-bench` defines each workload once as signed commands
(setup commands, then one or more commands per operation) and runs them
through four drivers:

- **Servers over HTTP**: the reference's `pact -s` (a child process) and
  ours (`pactbox-server::serve_blocking` on a thread of the bench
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
`pactbox-bench profile` (release with line tables), attributed to phases
by the innermost matching frame, with allocator time charged to its caller.

```sh
cargo build --release -p pactbox-bench -p pactbox-cli
just pgo     # target/pgo/production/{pact,pactbox-bench}, profile-guided
target/release/pactbox-bench ours [WORKLOAD...] [--backend sqlite|memory] [--gas free|table]
target/release/pactbox-bench server [WORKLOAD...]        # the reference's
target/release/pactbox-bench ours-server [WORKLOAD...]   # ours, same client
target/release/pactbox-bench repl [WORKLOAD...] --runs 3
target/release/pactbox-bench frontend
cargo run --release -p pactbox-bench --features count-allocations -- ours
cargo bench -p pactbox-bench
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

| workload | ours (PGO) | ours (release) | reference | speed-up (PGO) | ours ops/s (PGO) | reference ops/s | ours batched ops/s (PGO) | reference batched ops/s | ours in process (PGO) |
|---|---|---|---|---|---|---|---|---|---|
| unit | 23.8 | 27.7 | 83.3 | 3.5 | 30,846 | 9,145 | - | - | 2.3 |
| coin-transfer | 58.2 | 66.8 | 471.3 | 8.1 | 16,817 | 2,067 | 29,224 | 2,670 | 32.2 |
| coin-balance | 23.6 | 29.7 | 386.6 | 16.4 | 38,793 | 2,549 | - | - | 3.7 |
| deploy-coin | 352.3 | 437.1 | 2,596.1 | 7.4 | 2,785 | 359 | - | - | 315.0 |
| marmalade-mint | 68.1 | 77.7 | 1,683.0 | 24.7 | 13,996 | 528 | 23,575 | 579 | 40.5 |
| marmalade-transfer | 75.4 | 86.9 | 1,735.6 | 23.0 | 12,729 | 515 | 20,698 | 552 | 47.0 |
| deploy-corpus (mean) | 192.6 | 216.5 | 1,069.5 | 5.6 | 5,191 | 934 | - | - | 109.7 |
| defpact (3 commands) | 90.7 | 98.8 | 359.0 | 4.0 | 9,413 | 2,575 | - | - | 14.0 |
| keyset | 113.2 | 127.3 | 176.0 | 1.6 | 8,492 | 5,379 | - | - | 89.3 |
| loop-list | 849.5 | 1,376.2 | 6,535.9 | 7.7 | 1,175 | 150 | - | - | 843.6 |
| loop-string | 370.4 | 609.7 | 3,309.7 | 8.9 | 2,683 | 312 | - | - | 348.4 |
| loop-decimal | 3,141.3 | 3,950.7 | 118,201.6 | 37.6 | 317 | 8 | - | - | 3,053.5 |
| loop-object | 601.2 | 868.9 | 3,727.8 | 6.2 | 1,658 | 277 | - | - | 523.2 |
| loop-defun | 656.2 | 998.5 | 4,560.2 | 6.9 | 1,521 | 223 | - | - | 577.0 |

Ops/s are over the summed latencies. Batched is `/send` with 100 commands
per request, which amortises the per-request cost; it is each server's
best throughput for committed transactions. PGO is `just pgo`: fat LTO,
one codegen unit and a profile trained on these workloads; release is
`cargo build --release`. Both use mimalloc.

Other agents' builds ran throughout (load average 4 to 7), and the
reference suffered more from it than in the first round (its `unit` took
83 us against 42 then). Against the first round's reference figures our
profile-guided server is 7.7 times faster on coin-transfer, 16.3 on
coin-balance, 8.4 on deploy-coin, 23.7 on marmalade-mint, 22.0 on
marmalade-transfer, 4.7 on deploy-corpus (mean), 4.0 on the defpact, 1.6
on keyset and 5.7 to 36.8 on the loops; those are the ratios to quote.

A request through our server now costs about 20 us more than in process
(24 us for `unit` against 2.3): the client's and the server's wake-ups on
the loopback socket and HTTP parsing. The server no longer hands commands
to a separate executor thread.

### REPL scripts (per operation with start-up amortised, microseconds)

From the second round; not rerun for the third.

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

### Ours: builds, backends, gas and allocations (p50 microseconds)

| workload | release, SQLite | PGO, SQLite | PGO, memory | PGO, SQLite, table gas | allocs/op SQLite | KiB/op SQLite | peak live KiB |
|---|---|---|---|---|---|---|---|
| unit | 2.6 | 2.3 | 2.2 | 2.3 | 94 | 7 | 3 |
| coin-transfer | 37.9 | 32.2 | 26.9 | 32.6 | 487 | 50 | 11 |
| coin-balance | 4.6 | 3.7 | 3.2 | 3.8 | 178 | 16 | 4 |
| deploy-coin | 404.9 | 315.0 | 310.7 | 344.8 | 4,243 | 1,824 | 399 |
| marmalade-mint | 46.6 | 40.5 | 33.0 | 41.1 | 693 | 78 | 12 |
| marmalade-transfer | 55.1 | 47.0 | 36.2 | 47.7 | 868 | 98 | 14 |
| deploy-corpus | 42.3 | 36.4 | 29.7 | 42.9 | 1,334 | 501 | 884 |
| defpact | 16.1 | 14.0 | 9.6 | 14.0 | 397 | 32 | 3 |
| keyset | 97.7 | 89.3 | 89.2 | 89.0 | 285 | 31 | 12 |
| loop-list | 1,370.7 | 843.6 | 876.8 | 849.1 | 193 | 1,238 | 554 |
| loop-string | 576.8 | 348.4 | 345.2 | 371.7 | 32,164 | 1,070 | 196 |
| loop-decimal | 3,814.6 | 3,053.5 | 3,048.1 | 3,061.5 | 150,261 | 8,963 | 243 |
| loop-object | 783.3 | 523.2 | 534.8 | 523.8 | 15,168 | 1,240 | 243 |
| loop-defun | 918.5 | 577.0 | 574.1 | 584.2 | 5,158 | 374 | 240 |

Allocations are counted in the release build with the counting allocator
in place of mimalloc. Peak live KiB is the most heap any one operation
held above its starting point. With decoded modules cached, the SQLite
and memory columns differ only by row reads and writes. With PGO the table
gas model costs at most 1 per cent on the loops (10 to 19 per cent
before); `deploy-corpus` pays 18 per cent for pricing each module's code.

### Criterion

From the second round; not rerun for the third.

`cargo bench -p pactbox-bench` ran before `GasArgs` lost its owned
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

## Changes in the third round

Each change measured against the build before it, both run three times
in alternation, best p50 of each (microseconds, in process, SQLite, free
gas, release build unless stated). Load average was 4 to 16, so
differences under about 5 per cent are noise.

| change | measured on | before | after |
|---|---|---|---|
| index on `(rowkey, txid)` for user tables | a read by key, 200,000 rows over 100,000 keys | 967.06 | 1.18 |
| | the same, 10,000 rows over 1,000 keys | 9.25 | 0.49 |
| | marmalade-transfer, mean over 8,000 operations (hot keys, in-memory SQLite) | 60.3 | 68.6 |
| ed25519 decompressed-key cache | one verification, same key | 19.33 | 17.29 |
| exec takes the parse verification made | deploy-coin | 490.7 | 428.1 |
| | deploy-corpus | 52.9 | 48.4 |
| HTTP and execution on one server thread | `unit` through the server | 38.9 | 30.7 |
| | coin-balance through the server | 42.8 | 32.1 |
| | defpact (3 requests) through the server | 134.9 | 105.9 |
| JSON decode paths built only on failure | unit | 4.2 | 3.5 |
| | defpact | 22.3 | 19.8 |
| | coin-transfer allocations per operation | 590 | 484 |
| metered gas maps the call site only to log or fail | loop-list, table gas | 1,566 | 1,548 |
| mimalloc in `pact` and the bench | coin-transfer | 43.7 | 39.8 |
| | loop-string | 710.7 | 582.1 |
| | loop-decimal | 4,460.6 | 3,871.0 |
| | unit | 3.5 | 2.7 |
| top-level names resolved once per merged map | marmalade-transfer | 59.0 | 56.8 |
| | loop-defun | 969.7 | 923.7 |
| spans shared with the IR | deploy-coin | 417.3 | 413.2 |
| fat LTO, one codegen unit (`--profile production`) | deploy-coin | 404.3 | 377.3 |
| | marmalade-transfer | 56.2 | 53.7 |
| | loop-list | 1,312.6 | 1,274.0 |
| profile-guided (`just pgo`, over production) | loop-list | 1,274.0 | 843.6 |
| | loop-defun | 892.1 | 577.0 |
| | coin-transfer | 35.7 | 32.2 |
| | deploy-coin | 371.9 | 315.0 |

Overall, release build: unit 4.4 to 2.6 us, coin-transfer 46.8 to 37.9,
coin-balance 6.6 to 4.6, marmalade-transfer 65.5 to 55.1, defpact 22.2 to
16.1, deploy-coin 509.6 to 404.9, keyset 112.5 to 97.7, loop-string 712
to 577, loop-decimal 4,496 to 3,815; the loops otherwise move only with
PGO (loop-list 1,323 to 844).

### What each change is

- **Index for reads by key** (`pactbox-db-sqlite`). A user table we
  create gets `CREATE INDEX "<table>_rowkey" ON "<table>" (rowkey, txid)`.
  Without it, `WHERE rowkey = ? ORDER BY txid DESC LIMIT 1` walks the
  `(txid, rowkey)` index from the newest row back until it meets the key,
  so a key last written long ago costs a scan of everything written since:
  967 us at 200,000 rows. The reference reads such a database unchanged;
  the replay test now requires the reference's schema plus exactly this
  index, and the rows and log hashes byte for byte. The cost is on
  writes and, on an in-memory database, at commit: SQLite clears its page
  cache above the database size on every in-memory commit and scans its
  whole hash table to do it once more pages are cached, which is the 14
  per cent on marmalade-transfer's hot keys above (a file database does
  not do this). System tables still lack such an index; they are read by
  key too.
- **Decompressed public keys** (`pactbox-crypto`). A thread keeps the
  last decompressed point per slot of 256, chosen by the key's first
  byte; a hit saves the field square root, a tenth of a verification.
  Batch verification stays out: it checks the cofactored equation, which
  accepts signatures donna rejects. Per-key precomputed tables
  (`VartimeEdwardsPrecomputation`) would save about another tenth but
  cost about 128 point additions and inversions per key to build.
- **Parse once** (`pactbox-vm` `Machine::exec_parsed`, used by the
  server and the bench). `Command::verify` parses the code to check it;
  the transaction now runs that parse instead of parsing again.
- **One server thread** (`pactbox-server`). The thread that owns the
  evaluator now also serves HTTP, on a single-threaded runtime, and runs
  each command inline in its request. Handing commands to it from the
  runtime's workers and the results back cost two thread wake-ups per
  request. Commands ran one at a time before as well; now other requests
  also wait while one runs. The probe against `pact -s` is unchanged: 146
  of 169 steps identical, the other 23 the known JSON error texts.
- **JSON paths** (`pactbox-api`). A decoder's position is a chain of
  borrowed steps on the stack, turned into aeson's `$.a[0]` text only when
  decoding fails; before, every field cloned the path. A parsed JSON
  document whose children are all scalars is dropped without the worklist
  deep documents need.
- **Metered gas** (`pactbox-vm`). With gas on, a charge no longer maps
  its call site unless it is logged or fails; what remains is the cost
  table and an addition, about 2 ns per charge.
- **Allocator.** mimalloc replaces the system allocator in the `pact`
  binary and the bench (libraries are unaffected).
- **Name resolution** (`pactbox-vm`). Each compiled body remembers what
  its top-level names resolved to, together with the merged definitions
  map they were resolved in. Transactions that load the same modules in
  the same order share one map (the merge memo), so they reuse the
  resolutions; any other map is a different allocation, held alive by the
  cache so its address cannot be reused, and resolves afresh. The lookup
  is still the reference's: the merged map's entry. Resolving names at
  lowering into each module's own dependency table, as proposed, would not
  be: when two loaded modules carry different copies of one definition
  (same hash, different stored locations after a whitespace-only
  redeployment), the reference uses whichever was merged last, and
  locations reach error text.
- **Spans** (`pactbox-ir`, `pactbox-vm`). A body's spans are an
  `Arc<Vec<Span>>`; compiled code keeps the expression each node came
  from and shares the body's spans instead of copying them.
- **Build profiles** (`Cargo.toml`, `justfile`). `--profile production`
  is release with fat LTO and one codegen unit; `release` keeps the
  defaults, as LTO adds about a minute to every link. `just pgo` builds
  instrumented, trains on every bench workload with and without gas and
  through the server, and rebuilds `pact` and the bench with the profile.
  Its profile file is named by content: a compiler cache keyed on the
  flags handed back objects built with an older profile otherwise, which
  failed the link or silently lost most of the gain.

### Parity evidence

`cargo test --workspace` passes (the new `pactbox-network` crate's
clippy and fmt failures are its own); official pact-tests 62 of 62, 1,387
expectations, with both the release and the PGO `pact`; `num-fuzz`
20,000 cases, no mismatch; the server probe as above, and our probe
output byte-identical before and after the round.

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

- **Decimal normalisation** (`pactbox-num`). `normalize` bounds the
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
  reference's `Double` arithmetic: `pactbox_num::Double` performs each
  operation correctly rounded at 53 bits, round to nearest (`float`), which is binary64 for
  these magnitudes. `ln_cost` and `sqrt_cost` use it too, so the 50-digit
  decimal logarithm is gone. Before switching, five deployments of 9 to
  500 definitions were recorded from the reference's gas log
  (`gas_log.expected.jsonl`); unit tests pin costs computed with the
  platform's `log`, including the pair nearest an integer
  (`645141, 14026`: 54001.0000000002) of every `m <= 20000, n <= 10^6`.
  The decimal series and binary64 agree on all of them, so nothing
  recorded changed.
- **Module cache** (`pactbox-db-sqlite`). `SqliteDb` keeps each module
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
- **SQLite statements** (`pactbox-db-sqlite`). A profile showed every
  cached `SELECT` re-prepared on every execution: SQLite 3.54 marks a
  parameter compared with `=` as plan-relevant, and rebinding it expires
  the statement. The connection now enables the query planner stability
  guarantee (`SQLITE_DBCONFIG_ENABLE_QPSG`); every query orders its rows,
  so no result can change. `BEGIN`, `COMMIT` and `ROLLBACK` are prepared
  once instead of parsed per transaction.
- **Compiled evaluator** (`pactbox-vm`, `compile`). Described below.
- **Merged definitions** (`pactbox-vm`, `state::Defs`). The loaded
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

### Parity evidence of the second round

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

Shares of samples after the third round (release build, macOS `sample`).

- **coin-transfer, SQLite.** Ed25519 verification is half the
  transaction, nearly all of it field multiplication and squaring in the
  double-base scalar multiplication; that is signature math. Evaluation
  is 38 per cent, a third of it SQLite (each write reads the old row
  first, as the reference does, and decodes it), command JSON decoding
  about 4.5, Blake2 hashing 1.5.
- **marmalade-transfer, SQLite.** Evaluation 41 per cent, ed25519 25,
  user-table reads 10 and writes 9 (mostly SQLite and CBOR row decoding),
  and on an in-memory database the commit's page-cache scan (see the
  index above).
- **defpact.** Its commands are tiny: command JSON decoding and encoding
  17 per cent, Blake2 10, evaluation 9.
- **Loops.** All interpreter: node dispatch (`eval_node`) 20 per cent,
  native calls 12, closure application 10, value clones and drops 12. PGO
  takes a third of it off; what remains is the cost of a tree-walking
  interpreter.

## SLH-DSA

`pactbox-crypto`'s SLH-DSA (SHA2 128s, 192s, 256s), measured on
2026-12-06 on an Apple M5 Max (6 performance and 12 efficiency cores),
release build: `cargo bench -p pactbox-crypto --bench slh_dsa` natively,
and a wasm-bindgen build of the same calls run by Node 26 for WebAssembly.
"Before" is the vetted crate this implementation is held to, RustCrypto's
`slh-dsa` 0.2.0 on one thread (the faster of the two candidates; the
other, `fips205` 0.5, signs in 558, 975 and 852 ms and verifies in 520,
782 and 1,131 us).

- 128s: keygen 5.95 ms on one thread, 0.60 ms on all; signing 45.2 ms on
  one thread (before 58.3), 3.15 ms on all; verification 49 us (before
  61).
- 192s: keygen 8.82 and 0.82 ms; signing 95.4 ms (before 120.0) and 9.18
  ms; verification 95 us (before 110).
- 256s: keygen 5.99 and 0.64 ms; signing 90.7 ms (before 107.9) and 6.81
  ms; verification 125 us (before 183).
- WebAssembly, one thread, `opt-level = 3`: keygen 59, 82 and 54 ms;
  signing 469, 748 and 661 ms; verification 0.59, 0.63 and 0.93 ms. With
  `simd128`: keygen 32, 47 and 31 ms; signing 247, 458 and 421 ms;
  verification 0.42, 0.41 and 0.60 ms. At `opt-level = "z"` without
  SIMD, the profile the browser packages build with: signing 607, 1,075
  and 953 ms; verification 0.72, 0.90 and 1.36 ms.

What makes it fast, in order of effect:

1. **Threads.** Signing builds every tree it needs whole (the FORS trees
   and one XMSS tree per hypertree layer, which do not depend on one
   another) and reads authentication paths and roots off them; the
   leaves are split into chunks of sixteen across `std::thread::scope`.
   Key generation splits the top tree the same way. Results do not
   depend on the split. A WebAssembly build runs the chunks in turn.
2. **Hardware SHA-2.** aarch64's `SHA256H` and, with the `sha3`
   extension, `SHA512H` instructions, chosen at run time
   (`is_aarch64_feature_detected!`); x86's SHA-NI for SHA-256 likewise.
   One SHA-256 compression takes 20 ns on its own, against 157 ns
   portable; SHA-512 74 ns.
3. **Four messages at once.** Four compressions interleaved round by round
   take 15 ns each for SHA-256 and 54 ns for SHA-512: the instructions'
   latency is hidden, and the core's one SHA unit becomes the limit. The
   lanes carry the chains of a WOTS+ key (a lane whose chain ends takes
   the next one), a tree's leaves, a tree level's nodes and four keys'
   `T_l`. In WebAssembly with `simd128` the four are the lanes of a
   vector, which halves SHA-256's cost.
4. **The seeded state.** `F`, `H`, `T_l` and `PRF` all start with
   `PK.seed` padded to a block, compressed once per key; `F`, `PRF` and
   `H` are then one compression each.
5. **Chains in words.** A WOTS+ chain stays as SHA-256 state words from
   one `F` to the next, so a step builds its block with shifts rather
   than byte copies.

In the packages, measured the same day: the dev wallet's wasm signing a
quicksign request for one command (`DevWallet.sign`, which also verifies
the signature it places) under Node 26, the `wasm` profile
(`opt-level = "z"`), minimum of five:

- Without `simd128`: 582, 1,049 and 899 ms for 128s, 192s and 256s.
- With `simd128` (`.cargo/config.toml`, every `wasm32` build): 323, 656
  and 590 ms. In the playground a send signed in the dev wallet's worker,
  from pressing Sign to the result, took 574 and 619 ms with 128s; the
  page stays responsive since the worker signs.
- Natively, a deploy step signs its chains' commands side by side
  (`KeyRing::sign_held_each`), each signature still on every core: 128s
  across ten chains 28.1 ms against 30.6 in turn, across twenty 56.0
  against 61.3; 192s and 256s gain 7 to 10 per cent alike. Splitting the
  cores between the signatures instead is slower on this machine's mix of
  performance and efficiency cores (47 ms for ten 128s signatures).

The browser packages need WebAssembly SIMD, which every evergreen browser
has (Safari from 16.4). Sizes gzipped at `-9`, before (main, no SIMD) and
after (SLH-DSA wired, then with SIMD):

- `@pactbox/wasm` (runtime): 299,830; 302,505 with SLH-DSA
  verification and post-quantum command reading wired and SLH-DSA
  signing kept out (`slh-dsa-signing` off); 297,356 with SIMD, whose
  smaller `sha2` code more than pays for the wiring. Budget 307,200.
- `@pactbox/dev-wallet`: 249,974; 264,414 with SLH-DSA signing and
  key generation; 262,704 with SIMD.
- `@pactbox/toolchain-wasm`: 2,193,437; 2,194,530; 2,169,588 with
  SIMD.

## Ed448

`pactbox-crypto`'s pure-Rust, zero-`unsafe` RFC 8032 Ed448
(Curve448-Goldilocks, `precomputed-tables` on native), measured on an
Apple Silicon host with `cargo bench -p pactbox-crypto --features
precomputed-tables --bench ed448`:

- Public key derivation: 33.2 us (constant-time radix-16 signed-digit
  comb table initialized once via Montgomery batch inversion).
- Signing (deterministic RFC 8032): 66.7 us.
- Verification (cofactored RFC 8032 / `crypton` `decaf_ed448_verify`,
  5-bit/4-bit wNAF simultaneous double-scalar multiplication with
  256-slot thread-local cofactored key cache): 105.2 us (against 15.3 us
  for `verify_ed25519` on the same machine).
- Field arithmetic uses 8 × 56-bit Goldilocks Karatsuba (`phi = 2^224`,
  48 multiplies per `mul`, 30 per `sq`, optimal 13-multiply chain for
  both inversion and square root). Size-constrained `@pactbox/wasm`
  builds (`precomputed-tables` off) switch to a compact looped Curve448
  + LFSR SHAKE256 path (~4.7 KB gzipped total for full keygen, signing,
  and verification), keeping `pactbox_runtime_wasm_bg.wasm` at 307,153
  bytes gzipped (under the 307,200-byte budget).

Not done, measured or argued:

- **GPU.** A WGSL kernel running a 128s signature's WOTS+ chains (125,440
  chains, two million compressions) on the M5 Max's GPU took 2.07 ms with
  readback, and twenty signatures' 27.6 ms (1.46 billion compressions a
  second), three to five times the CPU on all cores. All of that work
  derives from `SK.seed`, which would have to sit in GPU buffers and
  driver staging memory nothing here can zero, so signing stays on the
  CPU.
- **x86 lanes.** AVX2 eight-lane SHA-256 would help x86 processors
  without SHA-NI; there is no such machine here to measure it on. The
  SHA-NI path itself has run only through its tests' comparison with the
  portable code on the platforms they ran on; an x86_64 build under
  emulation (no SHA-NI) gives the same keys and signatures as aarch64.
- **Threads in WebAssembly.** The work splits as natively, but nothing
  can run it on several threads in a browser yet. The seam is
  `fips205::parallel`, which calls `std::thread::scope`; on
  `wasm32-unknown-unknown` the standard library cannot start a thread at
  all, so a threaded build needs workers the page starts sharing one
  memory (wasm-bindgen-rayon's pattern), an executor passed to the seam
  instead of `std::thread`, the `atomics` and `bulk-memory` features with
  the standard library rebuilt for them (`-Z build-std`, nightly only,
  where this repository builds on stable), and a page served cross-origin
  isolated for `SharedArrayBuffer`, which the playground's preview frames
  and third-party wallets are not. Separate workers each with their own
  wasm instance would need no shared memory, but each would hold the
  secret key the dev wallet keeps in one worker.
- **SHA-512 lanes in WebAssembly.** 192s and 256s hash their trees with
  SHA-512, which `simd128` does not help as written; two-lane `i64x2`
  SHA-512 would.
- **Fused chains.** Running all fifteen steps of four chains inside one
  call of the hardware kernel would save the remaining call and block
  overhead, at most about a third of single-thread signing given the 15
  ns floor.

## A node as the chain count grows

`cargo bench -p pactbox-chainweb-node --bench scale` runs a node as the
binary runs it (service API, P2P side, mempool sync) following an
in-process peer over development's genesis on the twenty-chain graph,
`d4k4` (98) and `d5k4` (212), every chain running Pact: blocks generated
once by `pactbox-network` (coinbase only), 100 blocks a chain to catch
up, then 20 cuts of one block a chain. Each order runs in a process of
its own. Measured on 2026-12-11 on an Apple M5 Max (18 cores) with
`unified-providers.md`'s changes, before (U1, one thread per Pact chain
and per mempool network, Minimal and EVM run in turn on the caller),
after the driver (U2: per-core shards, every provider dispatched at
once), after validate-before-insert (U3), and after U4 (one mempool
sync scheduler, offers in parallel, one RocksDB environment and a cap on
each chain database's open files), and finally with the follower given
the node's provider map at start. Threads, resident memory and open
files are the process's once following; per cut is the mean, with the
worst of the 20 after the slash.

| chains | stage | threads | RSS MiB | open files | start ms | catch-up ms | per cut ms |
|---|---|---|---|---|---|---|---|
| 20 | before | 73 | 65 | 212 | 73 | 67 | 1.8 / 2.0 |
| 20 | U2 | 71 | 68 | 212 | 73 | 62 | 1.4 / 1.9 |
| 20 | U3 | 71 | 72 | 258 | 72 | 74 | 1.7 / 2.5 |
| 20 | U4 | 56 | 74 | 281 | 78 | 79 | 1.7 / 2.2 |
| 20 | final | 56 | 73 | 285 | 72 | 70 | 1.5 / 2.2 |
| 98 | before | 229 | 323 | 2,306 | 330 | 948 | 15.9 / 19.3 |
| 98 | U2 | 149 | 313 | 2,305 | 347 | 981 | 10.5 / 15.4 |
| 98 | U3 | 149 | 319 | 2,365 | 345 | 1,173 | 10.3 / 15.1 |
| 98 | U4 | 56 | 319 | 2,196 | 358 | 1,077 | 10.8 / 14.8 |
| 98 | final | 56 | 309 | 2,184 | 321 | 948 | 9.4 / 14.6 |
| 212 | before | 457 | 643 | 5,492 | 823 | 2,976 | 89.6 / 100.9 |
| 212 | U2 | 263 | 589 | 5,100 | 710 | 2,353 | 25.6 / 32.2 |
| 212 | U3 | 263 | 601 | 5,139 | 774 | 2,604 | 27.5 / 36.1 |
| 212 | U4 | 56 | 626 | 4,706 | 799 | 2,880 | 33.4 / 48.0 |
| 212 | final | 56 | 583 | 4,737 | 744 | 2,499 | 25.3 / 32.9 |

- Threads no longer grow with the chains: 56 at every order, from 457
  at 212 chains. What is left is the tokio runtime and the driver
  shards (one per core each), four mempool workers, RocksDB's shared
  background pool and the node's own few.
- A cut on 212 chains takes a third of the time it did: every chain's
  fork is built and synced on its shard at once, where the cut used to
  wait on 212 threads handing jobs over channels. Per cut varies by about
  a fifth between runs at 212 chains (25.6 to 33.4 ms for the same code);
  the catch-up likewise.
- Open files stay about 22 per Pact chain: each chain keeps its own
  RocksDB (the owner's D3), whose directories, WAL, manifest, info log and
  lock come to six, and up to 16 table files under the new cap. Moving
  every chain into one database would remove most of them.
- Memory is RocksDB's shared cache and write buffers plus each chain's
  memtables; the drivers changed little.
- Validate-before-insert costs a candidate write and its deletion per
  header: 10 to 20 per cent more catch-up time in these runs, within
  reach of the variation between runs.

## Proposals

The first round's proposals are all done except the server's remaining
wake-ups, which are now the loopback socket's own. In order of expected
gain:

1. **A per-transaction row cache** (`pactbox-db-sqlite`). `write_row`
   reads and decodes the row the transaction usually just read (a
   transfer reads both balances, then writes both). Keeping the decoded
   rows read or written in the open transaction, dropped at its end,
   would save a SQLite read and a CBOR decode per write: 5 to 10 per cent
   of contract transactions.
2. **The in-memory commit scan** (`pactbox-db-sqlite`). With the
   `rowkey` index, every commit on an in-memory database scans SQLite's
   page-cache hash table (`pcache1TruncateUnsafe`), 13 per cent of
   marmalade-transfer and growing with the database. File databases are
   unaffected; finding why the cache holds pages above the database size
   on commit, or serving in-memory databases through the `memdb` VFS,
   would remove it.
3. **Indexes on the system tables' keys** (needs the same schema
   decision as the user tables). Keysets, defpacts and namespaces are read
   by key with the same scan; modules are cached.
4. **A register or bytecode interpreter** (`pactbox-vm`). The loops are
   now dispatch-bound: a flat instruction stream with operands in frame
   slots would remove most `eval_node` and `apply` overhead. The natives
   that take functions call back into the evaluator, so each would become
   resumable or keep a native-recursion bridge.
5. **Per-key precomputed tables for hot signers** (`pactbox-crypto`).
   After a key has verified a few times, a `VartimeEdwardsPrecomputation`
   for it would cut the double-base multiplication by about a tenth;
   building one costs about as much as eight verifications.
6. **A borrowing JSON reader** (`pactbox-value`). Commands are parsed
   into owned `String` keys and values; most fields are only looked at.
7. **One command runner.** `pactbox-server::execute` is public; the
   bench's `Node` still builds the transaction environment itself and
   could call it.

The test protecting each change is the existing conformance suite plus
the gas goldens; the harness here is the evidence that it helped.
