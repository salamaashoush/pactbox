# `@pact-toolbox/test`

Runner-agnostic test core for Kadena Pact 5 smart contracts and dApps. Provides worker network leases over a `startHost` control server, snapshot/revert state isolation, time travel, block mining, reusable `defineFixture` builders, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`).

Most projects use [`@pact-toolbox/vitest`](../vitest/README.md) or [`@pact-toolbox/rstest`](../rstest/README.md), which wrap this package for their respective test runners. Use `@pact-toolbox/test` directly when building a custom runner or Node `node:test` harness.

## Installation

```bash
npm install -D @pact-toolbox/test @pact-toolbox/node
# or: bun add -D @pact-toolbox/test @pact-toolbox/node
# or: pnpm add -D @pact-toolbox/test @pact-toolbox/node
```

## Quick Start

```ts
import { startHost } from "@pact-toolbox/toolchain";
import { createTestFixtures, createWorkerSession, matchToSucceed } from "@pact-toolbox/test";
import { exec } from "@pact-toolbox/node";

const host = await startHost({ root: process.cwd() });
const session = await createWorkerSession(host.handle, "worker-1");
const { client, network, accounts, snapshot, time } = createTestFixtures(session);

const snap = await snapshot.take();
try {
  await time.advance(3600);
  const cmd = exec(`(coin.get-balance "${accounts.sender00.account}")`)
    .meta({ chainId: "0", sender: accounts.sender00.account })
    .build(network);
  const res = await client.local(cmd);
  const outcome = matchToSucceed(res);
  if (!outcome.pass) throw new Error(outcome.message());
} finally {
  await snapshot.revert(snap);
  await host.close();
}
```

## Key Exports

| Category | Exports |
|---|---|
| **Worker Session & Fixtures** | `createWorkerSession`, `createTestFixtures`, `defineFixture`, `resolveTestRuntime`, `unavailableFixture` |
| **Active Worker Context** | `getActiveWorkerSession`, `setActiveWorkerSession`, `getActiveNetwork`, `subscribeWorkerSession` |
| **Control Protocol** | `leaseWorker`, `takeSnapshot`, `revertSnapshot`, `releaseSnapshot`, `advanceTime`, `setTime`, `mineBlocks` |
| **Assertion Matchers** | `pactMatchers`, `matchToSucceed`, `matchToFail`, `matchToEmit` |
| **Virtual Modules** | `VIRTUAL_NETWORK_ID`, `VIRTUAL_DEV_WALLET_ID`, `renderTestVirtualNetwork`, `renderTestVirtualDevWallet` |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/testing-sdk.md`](../../site/docs/sdk/testing-sdk.md)
- **Runners:** [`@pact-toolbox/vitest`](../vitest/README.md), [`@pact-toolbox/rstest`](../rstest/README.md), [`@pact-toolbox/toolchain`](../toolchain/README.md)
- **License:** `BSD-3-Clause`
