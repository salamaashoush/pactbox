# `@pactbox/test`

Runner-agnostic test core for Kadena Pact 5 smart contracts and dApps. Provides worker network leases over a `startHost` control server, snapshot/revert state isolation, time travel, block mining, reusable `defineFixture` builders, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`).

Most projects use [`@pactbox/vitest`](../vitest/README.md) or [`@pactbox/rstest`](../rstest/README.md), which wrap this package for their respective test runners. Use `@pactbox/test` directly when building a custom runner or Node `node:test` harness.

## Installation

```bash
npm install -D @pactbox/test @pactbox/node
# or: bun add -D @pactbox/test @pactbox/node
# or: pnpm add -D @pactbox/test @pactbox/node
```

## Quick Start

```ts
import { startHost } from "@pactbox/toolchain";
import { createTestFixtures, createWorkerSession, matchToSucceed } from "@pactbox/test";
import { exec } from "@pactbox/node";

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
- **Runners:** [`@pactbox/vitest`](../vitest/README.md), [`@pactbox/rstest`](../rstest/README.md), [`@pactbox/toolchain`](../toolchain/README.md)
- **License:** `BSD-3-Clause`
