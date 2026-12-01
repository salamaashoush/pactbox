import { createWorkerSession, getActiveWorkerSession, pactMatchers } from "@pact-toolbox/test";
import { beforeAll, beforeEach, expect, inject } from "vitest";

import type { PactToolboxProvided } from "./types.js";

expect.extend(pactMatchers as Record<string, (...args: unknown[]) => { pass: boolean; message: () => string }>);

const provided = inject("pactToolbox") as PactToolboxProvided | undefined;

if (provided !== undefined) {
  const workerId = process.env.VITEST_POOL_ID ?? process.env.VITEST_WORKER_ID ?? "1";

  beforeAll(async () => {
    await createWorkerSession(provided.handle, workerId, {
      homeNamespace: provided.homeNamespace,
    });
  });

  if (provided.isolation === "test") {
    beforeEach(async (ctx) => {
      if (ctx.task.concurrent) {
        throw new Error(
          `test.concurrent is not allowed with isolation: "test" (test "${ctx.task.name}"); set isolation: "file" or "none" in pactToolbox() to run tests concurrently against one worker network.`,
        );
      }
      const session = getActiveWorkerSession();
      if (session === undefined) return;
      const snapId = await session.takeSnapshot();
      return async () => {
        await session.revertSnapshot(snapId);
      };
    });
  }
}
