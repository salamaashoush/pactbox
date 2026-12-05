import {
  type EventMatcherLike,
  type GatedFixture,
  type TestFixtures,
  type WorkerSession,
  createTestFixtures,
  defineFixture,
  pactMatchers,
  unavailableFixture,
} from "@pact-toolbox/test";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as rstestTest } from "@rstest/core";

import { ensureWorkerSession } from "./session.js";

declare module "@rstest/core" {
  // Declaration merging needs the runner's own type parameter, `any` default included.
  interface Assertion<T = any> {
    toSucceed(): void;
    toFail(expected?: string | RegExp): void;
    toEmit(event: string | EventMatcherLike, params?: readonly unknown[]): void;
  }
}

const fixturesBySession = new WeakMap<WorkerSession, TestFixtures>();

function sharedFixtures(session: WorkerSession): TestFixtures {
  let fixtures = fixturesBySession.get(session);
  if (fixtures === undefined) {
    fixtures = createTestFixtures(session);
    fixturesBySession.set(session, fixtures);
  }
  return fixtures;
}

/**
 * The session, after skipping the test when its network does not give
 * `fixture`. Rstest's `skip()` takes no note, so the reason is logged.
 */
async function gated(fixture: GatedFixture, skip: () => never): Promise<WorkerSession> {
  const session = await ensureWorkerSession(false);
  const why = unavailableFixture(session.lease.capabilities, session.lease.networkId, fixture);
  if (why !== undefined) {
    console.info(why);
    skip();
  }
  return session;
}

/**
 * Rstest `test` extended with Pact fixtures: `network`, `client`,
 * `accounts`, `time`, `snapshot`. A test that uses `time` or `snapshot` is
 * skipped on a network that does not give them.
 */
export const test = rstestTest.extend<TestFixtures>({
  network: [
    async (_ctx, use) => {
      const session = await ensureWorkerSession(false);
      await use(session.network);
    },
    { scope: "worker" },
  ],
  accounts: [
    async (_ctx, use) => {
      const session = await ensureWorkerSession(false);
      await use(session.accounts);
    },
    { scope: "worker" },
  ],
  client: async (_ctx, use) => {
    const session = await ensureWorkerSession(false);
    await use(sharedFixtures(session).client);
  },
  time: async (ctx, use) => {
    const session = await gated("time", () => ctx.skip());
    await use(sharedFixtures(session).time);
  },
  snapshot: async (ctx, use) => {
    const session = await gated("snapshot", () => ctx.skip());
    await use(sharedFixtures(session).snapshot);
  },
});

export { afterAll, afterEach, beforeAll, beforeEach, defineFixture, describe, expect, pactMatchers, test as it };
