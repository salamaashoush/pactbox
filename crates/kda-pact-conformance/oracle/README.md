# Oracle recorders

Scripts that record what the reference binary does, for the expected files
under `crates/kda-pact-vm/tests/data`. They find the binary through
`PACT_ORACLE` (default `../kadena-refs/bin/pact-5.4.1/pact` beside this
repository). Run them with `python3 -I`.

- `oracle.py <file>`: programs separated by `----` lines, each run through
  the chain evaluator's `/local` (or `/send` with `#send`). Optional header
  lines: `#data {...}`, `#signers [...]`, `#keys [{"key": "K1", "caps": [...]}]`.
  Needs the server: `pact -s server.yaml` (port 18081, or set
  `PACT_SERVER`). `K1` and `K2` are throwaway key pairs whose public keys
  appear in the recorded expectations; they sign nothing but requests to
  that local server.
- `scen.py <file>`: multi-transaction scenarios through `/send`; scenarios
  are separated by `====`, steps by `----`, and a step
  `#cont <step> <rollback> <ref>` continues the defpact step `<ref>` started.
- `gasrec.py <file>`: table-model milligas through the REPL. Each case may
  have setup forms, then a `;;;` line, then the measured forms.
- `replerr.py <file>`: the REPL's error text, first line, location
  stripped.
- `stored_modules.py <db> <file.pact>...`: deploys each file through
  `/send` and prints the module's `SYS:Modules` row as hex. Needs the
  server with a `persistDir`, writing `<db>`.

- `request_rec.py <request.yaml>...`: records `pact -a`, `pact -a -l`
  (`.send.json`, `.local.json`), for `u*.yaml` `pact -u` (`.out.yaml`),
  or for `e*.yaml` the `pact -a` error message (`.err`) beside each
  request, for `kda-pact-api`'s `tests/fixtures`.

Except `request_rec.py`, each prints one JSON line per case on stdout. Two more take the binary
and an output file as arguments and write tab-separated cases for
`kda-pact-num`'s tests:

- `gen_trans.py <pact> <out> [seed] [count]`: `exp`, `ln`, `sqrt`, `log`
  and decimal `^` results, or `error` where the reference raises.
- `gen_bits.py <pact> <out> [seed] [count]`: `&`, `|`, `xor`, `~` and
  `shift` results.

One takes the binary, the reference's `pact-tests/pact-tests` directory
and an output directory:

- `nested_scripts.py <pact> <dir> <out>`: what `pact FILE` prints for
  each script below the top level of `dir` (which the reference's own
  suite never runs), with every `(typecheck "...")` form removed first, as
  the reference's type checker rejects most of those modules. It wrote
  `tests/data/nested-scripts` for the `nested_scripts` test.
- `bare_names.py <pact> <docs/builtins> <out>`: what `pact FILE` prints
  for a script naming one native alone, for every native with a page and
  the names around them, for the `bare_names` test
  (`tests/data/bare-names.txt`).

Storage and logs:

- `logs_rec.py <scenario>`: runs each `----`-separated step through
  `/local` and then `/send` and prints the results with their `logs` hash.
- `seed_legacy.py <db> <json>...`: seeds a server database with Pact 4
  module rows, for the legacy decoding tests.
- `p4send.py <file>`: sends each `----`-separated program to a Pact 4
  server (`PACT_SERVER`) and prints the results.

Server (in `server/`):

- `probe.py <host> <port>`: sends the recorded request sequence to a
  server (ours or `pact -s`) and saves every response; `diff.py` compares
  two such recordings; `restart.py` repeats a run across a restart with a
  `persistDir`; `mk.py` builds the signed requests; `lib.py` is shared.

Pact 4 verification (in `pact4/`, needs z3 on `PATH`):

- `gen.py`: runs Pact 4's `verify` (`PACT4_ORACLE`, the pact 4.13.1
  binary) on corpus modules (`PACT_CORPUS`) and records its verdicts;
  `compare.py` compares them with `kda-pact-verify`'s; `classify.py`
  sorts the differences by cause.
