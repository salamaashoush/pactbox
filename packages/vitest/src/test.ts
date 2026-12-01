import {
  type EventMatcherLike,
  type TestFixtures,
  createTestFixtures,
  defineFixture,
  getActiveWorkerSession,
  pactMatchers,
} from "@pact-toolbox/test";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as vitestTest } from "vitest";

import type { PactToolboxProvided } from "./types.js";

declare module "vitest" {
  interface ProvidedContext {
    pactToolbox: PactToolboxProvided;
  }

  interface Assertion<T> {
    toSucceed(): void;
    toFail(expected?: string | RegExp): void;
    toEmit(event: string | EventMatcherLike, params?: readonly unknown[]): void;
    readonly _pactToolboxBrand?: T;
  }

  interface AsymmetricMatchersContaining {
    toSucceed(): void;
    toFail(expected?: string | RegExp): void;
    toEmit(event: string | EventMatcherLike, params?: readonly unknown[]): void;
  }
}

function requireSession() {
  const session = getActiveWorkerSession();
  if (session === undefined) {
    throw new Error(
      "No active @pact-toolbox/vitest worker session. Add pactToolbox() to plugins in vitest.config.ts.",
    );
  }
  return session;
}

/** Vitest `test` extended with Pact fixtures: `network`, `client`, `accounts`, `time`, `snapshot`. */
export const test = vitestTest.extend<TestFixtures>({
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
