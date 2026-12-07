---
title: "Tutorial: Build a Full-Stack Pact 5 Todo dApp"
description: Scaffold, extend, formally verify, test, and deploy an end-to-end Pact 5 + React Todo dApp with live Chainweb devnet hot-reloading, typed TypeScript bindings, and a testnet06 rollout.
---

# Tutorial: Build a Full-Stack Pact 5 Todo dApp

In this hands-on tutorial, you will build a complete, production-structured Pact 5 smart contract and React dApp from scratch. Starting from the built-in `todo` starter, you will add a new on-chain feature with a formal `@model` invariant, verify it mathematically with Z3, test it in both `.repl` and Vitest, wire the generated TypeScript bindings in React, and deploy it to `testnet06` using an encrypted keystore.

## What You'll Build

```mermaid
flowchart LR
  Pact["pact/todos.pact + @model Invariants"] --> Verify["pact test --gas-report + pact verify (Z3)"]
  Pact --> Dev["pact dev (10-Chain Local Chainweb + Auto-Codegen)"]
  Dev --> Gen["src/pact/todos.ts (Typed Bindings)"]
  Gen --> React["React dApp (useLocalRead + useSendTransaction + Dev Wallet)"]
  Pact --> Testnet["pact deploy --network testnet (Principal Namespace)"]
```

By the end of this tutorial, you will have:

1. A capability-guarded `todos` smart contract with per-account storage, structured `@event` logging, a `set-priority` feature, and SMT-verified `@model` invariants.
2. Fast native `.repl` unit tests with gas reporting and isolated Vitest integration tests against a real Chainweb fork.
3. A live React + Vite frontend with zero-mock wallet signing, automatic refetching via `useLocalRead` and `useSendTransaction`, and instant contract hot-reload.
4. A reproducible `testnet06` deployment configuration backed by `pact key` and a principal namespace.

## Prerequisites

- The `pact` CLI installed (`pact --version`) — see [Installation](/getting-started/installation).
- Node.js 20+ (or Bun / pnpm) for the React frontend and Vitest suite.
- Optional for Step 3: **Z3** (`brew install z3` or your OS package manager) for formal verification with `pact verify`.

:::tip Try it in the Browser Playground ↗
Want to experiment with Pact 5 capabilities, tables, and `.repl` tests immediately without installing anything locally? Open the [Browser Playground ↗](/playground/) to run Pact 5 and inspect gas and events right in your browser.
:::

---

## Step 1: Scaffold the Project & Inspect `pact.toml` and `pact/todos.pact`

Scaffold a full-stack Pact + React + Vite + Vitest project using the `todo` starter template:

```bash
pact new todos --app --template todo --yes
cd todos
```

`pact new` writes the contract, `.repl` tests, React frontend, Vitest configuration, generates your initial TypeScript bindings in `src/pact/`, initializes Git, and installs JavaScript dependencies.

Open `pact.toml` to see how a single manifest drives your entire local and production workflow:

```toml
[project]
name = "todos"
namespace = "todos"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[codegen]
out = "src/pact"
runtime = "wasm"
modules = ["coin"]

[test]
js = "vitest"

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = "petersen"
genesis = "development"
accounts = ["alice", "bob"]
namespace = "todos"

[networks.local.signers]
deployer = { dev = "alice" }
```

### Inspect `pact/todos.pact`

Open `pact/todos.pact`. Notice four foundational Pact 5 patterns working together:

```pact
(namespace "todos")

(module todos GOVERNANCE
  @doc "Todo lists, one per account. A todo belongs to the account that created it, and only that account's guard can change it."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module needs the project's admin keyset."
    (enforce-keyset "todos.admin"))

  (defconst MAX-TITLE-LENGTH:integer 120
    @doc "The longest title a todo can have, in characters.")

  (defconst MAX-ID-LENGTH:integer 64
    @doc "The longest id a todo can have, in characters.")

  (defschema todo
    @doc "A todo of OWNER under the id ID. Rows cannot be deleted, so a removed todo keeps its row with REMOVED set and listings leave it out."
    id:string
    owner:string
    guard:guard
    title:string
    completed:bool
    removed:bool)

  (deftable todos:{todo})

  (defcap OWNER:bool (owner:string id:string)
    @doc "Held while changing OWNER's todo ID: the guard stored with it must pass."
    (enforce-guard (at 'guard (read todos (todo-key owner id)))))
  ...
```

Look closely at `create-todo` and `toggle-todo`:

```pact
  (defun create-todo:string (owner:string id:string title:string guard:guard)
    @doc "Creates OWNER's todo ID titled TITLE, guarded by GUARD, which must be OWNER's own guard. An id stays taken once used, by a removed todo too."
    (enforce (validate-principal guard owner) "The owner must be the guard's principal")
    (enforce (> (length id) 0) "A todo needs an id")
    (enforce
      (<= (length id) MAX-ID-LENGTH)
      (format "An id has at most {} characters" [MAX-ID-LENGTH]))
    (enforce (not (contains ":" id)) "An id cannot contain ':'")
    (enforce-title title)
    (with-default-read todos (todo-key owner id)
      { 'id: "" }
      { 'id := taken }
      (enforce (= taken "") (format "Todo {} already exists" [id])))
    (insert todos (todo-key owner id)
      { 'id: id
      , 'owner: owner
      , 'guard: guard
      , 'title: title
      , 'completed: false
      , 'removed: false })
    (with-capability (OWNER owner id)
      (emit-event (TODO_CREATED owner id title)))
    id)
```

**What just happened?**

- **Principal-bound ownership:** `(validate-principal guard owner)` guarantees that `owner` (for example `k:<pubkey>`) cryptographically matches the `guard` stored on the row—so no attacker can front-run another user's account name with their own keyset.
- **Scoped capability guard:** Every mutation (`create-todo`, `toggle-todo`, `rename-todo`, `remove-todo`) acquires `(OWNER owner id)`, which reads the row's stored guard and enforces it. Wallets can scope a user's signature to a single `(todos.OWNER owner id)` capability so the signature cannot touch any other todo.
- **Upgrade-safe tail:** At the bottom of `pact/todos.pact`, `(if (read-msg "upgrade") "Upgraded todos" (create-table todos))` creates the table on first install and skips table creation on upgrades.

---

## Step 2: Add Priorities & Formal `@model` Invariants

Let's extend `pact/todos.pact` with two real improvements:

1. A bounded `priority:integer` field (`1` = low, `2` = normal, `3` = high) and a `set-priority` mutation with a `TODO_PRIORITY_SET` event.
2. Formal `@model` schema invariants and function properties so `pact verify` mathematically proves that no transaction can ever write an invalid title, malformed ID, out-of-range priority, or unguarded update.

Update the constants, schema, events, `create-todo`, and add `set-priority` in `pact/todos.pact`:

```pact
  (defconst MIN-PRIORITY:integer 1
    @doc "Lowest valid priority (1 = low).")

  (defconst MAX-PRIORITY:integer 3
    @doc "Highest valid priority (3 = high).")

  (defschema todo
    @doc "A todo of OWNER under the id ID. Rows cannot be deleted, so a removed todo keeps its row with REMOVED set and listings leave it out."
    @model
      [ (invariant (> (length id) 0))
        (invariant (<= (length id) MAX-ID-LENGTH))
        (invariant (not (contains ":" id)))
        (invariant (> (length title) 0))
        (invariant (<= (length title) MAX-TITLE-LENGTH))
        (invariant (>= priority MIN-PRIORITY))
        (invariant (<= priority MAX-PRIORITY)) ]
    id:string
    owner:string
    guard:guard
    title:string
    priority:integer
    completed:bool
    removed:bool)
```

Add the event capability, priority helper, and `set-priority` function:

```pact
  (defcap TODO_PRIORITY_SET:bool (owner:string id:string priority:integer)
    @doc "OWNER changed priority of todo ID to PRIORITY."
    @event
    true)

  (defun enforce-priority:bool (priority:integer)
    @doc "Fails unless PRIORITY is between MIN-PRIORITY and MAX-PRIORITY."
    (enforce
      (and (>= priority MIN-PRIORITY) (<= priority MAX-PRIORITY))
      (format "Priority must be between {} and {}" [MIN-PRIORITY MAX-PRIORITY])))
```

In `create-todo`, include `'priority: 2` (normal priority by default) in the `(insert todos ...)` object:

```pact
    (insert todos (todo-key owner id)
      { 'id: id
      , 'owner: owner
      , 'guard: guard
      , 'title: title
      , 'priority: 2
      , 'completed: false
      , 'removed: false })
```

Then add `set-priority` with explicit `@model` properties asserting both guard enforcement and exact post-state:

```pact
  (defun set-priority:integer (owner:string id:string priority:integer)
    @doc "Updates OWNER's todo ID to PRIORITY (1..3)."
    @model
      [ (property (row-enforced todos 'guard (+ owner (+ ":" id))))
        (property (= (at 'priority (read todos (+ owner (+ ":" id)) 'after)) priority))
        (fails-when (< priority MIN-PRIORITY))
        (fails-when (> priority MAX-PRIORITY)) ]
    (get-todo owner id)
    (enforce-priority priority)
    (with-capability (OWNER owner id)
      (update todos (todo-key owner id) { 'priority: priority })
      (emit-event (TODO_PRIORITY_SET owner id priority)))
    priority)
```

Finally, add a test transaction for `set-priority` in `pact/todos.repl` right before the upgrade transaction:

```pact
(begin-tx "Alice updates todo priority and bounds are enforced")
(use todos.todos)
(env-sigs
  [ { "key": "a11ce00000000000000000000000000000000000000000000000000000000000"
    , "caps": [(OWNER "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk")] } ])
(expect "default priority is 2" 2
  (at 'priority (get-todo "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk")))
(expect "setting priority to 3 returns 3" 3
  (set-priority "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" 3))
(expect-emitted "emits TODO_PRIORITY_SET" "todos.todos.TODO_PRIORITY_SET"
  ["k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" 3])
(expect-failure "priority 0 is rejected" "Priority must be between 1 and 3"
  (set-priority "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" 0))
(expect-failure "priority 4 is rejected" "Priority must be between 1 and 3"
  (set-priority "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" 4))
(commit-tx)
```

**What just happened?**

- The `defschema todo` invariants are checked inductively across **every** function in `todos` that writes to the `todos` table (`create-todo`, `toggle-todo`, `rename-todo`, `remove-todo`, and `set-priority`).
- Inside `set-priority`, `(row-enforced todos 'guard (+ owner (+ ":" id)))` takes three arguments (table, guard column symbol, row key) and proves that the row's stored guard was satisfied before the transaction committed.
- `(read todos (+ owner (+ ":" id)) 'after)` reads the post-transaction row state so the SMT solver proves the stored `priority` equals the requested `priority`.

---

## Step 3: Run Tests with Gas Reports & Formally Verify with Z3

Run your native `.repl` test suite with table-mode gas reporting:

```bash
pact test --repl --gas-report
```

You will see every transaction, assertion, and gas cost printed cleanly:

```text
pact/todos.repl
  ✓ Deploy todos
  ✓ Alice creates todos (gas ...)
  ✓ Alice toggles, renames and removes (gas ...)
  ✓ Bob cannot change Alice's todos (gas ...)
  ✓ Titles and ids are checked (gas ...)
  ✓ Alice updates todo priority and bounds are enforced (gas ...)
  ✓ The admin keyset upgrades the module (gas ...)
  ✓ No other key upgrades the module (gas ...)
```

Now run the SMT formal verifier on `pact/todos.repl` (which loads and sets up `todos.todos`):

```bash
pact verify pact/todos.repl
```

Expected output when Z3 proves every schema invariant and function property:

```text
Verification of todos.todos succeeded
```

:::info Catching Real Bugs with VM Counterexample Replay
Try temporarily deleting `(enforce-priority priority)` from `set-priority` and re-running `pact verify pact/todos.repl`. Z3 immediately finds a counterexample (`priority = 0`), replays it in the real Pact 5 VM (`kda-pact-vm`), and prints a **Confirmed** program trace showing the exact arguments and database state that broke the `defschema todo` invariant. Put `(enforce-priority priority)` back once you've seen it in action!
:::

Next, regenerate the TypeScript bindings so `setPriority` and the new `priority: bigint` field appear on the `Todo` type, and run the full test suite (both `.repl` and Vitest):

```bash
pact codegen
pact test
```

**What just happened?**

- `pact test --repl --gas-report` executed `pact/todos.repl` with the Chainweb table gas model so you can spot expensive operations (like `select`) early.
- `pact verify` symbolically executed every function in `todos.todos`, encoded all invariants and properties to SMT-LIB2, proved them `UNSAT` with Z3, and confirmed zero violations.
- `pact codegen` inspected your updated `todos` module interface and refreshed `src/pact/todos.ts` with the new `priority: bigint` field, `setPriority(...)` builder, and `TODO_PRIORITY_SET` event matcher.
- `pact test` ran both the `.repl` suite and `tests/todos.test.ts` on an isolated, per-worker Chainweb fork via `@pact-toolbox/vitest`.

---

## Step 4: Launch `pact dev` & Your Vite Dev Server

Start the live local Chainweb network, auto-deployer, and codegen watcher in one terminal:

```bash
pact dev
```

You will see the local 10-chain `petersen` network start, deploy `todos`, fund `alice` and `bob`, and print the live endpoints:

```text
Serving 10 chains of `development` at http://127.0.0.1:1848/chainweb/0.0/development
Explorer at http://127.0.0.1:1848/explorer
  alice      k:<alice-pubkey>  secret <alice-secret>
  bob        k:<bob-pubkey>    secret <bob-secret>
...
Watching for changes; Ctrl-C stops the network.
```

In a second terminal, start the React frontend:

```bash
npm run dev
```

Open the printed Vite URL (typically `http://localhost:5173`) in your browser. Click **Connect Wallet** and choose **Dev Wallet**—it discovers your running `pact dev` accounts (`alice` and `bob`) automatically with zero browser extensions required.

:::tip Instant Contract Hot-Reload
With both `pact dev` and `npm run dev` running, edit `pact/todos.pact` and save. `pact dev` automatically upgrades the module across your local chains, regenerates `src/pact/todos.ts`, and notifies `<PactProvider onDeployed={onDeployed}>` over SSE so your React app refetches fresh on-chain state without a manual refresh.
:::

---

## Step 5: Wire the New `setPriority` Mutation in React

Open `src/dapp/useTodos.ts`. Notice how clean the generated module integration is with `@pact-toolbox/react`:

```ts
import { useAccount, useBalance, useLocalRead, useSendTransaction } from "@pact-toolbox/react";
import { type Transaction, keyset } from "@pact-toolbox/wasm";

import { coin, todos } from "../pact/index.js";
import type { Todo } from "../pact/todos.js";
```

Let's inspect the two core hooks already wired in `src/dapp/useTodos.ts`:

1. **`useLocalRead`** queries `(todos.get-todos owner)` over `/local` (zero gas spent, no signature required) and automatically refetches after any transaction sent via `useSendTransaction` or any `pact dev` contract redeploy:

```ts
const read = useLocalRead<readonly Todo[]>(
  () => (address !== null ? todos.getTodos(address) : null),
  [address],
  { enabled: isConnected && address !== null, keepPreviousData: true },
);
```

2. **`useSendTransaction`** scopes capabilities, asks the connected wallet to sign, submits via `/send`, polls until mined, and invalidates all read hooks on success:

```ts
const tx = call(address, publicKey).signer(publicKey, [
  coin.cap.GAS(),
  todos.cap.OWNER(address, id),
]);
const outcome = await send(tx);
```

Now add a `setPriority` callback to `src/dapp/useTodos.ts` right after `remove`:

```ts
  const setPriority = useCallback(
    (todo: Todo, priority: 1 | 2 | 3) =>
      runChange(`Set priority of "${todo.title}" to ${priority}`, todo.id, (owner) =>
        todos.setPriority(owner, todo.id, BigInt(priority)),
      ),
    [runChange],
  );
```

And if you want to show the connected user's KDA balance inside a header widget, `useBalance` takes an options object (`{ account }`):

```tsx
const { formatted: balanceText } = useBalance({ account: address ?? undefined });
```

Return `setPriority` from `useTodos`, then wire a compact priority selector inside `src/dapp/AppView.tsx` next to each todo's Rename and Remove buttons:

```tsx
<select
  aria-label={`Priority for ${todo.title}`}
  value={Number(todo.priority)}
  disabled={isPending}
  onChange={(e) => void setPriority(todo, Number(e.target.value) as 1 | 2 | 3)}
  style={{ ...ui.input, width: "auto", padding: "4px 8px", fontSize: 12 }}
>
  <option value={1}>Low</option>
  <option value={2}>Normal</option>
  <option value={3}>High</option>
</select>
```

Save both files. Vite HMR updates the page immediately—create a todo in the browser, change its priority to **High**, approve the `todos.OWNER` signature in the Dev Wallet popup, and watch the confirmed transaction gas and request key appear in **Recent Activity**.

**What just happened?**

- Because Pact `integer` parameters map to TypeScript `bigint` in generated bindings, passing `BigInt(priority)` to `todos.setPriority(owner, todo.id, BigInt(priority))` is checked at compile time by TypeScript.
- When `send(tx)` confirms on Chainweb, `<PactProvider>` increments `chainRevision`, causing `useLocalRead` to re-query `todos.getTodos(address)` automatically so the UI reflects the new on-chain `priority`.

---

## Step 6: Deploy to `testnet06` with `pact key` & `pact deploy`

Never put raw secret keys in `pact.toml`—the manifest parser actively rejects secret fields. Instead, seal a deployer key in your encrypted local keystore (`Argon2id` + `XChaCha20-Poly1305`):

```bash
# 1. Generate and seal an Ed25519 key in the local keystore
pact key new deployer

# 2. Print its public key (for gas-payer and faucet funding)
pact key export deployer
```

Copy the printed 64-character hex public key (call it `<PUBKEY>`). Fund your testnet deployer account on chain 0 via the built-in testnet faucet command:

```bash
pact account fund k:<PUBKEY> 20.0 --chain 0 --network testnet06
```

Now add a `[networks.testnet]` section to `pact.toml`. Notice two critical details:

- `namespace = { principal = "admin" }` derives a tamper-proof `n_<hash>` principal namespace owned by your `admin` keyset and automatically rewrites all references from your home namespace `todos`.
- `deployer = { keystore = "deployer" }` needs **no `public` field**—the keystore stores the public key in cleartext so `--dry-run` works without prompting for a passphrase.

```toml
[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
chains = [0]
namespace = { principal = "admin" }
gas-payer = { account = "k:<PUBKEY>", signer = "deployer" }

[networks.testnet.signers]
deployer = { keystore = "deployer" }
```

Preview the exact deployment plan without sending any transaction or unlocking your keystore:

```bash
pact deploy --network testnet --dry-run
```

Inspect the dry-run output: it probes chain 0 via `/local`, verifies your principal namespace, checks upgrade safety, and preflights gas. When the plan looks right, run the real deployment:

```bash
pact deploy --network testnet
```

Enter your keystore passphrase once when prompted (or run `pact key unlock deployer` beforehand to cache it in your OS keychain). `pact deploy` writes an append-only crash-resumable log to `deployments/testnet/journal.jsonl`, defines your principal namespace and admin keyset, deploys `todos`, and prints the derived `n_...` namespace.

**What just happened?**

- Your contract source (`pact/todos.pact`) stayed completely unchanged between local 10-chain development and `testnet06`.
- `pact deploy` handled topological ordering (namespace → keyset → module), principal namespace rewriting, gas estimation, and journal recording automatically.

---

## Next Steps

- Deepen your Pact 5 knowledge with [Language & Capabilities](/pact-guide/language-and-capabilities) and [Formal Verification](/pact-guide/formal-verification).
- Explore every React hook and Shadow DOM wallet component in the [React SDK Guide](/sdk/react) and [Wallets Guide](/sdk/wallets).
- Continue to the next tutorial: [Build a Marmalade v2 NFT Marketplace](/tutorials/marmalade-nft-marketplace).
