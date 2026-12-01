import {
  type EventMatcherLike,
  type TestFixtures,
  type WorkerSession,
  createTestFixtures,
  defineFixture,
  pactMatchers,
} from "@pact-toolbox/test";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as vitestTest } from "vitest";

import { ensureWorkerSession } from "./session.js";
import type { PactToolboxProvided } from "./types.js";

declare module "vitest" {
  interface ProvidedContext {
    pactToolbox: PactToolboxProvided;
  }

  // eslint-disable-next-line @typescript-eslint/no-unused-vars, @typescript-eslint/no-explicit-any
  interface Assertion<T = any> {
    toSucceed(): void;
    toFail(expected?: string | RegExp): void;
    toEmit(event: string | EventMatcherLike, params?: readonly unknown[]): void;
  }

  interface AsymmetricMatchersContaining {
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

/** Vitest `test` extended with Pact fixtures: `network`, `client`, `accounts`, `time`, `snapshot`. */
export const test = vitestTest.extend<TestFixtures>({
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
  time: async (_ctx, use) => {
    const session = await ensureWorkerSession(false);
    await use(sharedFixtures(session).time);
  },
  snapshot: async (_ctx, use) => {
    const session = await ensureWorkerSession(false);
    await use(sharedFixtures(session).snapshot);
  },
});

export { afterAll, afterEach, beforeAll, beforeEach, defineFixture, describe, expect, pactMatchers, test as it };
