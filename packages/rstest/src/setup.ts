import { createWorkerSession, getActiveWorkerSession, pactMatchers } from "@pact-toolbox/test";
import { beforeAll, beforeEach, expect } from "@rstest/core";

import { HOST_ENV, type PactToolboxHostEnv } from "./types.js";

expect.extend(pactMatchers as Record<string, (...args: unknown[]) => { pass: boolean; message: () => string }>);

const raw = process.env[HOST_ENV];
const provided = raw ? (JSON.parse(raw) as PactToolboxHostEnv) : undefined;

if (provided !== undefined) {
  const workerId = process.env.RSTEST_WORKER_ID ?? "1";

  beforeAll(async () => {
    await createWorkerSession(provided.handle, workerId, {
      homeNamespace: provided.homeNamespace,
    });
  });

  if (provided.isolation === "test") {
    beforeEach(async (ctx) => {
      if (ctx?.task?.concurrent) {
        throw new Error(
          `test.concurrent is not allowed with isolation: "test" (test "${ctx.task.name ?? "<unnamed>"}"); set isolation: "file" or "none" in withPactToolbox() to share one worker network concurrently.`,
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
