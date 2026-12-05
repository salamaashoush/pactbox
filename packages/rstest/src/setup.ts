import { pactMatchers } from "@pact-toolbox/test";
import { beforeAll, beforeEach, expect } from "@rstest/core";

import { ensureWorkerSession, readProvidedHostEnv } from "./session.js";

expect.extend(pactMatchers as Record<string, (...args: unknown[]) => { pass: boolean; message: () => string }>);

const provided = readProvidedHostEnv();

if (provided !== undefined) {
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
      if (task?.concurrent) {
        throw new Error(
          `test.concurrent is not allowed with isolation: "test" (test "${task.name ?? "<unnamed>"}"); set isolation: "file" or "none" in withPactToolbox() to share one worker network concurrently.`,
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
