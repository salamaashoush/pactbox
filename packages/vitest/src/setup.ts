import { pactMatchers } from "@pact-toolbox/test";
import { beforeAll, beforeEach, expect, inject } from "vitest";

import { ensureWorkerSession } from "./session.js";
import type { PactToolboxProvided } from "./types.js";

expect.extend(pactMatchers as Record<string, (...args: unknown[]) => { pass: boolean; message: () => string }>);

const provided = inject("pactToolbox") as PactToolboxProvided | undefined;

if (provided?.redeployError !== undefined) {
  const why = provided.redeployError;
  beforeAll(() => {
    throw new Error(`the contracts did not redeploy: ${why}`);
  });
} else if (provided !== undefined) {
  let firstFile = true;

  beforeAll(async () => {
    const reset = !firstFile;
    firstFile = false;
    await ensureWorkerSession(reset);
  });

  if (provided.isolation === "test" && !provided.handle.capabilities.snapshot) {
    beforeEach(async () => {
      await (await ensureWorkerSession(false)).renewAccounts();
    });
  }

  if (provided.isolation === "test" && provided.handle.capabilities.snapshot) {
    beforeEach(async ({ task }) => {
      if (task.concurrent) {
        throw new Error(
          `test.concurrent is not allowed with isolation: "test" (test "${task.name}"); set isolation: "file" or "none" in pactToolbox() to run tests concurrently against one worker network.`,
        );
      }
      const session = await ensureWorkerSession(false);
      const snapId = await session.takeSnapshot();
      return async () => {
        try {
          await session.revertSnapshot(snapId);
        } finally {
          await session.releaseSnapshot(snapId).catch(() => {});
        }
      };
    });
  }
}
