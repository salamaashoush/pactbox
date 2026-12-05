# Reference behaviour: REPL, CLI, values and persistence

Observable behaviour of the Pact 5.4.1 `pact` binary: how it runs `.repl`
files, what it prints, its command line, and the value, JSON, CBOR and
storage formats under it. Paths are relative to `kadena-refs/pact-5/`
unless they name another checkout. Short forms: `M` = `pact-repl/Main.hs`,
`R` = `pact-repl/Pact/Core/Repl.hs`, `RC` = `pact-repl/Pact/Core/Repl/Compile.hs`,
`RU` = `pact-repl/Pact/Core/Repl/Utils.hs`,
`RB` = `pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs`,
`SE` = `pact/Pact/Core/StableEncoding.hs`,
`CB` = `pact/Pact/Core/Serialise/CBOR_V1.hs`.

Everything marked "observed" was run against
`kadena-refs/bin/pact-5.4.1/pact`. Where the source and the binary agree
only one is cited.

## A. The REPL

### A.1 Running a file

`pact FILE` (M:128-134) calls `execScript` (R:52):

1. Builds a fresh in-memory `mockPactDb` and `defaultEvalEnv`
   (`pact/Pact/Core/Environment/Types.hs:349-375`).
2. Calls `loadFile interpretEvalDirect FILE True` (R:58), that is, a load
   with reset.
3. Writes the coverage report if `-c` (R:65-69).
4. On `Left err`: renders the error (A.5), appends `"\nLoad failed"`,
   writes to **stderr**, exit 1 (M:141-143, 109-110).
5. On `Right`: collects test results whose status is not `ReplTestPassed`,
   in source order (M:145). None: prints `Load successful` to **stdout**,
   exit 0. Some: prints each as `<file:span>:<message>` to **stdout**
   (`Pretty ReplTestResult`, `pact/Pact/Core/Environment/Types.hs:393-395`),
   then `Load failed` to **stderr**, exit 1.

A thrown error suppresses the test summary entirely: failures recorded
before the error are never printed (observed).

`interpretReplProgram` (RC:342-430) processes one source:

1. Records the source under its path in `replLoadedFiles` (used later for
   error excerpts).
2. Lexes and parses the **whole file** first (RC:348-350). A `.repl` uses
   `parseReplProgram`, a `.pact` uses `parseProgram` (RC:362-364). Any lex
   or parse error aborts before anything runs (observed: a `print` before a
   later syntax error prints nothing).
3. Selects natives: `.pact` gets core builtins only, `.repl` gets core plus
   repl builtins (RC:213-220). So `(print ...)` in a `.pact` file fails with
   `Cannot find module:  print` (observed, note the two spaces).
4. Runs the native-shadowing check over **every** top level before
   evaluating any (RC:352, 281-292). A parameter or `let` binding named
   like a native is a hard error: each shadow is printed to stdout as
   `Variable length shadows native of the same name in definition defun #repl.f at argument position 0`,
   then the first one is thrown as
   `Variable length shadows native with the same name` (observed).
5. Evaluates each top level in order (RC:373-430):
   - A bare native name with docs: prints its rendered doc (RC:374-377),
     markdown through pandoc's ANSI writer; nothing in a file unless
     traced (`-t`), so the file loads. Only names that are a page's own
     (`+` for `add.md`, not `add` or `begin-named-tx`).
   - A bare top-level definition name (`m.f`, or `f` after `use`): prints
     the definition followed by `Docs:` and the docstring (RC:383-389,
     148). Observed: `(defun h () \n  (suspend 1))` then `Docs:` and a blank
     line.
   - Top-level `defun`/`defconst` in a `.repl` (repl-only forms) are stored
     under the `#repl` module and print `Loaded repl defun f` /
     `Loaded repl defconst C` (RC:412-430, 142-145).
   - Anything else: coverage ticks, `evalTopLevel`, then any queued
     warnings are printed (RC:393-397, 403-411), then the value is
     displayed (A.3).
   - A module containing a repl native is rejected unless
     `(env-enable-repl-natives true)`:
     `repl native disallowed in module code. If you want to use this, enable them with (env-enable-repl-natives true)`
     (RC:163-174).

### A.2 `load` and paths

`(load "f")` / `(load "f" reset)` (RB:569-580) emits a trace line
`"Loading f..."` (as a string value, so with quotes) and calls `loadFile`
(RC:226-254):

- Path resolution (`mangleFilePath`, RC:256-263): if the current source is
  `(interactive)`, the path is used as given (relative to the process cwd);
  absolute paths are used as given; if the current file name has no
  directory part the path is used as given; otherwise it is joined to the
  directory of the **current file**. Nested loads therefore resolve
  relative to the file doing the loading. Observed: `c.repl` loads
  `sub/inner.repl`, which loads `deeper/d.repl` and gets
  `sub/deeper/d.repl`.
- `reset = true`: replaces the `EvalState` with its default (loaded module
  cache, `use` imports, namespace, caps, events, defpact state) and
  installs a fresh `EvalEnv` over a **new empty mock database**. Data,
  keys, sigs, chain data, gas model, flags and namespace policy return to
  defaults. The REPL-level state is not reset: test results, `replTx`, the
  repl-natives flag, debug flags and user docs survive (RC:238-242).
- `reset = false` (the default for `load`): evaluation state and env
  changes made by the loaded file persist after it returns, except the
  native table, which is restored (RC:250-252).
- Loading a `.pact` file clears the top-level name scope (`loToplevel`)
  first (RC:244).
- A missing file is an uncaught Haskell IO exception:
  `pact: nonexist.repl: openFile: does not exist (No such file or directory)`
  plus a GHC `HasCallStack backtrace:` block on stderr, exit 1 (observed,
  both for the command line file and for a nested `load`).

`load-with-env` is a registered name with arity 2 and the same
implementation (RB:648-649).

### A.3 What is printed

File mode and interactive mode differ in one place. `mkReplState'` wires
both "print" and "trace" output to the same printer (RC:119-135);
`execScript` then replaces the trace printer with one that prints **only
under `-t`** (R:56, 71-78).

- Top-level results, `load` banners, `env-set-debug-flag` banners and
  typecheck banners go through `replTraceLn` (RC:365-367, RU:305-314).
  In file mode without `-t` they print nothing.
- `print`, warnings and shadow notices go through `replPrintLn`: always
  printed.
- A unit result (`InterpretValue PUnit`) is never displayed (RC:366).

Line formats in file mode:

- Without `-t`: the rendered text alone, e.g. `"printed"`,
  `Warning: Using deprecated native create-module-guard: ...`.
- With `-t` (R:63-64):
  `<file>:<sl>:<sc>-<el>:<ec>:Trace: <text>` for trace output and
  `...:Print: <text>` for print output. Lines and columns are **0-based**
  (`Pretty SpanInfo`, `pact/Pact/Core/Info.hs:72-75`). `<file>` is the path
  as resolved, e.g. `sub/deeper/d.repl`. Warnings carry the location of the
  expression that raised them, which can be inside a module in an earlier
  line.

Observed `-t` output:

```
a.repl:0:0-0:7:Trace: "hello"
a.repl:11:0-11:17:Print: "printed"
a.repl:13:0-13:10:Trace: "Begin Tx 0"
b.repl:1:0-13:1:Trace: Loaded module m, hash sj1Fsy0Vua3xwYpsBK1Xe1-891XOW7KZ_c-JmWbk6pQ
b.repl:16:0-16:7:Trace: Loaded imports from m
```

Other top-level renderings (`pact/Pact/Core/Compile.hs:82-90`):
`Loaded module m, hash <b64url>`, `Loaded interface i, hash <b64url>`,
`Loaded imports from m`.

#### Value rendering

Values print through `Pretty PactValue`
(`pact/Pact/Core/PactValue.hs:125-135`) laid out with prettyprinter's
`layoutPretty defaultLayoutOptions` (80 columns, ribbon 1.0;
`pact/Pact/Core/Pretty.hs:40-50`). `print` uses `renderText` of the same
instance (RB:57-66). All observed:

- String: double quotes, **no escaping**. `{"a": "x\"y\nz"}` prints a raw
  quote and a raw newline: `{"a": "x"y` / `z","b": 1}`. Tabs and non-ASCII
  are printed raw.
- Integer: decimal digits, `-` sign.
- Decimal (`pact/Pact/Core/Literal.hs:50-53`): if integral, the integer
  part plus `.0` (`100.0`, `-0.0` prints `0.0`); otherwise
  `Data.Decimal`'s `show`, which keeps the literal's scale: `1.50` prints
  `1.50`, `(* 1.10 2)` prints `2.2`, `(/ 1.0 3.0)` prints 255 fractional
  digits.
- Bool: `true` / `false`. Unit: `()`.
- List: `[` elements separated by single spaces `]`: `[1 "a" true 2.0]`.
- Object: fields in key order, `{"a": 1,"b": 2}`: colon then space, comma
  without space. Empty: `{}`.
- Time: `"2016-07-22T12:00:00Z"`, quoted, format `%Y-%m-%dT%H:%M:%SZ`, so
  sub-second precision is **dropped** from display.
- Keyset: `KeySet {keys: [k1, k2],pred: keys-any}`.
- Keyset ref guard: `'foo` / `'ns.foo`.
- User guard: `UserGuard {fun: m.ug,args: [1]}`.
- Capability guard: `CapabilityGuard {name: m.C,args: [1, "x"],pactId: }`
  (`Nothing` renders empty).
- Module guard: `ModuleGuard {module: m,name: mg}`.
- Defpact guard: `PactGuard {pactId: <id>,name: pg}`.
- Modref: the module name, `m`. Cap token: `CapToken(m.C 1 "x")`. Table
  value inside a list: `m_t`.

Guards use `encloseSep "{" "}" ","` and key lists use prettyprinter's
`list`; both are `group`s that break when the line would pass 80 columns
from the start of the rendered value. Observed with two 64-hex keys:

```
KeySet {keys: [ 368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca
              , 6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7 ]
,pred: keys-all}
```

Reproducing REPL output byte for byte therefore needs prettyprinter's
`layoutPretty` for those groups. Objects and lists use `hsep`/`mconcat`
with no break points and never wrap.

#### Messages from repl natives

Returned as string values, so traced with quotes (RB, by function):
`"Setting transaction data"`, `"Setting transaction keys"`,
`"Setting transaction signatures/caps"`,
`"Setting transaction verifiers/caps"`, `"Updated public metadata"`,
`"Set tx hash to <b64>"`, `"Begin Tx 0"`, `"Begin Tx 1 named"`,
`"Commit Tx 0"`, `"Rollback Tx 0"`, `"Set gas to N"`,
`"Set milligas toN"` (no space, RB:453), `"Set gas limit to N"`,
`"Set gas model to table-based cost model"`,
`"Current gas model is 'freeGasModel': free gas model"`,
`"repl natives enabled"`, `"Acquired module admin for: m"`,
`"Installed namespace policy"`. `env-gaslog` returns
`["Enabled gas log"]` the first time and `["TOTAL: 0mG", ...]` after.
Core natives in the REPL return `"TableCreated"`, `"Write succeeded"`,
`"Keyset write success"`, `"Namespace defined: ns1"`.

### A.4 `expect`, `expect-failure`, `expect-that`

Arguments after the name are passed as closures and evaluated by the
native (RB:87-148). Each call records a test result (name, location,
status) in `replTestResults`. The returned string is the trace line.

- `(expect name expected actual)`: evaluates `actual`, then `expected`,
  compares with `PactValue` equality.
  - Equal: `Expect: success <name>`.
  - Different: `FAILURE: <name> expected: <v1>, received: <v2>` (values
    rendered as in A.3).
  - `actual` throws: state is restored and the result is
    `FAILURE: <name> evaluation of actual failed with error message:\n<error>`.
  - `actual` returns a closure: recorded failure and a thrown
    `UserEnforceError`
    `FAILURE: expect expression did not return a pact value for comparison`.
  - `expected` throwing is not caught.
- `(expect-failure name expr)`: any error (recoverable or not) gives
  `Expect failure: Success: <name>`; a value gives
  `FAILURE: <name>: expected failure, got result`. The `EvalState` is
  restored after a failure; database writes made before the failure are not
  (the mock database is outside `EvalState`).
- `(expect-failure name msg expr)`: success requires `msg` to be a
  substring of the rendered error. Mismatch:
  `FAILURE: <name>: expected error message '<msg>', got '<rendered>'`.
  A value: `FAILURE: <msg>: expected failure, got result: <value>`
  (uses the message, not the name; RB:146-147).
- `(expect-that name pred value)`: `Expect-that: success <name>` or
  `FAILURE: Expect-that: Did not satisfy condition: <name>, received: <value>`.
  A non-boolean predicate records a failure and throws
  `Expect-that: condition did not return a boolean`.

At exit, each failure prints as
`a.repl:17:0-17:18:FAILURE: two expected: 1, received: 2` (0-based
location, no `Trace:` tag), on stdout, followed by `Load failed` on stderr.

### A.5 Error rendering

`renderLocatedPactErrorFromState` (R:81-88) takes the source of the file
the error's location names (from `replLoadedFiles`, falling back to the
current source) and calls `replError` (RU:268-298):

```
<file>:<startLine+1>:<startCol>: <error message>
<gutter>| <source line>
<pad>| <spaces><carets>
  at<frame>:<file:span>
...
```

- Header line is 1-based, column 0-based, in code points (observed:
  `"é" (enforce ...` reports column 4).
- Gutter width `w = len(show(endLine+1)) + 1`; each line number is
  right-aligned in `w` columns followed by a space, then `| `.
- Shown lines: starting at `startLine`, `max 1 (endLine - startLine)`
  lines. A span over three lines shows two (observed with an `enforce`
  spread over lines 10-12: lines 10 and 11 are shown).
- Caret line: `w+1` spaces, `| `, `startCol` spaces, then
  `max 1 (endCol - startCol)` carets, where `endCol` is the column on the
  **end** line.
- Stack frames, innermost first: two spaces, `at`, the frame as a Lisp
  application of the fully qualified name with abbreviated arguments
  (`AbbrevPretty`, `StackFrame.hs:49`: a string of 15 characters or more
  keeps its first 12 and `...`, so `"a string of ..."`; a number keeps 12
  digits and `...`), `:`, the 0-based span:
  `  at(dm.f.{JVvX...5fE} -1):sub/deeper/d.repl:1:104-1:109`.
- The block is `T.unlines`, and the frame list is the last element, so
  with no frames the output ends in an empty line; `main` then appends
  `"\nLoad failed"`. Net effect: two blank lines before `Load failed`
  without frames, one with frames (observed).

Parse and lex errors use the same layout:
`e3.repl:1:0: Expected: [')']` and
`e5.repl:1:1: Lexical Error: String literal parsing error:  did not close string literal`.

### A.6 REPL state

`ReplState` (`pact/Pact/Core/Environment/Types.hs:413-444`): debug
flags, the `EvalEnv`, output mode, current source, user docs, definition
positions (LSP), current tx `Maybe (TxId, Maybe Text)`, repl-natives flag,
trace and print printers, the `load` function, loaded files, test
results, coverage.

The `EvalEnv` defaults (`defaultEvalEnv`, same file :349-375): no sigs, no
verifiers, message body `{}`, tx hash `pactHash ""` =
`DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g`, default public data
(chain id `""`, sender `""`, gas limit 0, gas price 0, block height 0,
block time 0, previous hash `""`), `Transactional` mode, no execution
flags, `SimpleNamespacePolicy`, no SPV, free gas model with no limit,
warnings enabled. `(chain-data)` then prints
`{"block-height": 0,"block-time": "1970-01-01T00:00:00Z","chain-id": "","gas-limit": 0,"gas-price": 0.0,"prev-block-hash": "","sender": ""}`.

Repl natives that change it (RB):

- `env-data`: sets the message body after a stable-JSON round trip, to
  mimic production; if the round trip fails the value is kept as is
  (RB:235-243). Round-tripping turns millisecond-aligned times into whole
  seconds (see C.5).
- `env-keys`: sigs = the keys with empty capability sets. `env-sigs`:
  list of `{"key": string, "caps": [captoken]}`. `env-verifiers`: list of
  `{"name": string, "caps": [...]}`.
- `env-chain-data`: object with keys `chain-id`, `sender`,
  `prev-block-hash` (string), `gas-limit`, `block-height` (integer),
  `gas-price` (decimal), `block-time` (time); any other key or type throws
  `envChainData: bad public metadata value for key: <k>` (RB:245-274).
- `env-hash`: base64url-unpadded tx hash.
- `env-exec-config`: list of flag names (the `ExecutionFlag` constructor
  name minus `Flag`, e.g. `DisablePact51`,
  `pact/Pact/Core/Environment/Types.hs:163-203`); replaces the flag set,
  re-selects natives, warns on unknown names, returns the known names.
- `env-namespace-policy allowRoot fn`: installs `SmartNamespacePolicy`;
  `fn` must be a 2-ary defun `(ns:string admin:guard) -> bool`. With the
  default `SimpleNamespacePolicy`, root deployment is allowed and any new
  namespace may be defined (`pact/Pact/Core/Compile.hs:134-137`,
  `pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1686-1715`).
- Gas: `env-gas`, `env-set-gas`, `env-milligas`, `env-set-milligas`,
  `env-gaslimit`, `env-gaslog`, `env-gasmodel` (only `"table"` accepted),
  `env-ask-gasmodel`.
- `env-module-admin modref`, `env-enable-repl-natives`,
  `env-set-debug-flag` (`lexer`, `parser`, `desugar`, `all`, `none`; flags
  toggle by symmetric difference, RB:327-351), `env-events clear?`,
  `env-stackframe`, `sig-keyset` (keyset of all sig keys, `keys-all`),
  `test-capability`, `continue-pact` (1 to 4 args), `pact-state`,
  `reset-pact-state`, `pact-version`, `enforce-pact-version[-range]`,
  `typecheck`, `print`, `load`.

The repl natives' arities are at `pact/Pact/Core/Builtin.hs:806-851`, names
at `:892-937`.

### A.7 Transactions in the REPL

`begin-tx` / `begin-named-tx` / `commit-tx` / `rollback-tx`
(RB:306-378) drive the database's own `beginTx`, `commitTx`,
`rollbackTx` (C.8):

- `begin-tx` returns `"Begin Tx <id>"` (plus `" <name>"`). Beginning while
  a tx is open returns `Nothing` from the database and throws
  `tx-function failure Begin Tx` (observed).
- `commit-tx` / `rollback-tx` without an open tx throw
  `Error during database operation: No Transaction currently in progress, cannot execute "commit"`
  (or `"rollback"`).
- Both commit and rollback then run `emptyTxState` (RU:187-198): the
  `EvalState` is reset except the call stack, recursion check and `#repl`
  defuns/defconsts. Loaded module cache, `use` imports, current namespace,
  granted caps (including module admin), events and defpact state are
  gone. After `commit-tx`, an unqualified `(f)` from an earlier `use`
  fails with `Cannot find module:  f`, and table operations need
  `(env-module-admin m)` again (observed).
- Tx ids start at 0 and increase only on a transactional commit; a
  rollback does not consume an id (observed: begin 0, rollback 0, begin 0,
  commit 0, begin 1).
- Database operations do **not** need an open tx. Modules, tables and rows
  can be created at top level outside `begin-tx`; those writes are logged
  under the current tx id (MockPersistence `record`, :397-400).
- Rollback restores user tables, modules, keysets, namespaces, defpacts
  and the tx-log queue to the snapshot taken at `begin-tx`. Module
  **sources** are not in the snapshot and are not restored
  (`pact/Pact/Core/Persistence/MockPersistence.hs:88-97, 193-203`).

### A.8 Interactive mode

`pact` with no arguments (M:117, R:90-145):

- Haskeline, prompt `pact> `, continuation prompt `....> `, history in
  `./.pc-history`, tab completion over natives, special forms, top-level
  names, module names, `module.member` names, and file names inside
  string quotes (RU:205-229). With stdin not a terminal it still prints the
  prompts (observed).
- Each line is parsed and run as a program named `(interactive)`. If it
  fails with exactly the parse error `Expected: [')']`, the line is kept
  and the next one appended after a newline, under the continuation
  prompt, until it parses (R:107-109, 110-127). Any other error (including
  an unclosed string) is printed.
- Every non-unit value is printed (the trace printer is not muted), via
  `show . pretty`, which is the same layout as A.3. Errors render as in
  A.5 with file `(interactive)`.
- There are no `:` commands. `ReplAction`/`parseReplAction` exist in RU
  but are unused; `:debug all` is a parse error
  `Unexpected input after expr, remaining tokens: [:, ident<debug>, ident<all>]`
  (observed).
- End of input prints `goodbye`. Exit code 0 whatever happened.
- `load` from the prompt resolves paths against the cwd.

### A.9 `--trace`, `--coverage`, `--findscript`

- `-t`: see A.3. Debug flags print `----------- Lexer output -----------------`
  style banners to stdout (RU:123-133).
- `-c`: writes LCOV to `<dir of FILE>/coverage/lcov.info` (R:65-69),
  creating the directory. Functions, defcaps and defpacts of modules
  loaded while enabled are instrumented (RC:294-339). Observed: line
  numbers in `FN:` and `DA:` are **0-based**; branches come from `if`
  (`BRDA:<line>,<line>,0|1,<hits>`).
- `-r` with a `.pact` file: runs `<name>.repl` if it exists, else the
  only `.repl` in that directory, else the `.pact` itself (M:163-173).

### A.10 How pact-tests drives `.repl` files

`pact-tests/Pact/Core/Test/ReplTests.hs` runs every `.repl` and `.pact` in
`pact-tests/pact-tests/` four times: CEK and direct evaluators, each over
the mock database and over SQLite `:memory:` (`:43-49`). The source path is
`pact-tests/pact-tests/<file>`, so nested loads resolve inside that
directory. Print and trace output are discarded (`ReplTestUtils.hs`). A
test passes when:

1. the program returns without a `PactError`, and
2. every recorded `ReplTestResult` is `ReplTestPassed`, and
3. for every module in the database, its hash equals the hash of the same
   module with repl-builtin wrappers removed (`:87-97`), so repl natives
   must not perturb module hashes.

`kda-pact-conformance`'s `repl_tests` runs the same files on both
databases with these criteria; criterion 3 becomes a module's hash
surviving a round trip through the REPL's stored encoding.
`LegacySerialiseTests.hs` reuses the driver after writing Pact 4 module
rows into the mock database (`legacy_serial_tests`, through
`Repl::write_module_row`). The scripts below the top level are not run by
the reference's suite; `nested_scripts` compares them with what the
reference binary prints once their `(typecheck ...)` forms are removed.

## B. The command line

`pact --help` (observed):

```
Usage: pact [(-v|--version) | (-b|--builtins) | --lsp | (-a|--apireq REQ_YAML)
              [-l|--local] |
              (-u|--unsigned REQ_YAML) | (-g|--genkey) | [-r|--findscript]
              [-t|--trace] [-c|--coverage] FILE |
              (-s|--server CONFIG) | --check-shadowing FILE]
```

The modes are mutually exclusive (M:59-69):

- none: interactive REPL (A.8).
- `-v/--version`: `pact version 5.4.1`.
- `-b/--builtins`: every native name (core and repl, overloads removed)
  one per line, in double quotes; 161 lines.
- `--lsp`: language server over stdio.
- `[-r] [-t] [-c] FILE`: run a file (A.1, A.9).
- `--check-shadowing FILE`: parse with the repl grammar and print every
  native shadow as `<sl>:<sc>-<el>:<ec>: Variable map shadows native of the same name in top level expression`
  (0-based span, no file name), exit 0; a parse error prints
  `<span>: <error>` (RC:265-279).
- `-g/--genkey`: prints `public: <hex>` and `secret: <hex>` (ed25519, lower
  hex, M:154-158).
- `-a/--apireq REQ_YAML [-l]`: builds and signs a command, prints JSON:
  `{"cmds":[<command>]}` (a `/send` body) or, with `-l`, the bare command
  (a `/local` body).
- `-u/--unsigned REQ_YAML`: prints YAML `SigData` for offline signing:
  `cmd: '<payload json>'`, `hash: <b64url>`, `sigs:` mapping each signer
  key to `null`.
- `-s/--server CONFIG`: HTTP server (below).
- Bad options: optparse prints the usage to stderr, exit 1.

`OAddSigsReq`, `OCombineSigs` and `OSignCmd` exist in `ReplOpts` (M:47-49)
and their handlers in `Client.hs`, but no flag parses to them: signing
helpers are unreachable from this binary.

### B.1 Request YAML

`pact-request-api/Pact/Core/Command/Client.hs`:

- Fields (`:202-250`): `type` (`exec` default, or `cont`), `code` or
  `codeFile`, `data` or `dataFile`, `keyPairs` (`public`, `secret`,
  optional `address`, `scheme`, `caps`), `signers` (`public`, optional
  `address`, `scheme`, `caps`), `verifiers`, `nonce`, `publicMeta`
  (`chainId`, `sender`, `gasLimit`, `gasPrice`, `ttl`, `creationTime`),
  `networkId`; for `cont`: `pactTxHash`, `step`, `rollback`, `proof`.
- `codeFile`/`dataFile` are relative to the YAML file's directory
  (`:552-563`). Neither `data` nor `dataFile`: data is unit, encoded as
  `null`.
- `data` goes through the stable PactValue JSON decoder, so a JSON number
  becomes a **decimal** (`{"a": 1}` re-encodes as `1`, observed).
- `-a` rejects `signers`; `-u` requires `signers` and rejects `keyPairs`
  (`:532-544`). `-u` also parses the code, so syntax errors fail there.
- Defaults: nonce = `show` of the current time; no `publicMeta` at all
  gives chain id `""`, ttl 0 and creation time 0, while a `publicMeta`
  block fills missing fields with chain `""`, sender `""`, gas limit 0,
  gas price 0, ttl 1800, creation time now (`:581-598`).
- Quirk: an unsigned `cont` request wraps the nonce in `show`, so it gains
  literal quotes (`:758`).
- Errors throw a `userError` listing the valid fields (`:938`).

Observed `-a` payload string (field order is the encoder's):

```
{"networkId":"testnet04","payload":{"exec":{"data":{"a":1,"b":1.5},"code":"(+ 1 2)"}},
 "signers":[{"pubKey":"<hex>"}],"meta":{"creationTime":1700000000,"ttl":600,
 "gasLimit":1000,"chainId":"0","gasPrice":1.0e-5,"sender":"alice"},"nonce":"n1"}
```

The outer command is `{"hash":...,"sigs":[{"sig":"<hex>"}],"cmd":"<payload>"}`.

### B.2 Server mode

`pact -s config.yaml` (`pact-request-api/Pact/Core/Command/Server.hs:195-390`):

- Config keys: `port` (required), `verbose` (required, unused),
  `persistDir`, `logDir`, `gasLimit` (unused). A YAML error prints the
  parse error and exits 0 (M:135-137).
- Binds `127.0.0.1:<port>`, CORS for GET/POST. Logs Apache-style to stdout
  or `<logDir>/pact-server.log`.
- Storage: SQLite at `<persistDir>/pactdb.sqlite`, else `:memory:`, plus a
  history table `SYS:PactServiceHistory (reqkey TEXT PRIMARY KEY, cmddata BLOB)`
  holding the JSON command result.
- Routes: `POST /api/v1/send` (`{"cmds":[...]}`, each run
  `Transactional`, returns `{"requestKeys":[...]}`), `/poll`
  (`{"requestKeys":[...]}`), `/listen` (`{"listen": key}`, 404 if
  unknown), `/local` (one command, `Local` mode), `GET /version`
  (`pact version 5.4.1`).
- Every command runs with free gas, `SimpleNamespacePolicy`, default
  public data and no execution flags; the result's `gas` is 0.
- `/local` results are stored in the history too, so a later `/send` of
  the same command fails with
  `Request key: <k> has already been submitted. If you are resubmitting a valid transaction, try changing the nonce in the payload`
  (HTTP 400).
  The command runs (and a `/send` commits) before the history check, so a
  resubmitted command's writes are kept; a batch stops at its first such
  command, the ones before it recorded (probed).
- Request keys are the hash the command claims; a command that fails
  verification is recorded as `EvalError`
  `Program encountered an unhandled error: Invalid command: <reason>`.
  Empty code fails with `... unhandled error: empty input` but keeps its
  `logs` and `txId`. A continuation with a proof fails with
  `Continuation error: Cross-chain continuations not supported`.
- `/poll` answers 404 if any key is unknown, otherwise an object keyed in
  the legacy hash-map order, each key once; `/listen` never waits.
- servant's checks, in order: unknown path 404 (one trailing `/` is
  ignored, segments are percent-decoded), method 405 (`/version` takes GET
  and HEAD), `Accept` 406 (http-media matching; the answer is
  `application/json;charset=utf-8`), `Content-Type` 415 (any
  `application/json`, parameters ignored; none is `octet-stream`), body
  400 with aeson's message. Error bodies are plain text with no
  `Content-Type`. JSON syntax errors carry aeson 2.2's decoder messages
  (`Unexpected end-of-input, expecting JSON value`, `Trailing garbage`).
- CORS is wai-cors: with an `Origin`, `OPTIONS` is answered for any path
  (`Access-Control-Allow-Methods: GET, POST, HEAD`, the allowed headers
  `authorization, content-type, Accept, Accept-Language, Content-Language`,
  `Max-Age: 86400`), a refused preflight is a 400 with
  `Content-Type: text/html; charset-utf-8`, and other responses gain
  `Access-Control-Allow-Origin: *`.
- Result shape (observed):
  `{"gas":0,"result":{"status":"success","data":<value>},"reqKey":...,"logs":<b64 hash of tx logs>,"metaData":null,"continuation":<defpact exec or null>,"txId":<n or null>}`;
  failures carry
  `{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"boom","info":"<toplevel>:0"}}`.

## C. Values and persistence

### C.1 PactValue

`pact/Pact/Core/PactValue.hs:73-84`: `PLiteral` (string, integer,
decimal, bool, unit), `PList` (vector), `PGuard`, `PObject`
(`Map Field PactValue`, ordered by field text), `PModRef`, `PCapToken`
(name is a fully qualified name including module hash), `PTable`
(table name, module hash, schema), `PTime` (pact-time `UTCTime`).

`pactValueToText` (`:138-190`), used by `format` and string conversion,
differs from `Pretty`: keysets render `KeySet {keys: [k1, k2],pred: keys-all}`,
keyset refs `'name` (one quote), cap tokens `CapToken(m.C 1 "x")`,
objects `{"a": 1,"b": 2}`, decimals with `.0` when scale is 0.

### C.2 Guards and keysets

`pact/Pact/Core/Guards.hs`:

- `KeySet { keys :: Set PublicKeyText, pred :: KSPredicate }`. Keys are
  a set (sorted, deduplicated). Predicates: `keys-all`, `keys-any`,
  `keys-2`, or a custom predicate named by a bare native name or a
  qualified defun (`:124-138`).
- Enforcement (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:957-994`):
  count the message sigs whose key is in the set (after capability
  filtering of scoped sigs). `keys-all` needs `matched >= count`,
  `keys-any` `>= 1`, `keys-2` `>= 2`. A custom predicate is called with
  `(count matched)` as two integers and must return a bool. Failure is
  `KeysetPredicateFailure`.
- Reading from message data (`pact/Pact/Core/IR/Eval/Runtime/Utils.hs:561-602`):
  either a list of key strings (`keys-all`) or an object with `keys` and an
  optional `pred` (missing means `keys-all`; present but not a string
  fails). Key formats (64 lowercase hex, or `WEBAUTHN-` + hex COSE key with
  alg -7 or -8) are only checked when `EnforceKeyFormats` is set; the REPL
  sets no flags.
- Keyset names (`:76-110`): `KeySetName name (Maybe namespace)`, parsed as
  `ns.name` when both parts are identifiers, else the whole string as a
  legacy name. Stored under the rendered name `ns.name` or `name`.
  `define-keyset` rewrites an existing keyset only if the old keyset is
  satisfied; a new one needs the current namespace and its user guard when
  `RequireKeysetNs` is set, otherwise it is written directly
  (`pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1145-1166`).
- `GKeySetRef`, `GUserGuard (fun, args)`, `GCapabilityGuard (name, args,
  Maybe pactId)`, `GModuleGuard (module, name)`, `GDefPactGuard (pactId,
  name)`. Module and pact guards emit deprecation warnings on creation
  (observed).

### C.3 Principals

`pact/Pact/Core/Principal.hs` and `createPrincipalForGuard`
(`pact/Pact/Core/IR/Eval/Runtime/Utils.hs:611-648`). `H(x)` is
base64url-unpadded Blake2b-256:

- `k:<key>`: a keyset with exactly one key, `keys-all`, and the key in
  ed25519 hex format.
- `w:<H(concat of sorted keys' UTF-8)>:<pred>`: any other keyset; `pred`
  is `keys-all`, `keys-any`, `keys-2` or the custom name.
- `r:<keyset name>`: keyset ref (`r:foo`, `r:ns.foo`).
- `u:<qualified fun>:<H(concat of stable-JSON of each arg)>`.
- `m:<module name>:<guard name>`.
- `p:<pact id>:<name>`.
- `c:<H(qualified cap name UTF-8 ++ stable-JSON of each arg ++ pactId UTF-8 if any)>`.

Observed: `u:m.ug:A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY`,
`m:m:mg`, `c:otjNMo8oHeRyq0rY5gKxHa3o6Uljhjsxw5pUg7QV3AI`.

Parsing (`:70-122`): `k:` needs exactly 64 hex digits (either case),
hashes are exactly 43 base64url characters, names are identifiers with up
to two dots, followed by end of input.

### C.4 Time

pact-time (`kadena-refs/pact-time/src/Pact/Time/Internal.hs:87-180`):
`UTCTime` is an `Int64` count of microseconds since the Modified Julian Day
epoch, 1858-11-17T00:00:00Z. POSIX micros = stored value minus
3506716800000000 (verified from stored bytes: 2020-01-01T00:00:00Z is
5084553600000000). No leap seconds.

`time` parses with `%Y-%m-%dT%H:%M:%SZ`; `parse-time` and `format-time`
take the user format
(`pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1465-1490`). Format
codes (`kadena-refs/pact-time/src/Pact/Time/Format/Internal.hs:415-610`):

- Date: `%Y` year, `%y` 2-digit, `%C` century, `%m` month, `%B`/`%b`/`%h`
  month names, `%d` day, `%e` space-padded day, `%j` day of year (3
  digits), `%a`/`%A` weekday names, `%u` (1-7), `%w` (0-6), `%U`/`%W`
  Sunday/Monday week, `%G`/`%g`/`%f`/`%V` ISO week date, `%D` =
  `%m/%d/%y`, `%F` = `%Y-%m-%d`.
- Time: `%H`, `%I`, `%k`, `%l`, `%M`, `%S`, `%p` (`AM`), `%P` (`am`),
  `%R`, `%T`, `%v` 6-digit microseconds, `%q` 12 digits (micros then
  `000000`), `%Q` `.` plus micros with trailing zeros dropped, empty when
  zero.
- Zone: `%z` `+0000`, `%N` `+00:00`, `%Z` `UTC`; `%s` POSIX seconds.
- Aggregates `%c`, `%r`, `%X`, `%x` from the default locale; `%%`.
- Modifiers `-`, `_`, `0`, `^`, `#` are ignored. Unknown codes are left
  verbatim, so `%3q` prints `%3q` (observed).

### C.5 JSON (stable encoding)

`SE` with `kadena-refs/pact-json`. Used for command results, `/local`,
`env-data` round trips, `u:`/`c:` principal hashes and legacy rows.
Strings are escaped as `\"`, `\\`, `\n`, `\r`, `\t`, other controls
`\u00XX`, all else raw UTF-8 (`pact-json/src/Pact/JSON/Encode.hs:386-407`).

- String: JSON string. Bool: `true`/`false`. Unit: `null`.
- Integer: `{"int": n}` when `|n| <= 2^53-1`, else `{"int": "<digits>"}`
  (SE:111-128).
- Decimal: when `|mantissa| <= 2^53-1`, a JSON number formatted from
  `Scientific`: if the normalised base-10 exponent is in `0..1024` the
  integer is written out (`1.0` gives `1`, `100.0` gives `100`), otherwise
  Data.Scientific's generic format, fixed for `0.1 <= |x| < 10^7` and
  exponent form outside (`1.5`, `1.0e-5`, `1.23456785e7`). Larger
  mantissa: `{"decimal": "<show d>"}` (observed all four).
- List: array.
- Object: keys in **legacy HashMap order**, not sorted (SE:396-401 via
  `legacyMap`). The order is that of unordered-containers-0.2.15 with
  hashable-1.3.0 (`pact-json/src/Pact/JSON/Legacy/HashMap.hs`,
  `Hashable.hs:52-166`): hash = FNV-1 over the key's UTF-16LE bytes,
  64-bit wrapping, starting from `-2578643520546668380`, each step
  `h = (h * 16777619) xor byte`; keys are then ordered by the hash's 4-bit
  nibbles from least significant upward, ties (full collisions) in
  ascending text order. Verified against the binary: `{"zz","a","b","aa","c"}`
  is emitted in exactly that order, and keysets emit `pred` before `keys`.
- Time: `{"time": "%Y-%m-%dT%H:%M:%SZ"}` when the microsecond count is a
  multiple of **1000**, else `{"timep": "%Y-%m-%dT%H:%M:%S.%vZ"}`
  (`pact/Pact/Core/Legacy/LegacyCodec.hs:123-155`). The divisor is a known
  bug kept for replay: a time with whole milliseconds is written without
  them, losing precision (observed: `+0.001s` encodes as
  `"2020-01-01T00:00:00Z"`).
- Keyset: `{"pred": "<pred>", "keys": [sorted keys]}`. Decoding accepts
  that object (pred optional) or a bare key list.
- Keyset ref: `{"keysetref": "name"}` or
  `{"keysetref": {"ns": "ns", "ksn": "name"}}`.
- User guard: `{"args": [...], "fun": "m.ug"}`.
- Capability guard: `{"cgPactId": null|"id", "cgArgs": [...], "cgName": "m.C"}`.
- Module guard: `{"moduleName": {"namespace": null|"ns", "name": "m"}, "name": "g"}`.
- Defpact guard: `{"pactId": "...", "name": "..."}`.
- Modref: `{"refSpec": [module names], "refName": {"namespace": null, "name": "m"}}`.
- Cap token: `{"#ctName": "m.C.{<hash>}", "#ctArgs": [...]}`.
- Table: `{":tableName": "m:t", ":moduleHash": "...", ":schema": {"sc_name": "m.s", "sc_fields": {...}}}`.

Decoding a PactValue tries literal, list, guard, modref, time, cap token,
table, object, in that order (SE:610-619). A JSON number always decodes
to a **decimal**.

The legacy (Pact 4) row format `{"$d": {...}}` tags non-scalar values as
`{"$t": "o"|"g"|"ct"|"tv"|"m", "$v": ...}` (SE:784-840). Pact 5 only reads
it.

### C.6 CBOR storage encoding

Every stored blob is a document: CBOR unsigned `0` (version `V1_CBOR`)
followed by a CBOR **byte string** containing the inner encoding
(`pact/Pact/Core/Serialise.hs:70-77, 142-145, 183-191`). Decoders first try
the legacy JSON format (C.5), then the document (`:102-140`).

Inner encodings (CB) use the `serialise` library's defaults for primitives,
confirmed from stored bytes:

- `Text`: major type 3. `Word`/`Int`: major 0/1. `Integer`: major 0/1 if it
  fits 64 bits, else tag 2/3 with big-endian magnitude bytes
  (`100000000000000000000` is `C2 49 05 6B C7 5E 2D 63 10 00 00`).
  `Bool`: `F4`/`F5`. `Hash`/`ShortByteString`: major 2.
- `Maybe a`: `Nothing` = `80` (empty array), `Just x` = `81 x`.
- Haskell list `[a]`: `80` when empty, otherwise **indefinite**-length
  array `9F ... FF`. `Vector` and `Set`: definite arrays (sets ascending).
  `Map`: definite map, keys ascending.

Encodings, each an array, tag first where there is one:

- `Literal` (CB:337): `[0, text]`, `[1, integer]`, `[2, decimal]`, `[3]`
  (unit), `[4, bool]`.
- `Decimal` (CB:328): `[places (uint), mantissa (integer)]`; `1.5` is
  `82 01 0F`.
- `PactValue` (CB:1032): `[0, literal]`, `[1, vector]`, `[2, guard]`,
  `[3, map text->value]`, `[4, modref]`, `[5, captoken]`,
  `[6, int64 MJD micros]`, `[7, tablevalue]`.
- `Guard` (CB:964): `[0, keyset]`, `[1, keysetname]`, `[2, userguard]`,
  `[3, capguard]`, `[4, moduleguard]`, `[5, defpactguard]`.
- `KeySet`: `[set of key text, predicate]`. `KSPredicate`: `[0]` all,
  `[1]` keys-2, `[2]` any, `[3, parsedtyname]`. `ParsedTyName`:
  `[0, qualifiedname]` or `[1, barename text]`.
- `KeySetName`: `[name, maybe namespace text]`. `ModuleName`:
  `[name, maybe namespace]`. `QualifiedName`: `[name, modulename]`.
  `FullyQualifiedName`: `[modulename, name, hash bytes]`.
- `UserGuard`: `[qualifiedname, list args]`. `CapabilityGuard`:
  `[qualifiedname, list args, maybe pactid]`. `ModuleGuard`:
  `[modulename, text]`. `DefPactGuard`: `[pactid text, name]`.
- `ModRef`: `[modulename, set of modulename]`. `CapToken`:
  `[name, list args]` (fully qualified name in values). `TableValue`:
  `[tablename, modulehash, schema]`; `TableName`: `[name, modulename]`;
  `Schema`: `[qualifiedname, map field->type]`; `Type`: `[0, prim]`,
  `[1, type]` list, `[2]` any list, `[3, set of modulename]` modref,
  `[4, schema]` object, `[5]` any object, `[6, schema]` table, `[7]` cap
  token, `[8]` any; `PrimType`: bare uint 0-6 for integer, decimal, bool,
  string, guard, time, unit.
- `RowData` (CB:176): the map `Field -> PactValue` directly.
- `Namespace` (CB:167): `[name, user guard, admin guard]`.
- `DefPactExec` (CB:1092), stored as `Maybe` (`Nothing` = finished):
  `[stepCount, maybe yield, step, pactid, continuation, stepHasRollback,
  map pactid->nested]`. `NestedDefPactExec`: the same without
  `stepHasRollback`. `Yield`: `[map data, maybe provenance, maybe source
  chain]`. `Provenance`: `[chain id, module hash]`. `DefPactContinuation`:
  `[qualifiedname, list args]`.
- `ModuleData` (`CB:740-925`), the `SYS:Modules` row: `[0, module, map
  fqn->def]` or `[1, interface, map fqn->def]`, but the array header says
  **2** items while three follow; the decoder expects the same header.
  The map holds the definitions of other modules the code reaches, keys
  ascending. `Module`: `[name, governance, list defs, set blessed, list
  imports, list implements, hash, tx hash, info]`; `Interface`: `[name,
  list defs, list imports, hash, tx hash, info]`. The source is not in
  the encoding (decoded modules get empty code); it is written separately
  to `SYS:ModuleSources` under `module{hash}`. Definitions and terms are
  the module hash's grammar (`docs/reference/lowering.md`) with real
  hashes and each `info` filled in: on chain (`LineInfo`,
  `serialisePact_lineinfo_pact51`) the zero-based start line as a bare
  integer; in the REPL (`FileLocSpanInfo`,
  `serialisePact_repl_fileLocSpanInfo`) `[file text, [start line, start
  column, end line, end column]]`, and natives are numbered as
  `ReplCoreBuiltin`. Both verified byte for byte against the server's
  rows and the REPL's `MOpLoadModule` sizes.
- A module read from the database is charged
  `MOpLoadModule <length of the stored document>`
  (`MockPersistence.hs:262-270`, `SQLite.hs:408`).

Decoded example, row `k1` of a user table (observed bytes):

```
00 58 66               version 0, bytes(102)
A8                     map(8), keys ascending "a".."h"
61 61 82 00 82 01 01   "a": PLiteral (LInteger 1)
61 62 82 00 82 02 82 01 0F   "b": decimal 1.5
61 65 82 06 1B 00 12 10 5F E3 2B 60 00   "e": time 2020-01-01
61 66 82 02 82 00 82 81 62 61 62 81 02   "f": keyset {"ab"} keys-any
```

and a capability guard argument list `9F 82 00 82 01 01 FF` (indefinite).

### C.7 Persistence interface

`pact/Pact/Core/Persistence/Types.hs`:

- Domains (`:183-196`) and their table names (`renderDomain`, `:303-310`):
  user tables `<module>_<table>` (module rendered with namespace,
  `ns.mod_tbl`), `SYS:KeySets`, `SYS:Modules`, `SYS:Namespaces`,
  `SYS:Pacts`, `SYS:ModuleSources`.
- Row keys: keyset name rendered, module name rendered, pact id, namespace
  name, `module{hash}` for sources, the user row key.
- Write types: `Insert` (fail if present, `RowFoundError`), `Update` (fail
  if absent, `NoRowFound`; new fields merged over old), `Write` (insert or
  replace).
- `TxLog { domain, key, value bytes }`. Every write appends one with the
  encoded blob. Creating a table appends
  `TxLog "SYS:usertables" <bare table name> <stable JSON>` with value
  `{"utModule":{"namespace":null,"name":"m"}}`. Commit returns the logs in
  write order. `hashTxLogs` (`:154-158`) is Blake2b-256 over the
  concatenation of `"D" <> domain <> "K" <> key <> "V" <> value` per log;
  it is the `logs` field of command results.
- `TxId` is a `Word64`. `beginTx` returns the current id in
  `Transactional` mode and `Nothing` in `Local`.

### C.8 In-memory database (REPL)

`pact/Pact/Core/Persistence/MockPersistence.hs`:

- One `Map` per system domain from rendered key to encoded bytes, and
  `Map tableName (Map RowKey bytes)` for user tables (`:41-97`). Values are
  stored encoded, so every read decodes and every write encodes, as in
  production.
- `beginTx` (`:149-160`): if a snapshot exists returns `Nothing` (nested
  begin), else snapshots tables and logs and returns the current id.
- `commitTx` (`:162-191`): transactional clears the snapshot, increments
  the id and returns that id's logs; `Local` restores the snapshot and
  returns the logs.
- `rollbackTx` restores the snapshot. Both throw `NotInTx` without one.
- `createUserTable` fails with `TableAlreadyExists`; reads and writes on a
  missing table fail with `NoSuchTable`.
- `Write` replaces the row; `Update` merges (`:317-370`).
- `keys` returns keys ascending (Map order).

### C.9 SQLite database

`pact/Pact/Core/Persistence/SQLite.hs`, used by the server and by the SQLite
run of the REPL tests:

- Pragmas: `synchronous = OFF`, `journal_mode = MEMORY`,
  `locking_mode = EXCLUSIVE`, `temp_store = MEMORY`, `page_size = 1024`
  (`:103-110`).
- System tables (`:112-141`):
  `CREATE TABLE IF NOT EXISTS "<name>" (rowkey TEXT, txid UNSIGNED BIGINT NOT NULL, rowdata BLOB NOT NULL, UNIQUE (txid, rowkey));`
  plus index `"<name>_ix"` on `txid DESC`.
- User tables (`:280-301`):
  `CREATE TABLE IF NOT EXISTS "<mod>_<tbl>" (txid UNSIGNED BIG INT, rowkey TEXT, rowdata BLOB, UNIQUE (txid, rowkey))`,
  no index, no `NOT NULL`. There is no `SYS:usertables` table; that domain
  exists only in tx logs.
- Read: `SELECT rowdata FROM "<t>" WHERE rowkey = ? ORDER BY txid DESC LIMIT 1`.
  Keys: `SELECT DISTINCT rowkey ... ORDER BY rowkey DESC`, then reversed
  by accumulation, so ascending. Writes: `INSERT` for a new user row,
  `INSERT OR REPLACE` otherwise, with the current tx id.
- `Write` on an existing user row **merges** new fields over the old row
  (`:322-341`), unlike the mock, which replaces. With full-schema rows
  both give the same result.
- `beginTx` runs `BEGIN TRANSACTION`; commit `COMMIT TRANSACTION` and
  increments the id (or `ROLLBACK` in `Local`); rollback
  `ROLLBACK TRANSACTION`.
- Bug: reading `DModuleSource` uses the `SYS:Modules` statement
  (`:414`).

Chainweb's Pact 5 backend uses the same domain table names and the
`rowkey, txid, rowdata` layout with `UNIQUE (rowkey, txid)`, adds
`BlockHistory`, `VersionedTableCreation`, `VersionedTableMutation` and
`TransactionIndex`, and records `SYS:usertables` the same way
(`kadena-refs/chainweb-node/src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:644, 809-880`).

## Uncertainties

- Line wrapping of guards and key lists depends on prettyprinter's
  `layoutPretty` fitting rules; only the two-key keyset case was observed.
  Deep nesting (a guard inside an object inside a list) needs the real
  algorithm, measured from the start of the value, not of the trace line.
- Relative ordering of stdout and stderr lines is a buffering accident;
  conformance should compare the streams separately.
- The legacy HashMap order was verified on short ASCII keys; full 64-bit
  collisions were not exercised.
- `serialise` primitive encodings are inferred from stored bytes, not
  read from the library source (not in `kadena-refs`); bignum and
  indefinite-list behaviour were observed directly.
- `--lsp` was not exercised.
