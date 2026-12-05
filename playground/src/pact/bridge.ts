import type { ChainResult } from "./protocol.ts";
import type { Session } from "./session.ts";
import { type TransactionData, fromRawSend } from "./transactions.ts";

export interface LocalPactBridge {
  localRaw: (chain: number, body: string, preflight: boolean, skipSigs: boolean) => Promise<ChainResult>;
  sendRaw: (chain: number, body: string) => Promise<ChainResult>;
  poll: (chain: number, keys: string[]) => Promise<Record<string, unknown>>;
}

/**
 * Shared local-worker Chainweb bridge used by both the dApp preview's `/chainweb/` route
 * and the in-browser TypeScript test runner. Records sent transactions and
 * notifies persistence hooks cleanly without duplicating raw `/send` + `/poll` logic.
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
    poll: (ch, keys) => session.call("poll", [ch, keys]),
  };
}
