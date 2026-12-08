/**
 * PactBox devnet control client (`/dev/info`, `/dev/events` SSE,
 * `/make-blocks`, `/dev/time`, `/dev/snapshot`, `/dev/revert`).
 */

import { getApiBase } from "./graphql.ts";
import type { DevNodeInfo } from "./types.ts";

export interface DevStreamEvent {
  readonly kind: "deployed" | "failed" | "reverted";
  readonly revision?: number;
  readonly modules?: readonly string[];
  readonly message?: string;
  readonly id?: number;
}

export async function probeDevInfo(): Promise<DevNodeInfo | null> {
  try {
    const res = await fetch(`${getApiBase()}/dev/info`);
    if (!res.ok) return null;
    const data = (await res.json()) as Partial<DevNodeInfo>;
    if (!data.networkId) return null;
    return {
      instanceId: data.instanceId ?? "",
      networkId: data.networkId,
      chains: Array.isArray(data.chains) ? data.chains.map(Number) : [],
      mining: data.mining ?? "on-demand",
      indexer: Boolean(data.indexer),
      ready: Boolean(data.ready),
    };
  } catch {
    return null;
  }
}

export async function mineDevBlocks(count = 1, chainId = "0"): Promise<void> {
  const res = await fetch(`${getApiBase()}/make-blocks`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ [chainId]: count }),
  });
  if (!res.ok) {
    throw new Error(`Mine failed (HTTP ${res.status})`);
  }
}

export async function advanceDevTime(seconds: number): Promise<number> {
  const res = await fetch(`${getApiBase()}/dev/time`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ advance: seconds }),
  });
  if (!res.ok) {
    const txt = await res.text();
    throw new Error(txt || `Time advance failed (HTTP ${res.status})`);
  }
  const body = (await res.json()) as { time?: number };
  return Number(body.time ?? 0);
}

export async function takeDevSnapshot(): Promise<number> {
  const res = await fetch(`${getApiBase()}/dev/snapshot`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: "{}",
  });
  if (!res.ok) {
    const txt = await res.text();
    throw new Error(txt || `Snapshot failed (HTTP ${res.status})`);
  }
  const body = (await res.json()) as { id?: number };
  if (typeof body.id !== "number") throw new Error("Missing snapshot id");
  return body.id;
}

export async function revertDevSnapshot(id: number): Promise<void> {
  const res = await fetch(`${getApiBase()}/dev/revert`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ id }),
  });
  if (!res.ok) {
    const txt = await res.text();
    throw new Error(txt || `Revert failed (HTTP ${res.status})`);
  }
}

export function subscribeDevEvents(onEvent: (ev: DevStreamEvent) => void): () => void {
  if (typeof EventSource === "undefined") return () => {};
  const es = new EventSource(`${getApiBase()}/dev/events`);

  es.addEventListener("deployed", (e) => {
    try {
      const payload = JSON.parse((e as MessageEvent).data as string) as {
        revision?: number;
        modules?: string[];
      };
      onEvent({ kind: "deployed", revision: payload.revision, modules: payload.modules ?? [] });
    } catch {
      onEvent({ kind: "deployed" });
    }
  });

  es.addEventListener("failed", (e) => {
    try {
      const payload = JSON.parse((e as MessageEvent).data as string) as { message?: string };
      onEvent({ kind: "failed", message: payload.message ?? "Deploy failed" });
    } catch {
      onEvent({ kind: "failed", message: "Deploy failed" });
    }
  });

  es.addEventListener("reverted", (e) => {
    try {
      const payload = JSON.parse((e as MessageEvent).data as string) as { id?: number };
      onEvent({ kind: "reverted", id: payload.id });
    } catch {
      onEvent({ kind: "reverted" });
    }
  });

  return () => es.close();
}
