import {
  type EventMatcherLike,
  type TestFixtures,
  createTestFixtures,
  defineFixture,
  getActiveWorkerSession,
  pactMatchers,
} from "@pact-toolbox/test";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as rstestTest } from "@rstest/core";

declare module "@rstest/core" {
  interface Assertion<T> {
    toSucceed(): void;
    toFail(expected?: string | RegExp): void;
    toEmit(event: string | EventMatcherLike, params?: readonly unknown[]): void;
    readonly _pactToolboxBrand?: T;
  }
}

function requireSession() {
  const session = getActiveWorkerSession();
  if (session === undefined) {
    throw new Error(
      "No active @pact-toolbox/rstest worker session. Add `extends: withPactToolbox()` in rstest.config.ts.",
    );
  }
  return session;
}

/** Rstest `test` extended with Pact fixtures: `network`, `client`, `accounts`, `time`, `snapshot`. */
export const test = rstestTest.extend<TestFixtures>({
  network: [
    async (_ctx, use) => {
      await use(requireSession().network);
    },
    { scope: "worker" },
  ],
  accounts: [
    async (_ctx, use) => {
      await use(requireSession().accounts);
    },
    { scope: "worker" },
  ],
  client: async (_ctx, use) => {
    const fixtures = createTestFixtures(requireSession());
    await use(fixtures.client);
  },
  time: async (_ctx, use) => {
    const fixtures = createTestFixtures(requireSession());
    await use(fixtures.time);
  },
  snapshot: async (_ctx, use) => {
    const fixtures = createTestFixtures(requireSession());
    await use(fixtures.snapshot);
  },
});

export { afterAll, afterEach, beforeAll, beforeEach, defineFixture, describe, expect, pactMatchers };
