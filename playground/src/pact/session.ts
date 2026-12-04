import { type WorkerSession, workerSession } from "@barqjs/primitives/worker";

import type { Files, SessionApi } from "./protocol.ts";

export type Session = WorkerSession<SessionApi>;

/**
 * The page's side of the session worker. A worker started again after a
 * trap (nesting past the browser's stack, say) is handed the workspace's
 * files; the REPL state starts over.
 */
export function startSession(files: () => Files): Session {
  return workerSession<SessionApi>(
    () => new Worker(new URL("../worker/session.worker.ts", import.meta.url), { type: "module" }),
    {
      replay: async (session) => {
        await session.call("setFiles", [files()]);
      },
    },
  );
}
