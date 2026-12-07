import type { ChainResult, TestLease } from "./protocol.ts";
import type { Session } from "./session.ts";
import { type TransactionData, fromRawSend } from "./transactions.ts";

export interface LocalPactBridge {
  localRaw: (chain: number, body: string, preflight: boolean, skipSigs: boolean) => Promise<ChainResult>;
  sendRaw: (chain: number, body: string) => Promise<ChainResult>;
  spvRaw: (chain: number, body: string) => Promise<string | { error: string }>;
  poll: (chain: number, keys: string[]) => Promise<Record<string, unknown>>;
  /** A network of its own for a preview test worker, apart from the node, on the browser's clock. */
  testLease: (worker: string) => Promise<TestLease | { error: string }>;
  /** A request a test makes to its worker's network. */
  testRequest: (
    worker: string,
    method: string,
    path: string,
    body: string | null,
  ) => Promise<{ status: number; body: string } | { error: string }>;
}

/**
 * The in-browser node as the dApp preview's `/chainweb/` route reaches it,
 * recording sent transactions and notifying persistence hooks, and the
 * networks of their own the preview's tests lease beside it, which neither
 * records nor persists.
 */
export function createLocalPactBridge(
  session: Session,
  opts: {
    readonly networkId?: string;
    readonly onRecord: (tx: TransactionData) => void;
    readonly onSent?: () => void;
  },
): LocalPactBridge {
  return {
    localRaw: (ch, body, preflight, skipSigs) =>
      session.call("localRaw", [ch, body, preflight, skipSigs]),
    sendRaw: async (ch, body) => {
      const res = await session.call("sendRaw", [ch, body]);
      const rawKeys = "requestKeys" in res ? (res as { requestKeys?: unknown }).requestKeys : undefined;
      const keys = Array.isArray(rawKeys)
        ? rawKeys.filter((k): k is string => typeof k === "string")
        : [];
      let polled: Record<string, unknown> | undefined;
      if (keys.length > 0) {
        try {
          polled = await session.call("poll", [ch, keys]);
        } catch {
          // Record send even if poll fails.
        }
      }
      for (const tx of fromRawSend(ch, body, res, polled)) {
        opts.onRecord(opts.networkId ? { ...tx, networkId: opts.networkId } : tx);
      }
      opts.onSent?.();
      return res;
    },
    spvRaw: (ch, body) => session.call("spvRaw", [ch, body]),
    poll: (ch, keys) => session.call("poll", [ch, keys]),
    testLease: (worker) => session.call("testLease", [worker, Date.now()]),
    testRequest: (worker, method, path, body) =>
      session.call("testRequest", [worker, method, path, body, Date.now()]),
  };
}
