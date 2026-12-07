---
title: 60-Second Quickstart
description: Go from zero to a running, tested, type-safe Pact 5 smart contract and React dApp on a local Chainweb devnet in under a minute.
---

# 60-Second Quickstart

In this walkthrough you will scaffold a full-stack Pact 5 todo application, run both its native `.repl` and Vitest integration suites, launch a live local Chainweb network with automatic TypeScript codegen and hot reload, interact with your contract from React, and prepare a real testnet deployment.

## 1. Scaffold a Full-Stack Project

Create a new app project using the `todo` starter template (either with `pact new` or `npx create-pact-toolbox-app`):

```bash
pact new my-todo --app --template todo --yes
cd my-todo
```

:::tip Interactive Prompts vs. Flags
If you omit `--yes` in an interactive terminal, `pact new` guides you through choosing a starter template, project kind (`Contracts only` or `Contracts + App`), framework (`React`, `Next.js`, `Vanilla TypeScript`), bundler (`Vite` or `Rsbuild`), JS test runner (`Vitest`, `Rstest`, `None`), and package manager (`npm`, `pnpm`, `yarn`, `bun`).
:::

`pact new` automatically generates your initial TypeScript bindings in `src/pact/`, initializes Git, and installs npm dependencies. Here is the project layout it creates:

```text
my-todo/
├── pact.toml                  # Project manifest: contracts, networks, keysets, codegen, tests
├── pact/
│   ├── my-todo.pact           # Pact 5 smart contract module
│   └── my-todo.repl           # Native REPL unit tests
├── src/
│   ├── pact/                  # Generated TypeScript bindings (my-todo.ts, coin.ts, index.ts)
│   ├── App.tsx                # PactProvider + wallet adapters + live network binding
│   ├── main.tsx               # React entry point
│   └── dapp/
│       ├── AppView.tsx        # Todo dApp UI
│       ├── useTodos.ts        # React hook calling generated typed bindings
│       └── ui.tsx             # Shared UI primitives
├── tests/
│   └── my-todo.test.ts        # Vitest integration suite against an isolated Chainweb fork
├── vite.config.ts             # Vite + pactToolbox() plugin
├── vitest.config.ts           # Vitest + pactToolbox() test plugin
└── package.json
```

## 2. Inspect `pact.toml` and Your Contract

Open `pact.toml`. One declarative manifest configures your contracts, local Chainweb topology, funded development accounts, TypeScript codegen, and test runner:

```toml
[project]
name = "my-todo"
namespace = "my-todo"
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
namespace = "my-todo"

[networks.local.signers]
deployer = { dev = "alice" }
```

Now look at `pact/my-todo.pact`. Every write is scoped by an explicit `OWNER` capability that enforces the todo's stored guard, and every state transition emits an `@event`:

```pact
(namespace "my-todo")

(module my-todo GOVERNANCE
  @doc "Todo lists, one per account. A todo belongs to the account that created it, and only that account's guard can change it."

  (defcap GOVERNANCE ()
    (enforce-keyset "my-todo.admin"))

  (defschema todo
    id:string
    owner:string
    guard:guard
    title:string
    completed:bool
    removed:bool)

  (deftable todos:{todo})

  (defcap OWNER:bool (owner:string id:string)
    (enforce-guard (at 'guard (read todos (todo-key owner id)))))

  (defcap TODO_CREATED:bool (owner:string id:string title:string)
    @event
    true)

  (defun create-todo:string (owner:string id:string title:string guard:guard)
    (enforce (validate-principal guard owner) "The owner must be the guard's principal")
    ;; ... length and duplicate checks ...
    (insert todos (todo-key owner id)
      { 'id: id, 'owner: owner, 'guard: guard, 'title: title, 'completed: false, 'removed: false })
    (with-capability (OWNER owner id)
      (emit-event (TODO_CREATED owner id title)))
    id)

  (defun get-todos:[object{todo}] (owner:string)
    (select todos
      (and?
        (where 'owner (= owner))
        (where 'removed (= false)))))
)
```

Notice the bottom of `pact/my-todo.pact`:

```pact
(if (read-msg "upgrade")
  "Upgraded my-todo"
  (create-table todos))
```

On initial install `pact deploy` passes `"upgrade": false` so the table is created; on subsequent edits and upgrades it passes `"upgrade": true` so existing rows survive intact.

## 3. Type-Check and Run All Tests

Run the static checker and both test suites (`.repl` unit tests and Vitest integration tests):

```bash
# Static syntax + sound type check (no execution)
pact check

# Run both pact/*.repl and tests/*.test.ts
pact test
```

You can also target each suite independently or ask for a gas breakdown and LCOV coverage:

```bash
# Native .repl tests only, with per-test gas report and coverage/lcov.info
pact test --repl --gas-report --coverage

# Vitest integration tests only
pact test --js
```

## 4. Launch the Live Dev Environment

Start the app dev server:

```bash
npm run dev
# (or pnpm dev / bun run dev)
```

Behind the scenes, `@pact-toolbox/unplugin/vite` (`pactToolbox()` in `vite.config.ts`) orchestrates the entire local stack automatically:

```mermaid
flowchart LR
  Edit["Edit pact/my-todo.pact"] --> Dev["pact dev (managed by Vite plugin)"]
  Dev --> Chain["10-chain local Chainweb<br/>development genesis + alice & bob"]
  Dev --> Deploy["Auto-redeploy & upgrade"]
  Deploy --> Codegen["Regenerate src/pact/*.ts"]
  Codegen --> HMR["Vite HMR + virtual:pact-toolbox/network"]
  HMR --> Browser["Browser App + Floating Dev Wallet"]
```

You can also run `pact dev` standalone in a terminal if you are working on contracts only:

```bash
pact dev --indexer --logs
```

When `pact dev` starts, it:
- boots an in-process Chainweb network (`petersen` = 10 chains) with `coin`, `ns`, `sender00`–`sender09`, and your funded `alice` and `bob` dev accounts,
- writes live endpoints and dev keys to `.pact/dev.json`,
- deploys your namespace, admin keyset, and module,
- serves a built-in block explorer at `http://127.0.0.1:<port>/explorer` (and GraphQL at `/graphql` when `--indexer` or `indexer = true` is set), and
- watches your files, redeploying and regenerating `src/pact/` on every save.

## 5. Call the Generated TypeScript Module in React

Open `src/dapp/useTodos.ts` to see how clean frontend integration is with the bindings `pact codegen` produced from `pact/my-todo.pact`:

```ts
import { useAccount, useLocalRead, useSendTransaction } from "@pact-toolbox/react";
import { keyset } from "@pact-toolbox/wasm";
import { coin, myTodo } from "../pact/index.js";

// 1. Reactive read via /local (automatically refreshes on contract redeploy)
const read = useLocalRead(
  () => (address !== null ? myTodo.getTodos(address) : null),
  [address],
  { enabled: isConnected && address !== null },
);

// 2. Scoped transaction signed by the connected wallet (Dev Wallet in local dev)
const tx = myTodo
  .createTodo(address, id, title, keyset([publicKey]))
  .signer(publicKey, [
    coin.cap.GAS(),
    myTodo.cap.OWNER(address, id),
  ]);

const outcome = await send(tx);
```

Every function name (`createTodo`, `toggleTodo`, `getTodos`), capability (`myTodo.cap.OWNER`), event matcher (`myTodo.event.TODO_CREATED`), constant (`myTodo.constants.MAX_TITLE_LENGTH`), and schema type (`Todo`) is derived directly from your Pact module's `ModuleInterface`. If you rename a parameter in `pact/my-todo.pact` and save, `pact dev` re-runs codegen and TypeScript immediately highlights any mismatched call site.

## 6. Deploy to a Testnet

When you are ready to deploy beyond your local network:

1. **Create or import a deployer key** into the encrypted keystore (stored outside your repo):
   ```bash
   pact key new deployer
   pact key export deployer
   ```
2. **Fund your deployer account** on `testnet06`:
   ```bash
   pact account fund k:<your-public-key> 20.0 --chain 0 --network testnet06
   ```
3. **Uncomment the `[networks.testnet]` block** in `pact.toml` and point `deployer` at your keystore key (`{ keystore = "deployer" }` — a keystore entry carries its own public key) or environment variable (`{ env = "DEPLOYER_SECRET_KEY", public = "<public key>" }`).
4. **Preview with `--dry-run`, then deploy**:
   ```bash
   pact deploy --network testnet --dry-run
   pact deploy --network testnet
   ```

`pact deploy` probes every target chain, skips steps already deployed with matching hashes, runs preflight checks before sending, and records an auditable deployment journal in `deployments/testnet/`.

## Where to Go Next

- Explore all 7 starter architectures in [7 Full-Stack Starters](/getting-started/templates).
- Deepen your Pact 5 mental model in [Language, Capabilities & Post-Quantum](/pact-guide/language-and-capabilities).
- Learn deployment journals, breaking-change guards, and offline multisig signing in [Deployment, Keystore & Journals](/pact-guide/deployment).
