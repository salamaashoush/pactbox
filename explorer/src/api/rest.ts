/**
 * REST-only fallback client (`--no-indexer`) speaking directly to Chainweb's
 * Service API (`/info`, `/cut`, `/header`, `/payload/{hash}/outputs`,
 * `/pact/api/v1/local`, and SSE `/header/updates`).
 */

import { pactHashText } from "../lib/blake2b.ts";
import { getApiBase, parseGuardRaw, parseModuleDetail } from "./graphql.ts";
import type {
  AccountDetail,
  BlockDetail,
  BlockNeighbor,
  BlockSummary,
  ChainAccountHolding,
  EventItem,
  ModuleDetail,
  TxSummary,
} from "./types.ts";

export interface RestNodeInfo {
  readonly networkId: string;
  readonly chains: readonly string[];
  readonly cutHeight: number;
  readonly chainHeights: Readonly<Record<string, { readonly hash: string; readonly height: number }>>;
}

interface RawHeaderObject {
  hash: string;
  chainId: number;
  height: number;
  creationTime: number;
  payloadHash: string;
  parent: string;
  adjacents: Record<string, string>;
  nonce: string;
  target: string;
}

function headerTimeIso(micros: number): string {
  const ms = Math.floor(micros / 1000);
  const d = new Date(ms);
  return Number.isNaN(d.getTime()) ? new Date().toISOString() : d.toISOString();
}

function mapRestHeader(h: RawHeaderObject, txCount = 0): BlockSummary {
  const neighbors: BlockNeighbor[] = Object.entries(h.adjacents ?? {}).map(([chainId, hash]) => ({
    chainId,
    hash,
  }));
  return {
    hash: h.hash,
    chainId: Number(h.chainId),
    height: Number(h.height),
    creationTime: headerTimeIso(h.creationTime),
    payloadHash: h.payloadHash,
    totalGasUsedInKda: "0",
    txCount,
    parentHash: h.parent || null,
    neighbors,
  };
}

function decodeBase64UrlUtf8(encoded: string): string {
  const padded = encoded.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((encoded.length + 3) % 4);
  const bin = atob(padded);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return new TextDecoder().decode(bytes);
}

export async function fetchRestNodeInfo(): Promise<RestNodeInfo | null> {
  try {
    const infoRes = await fetch(`${getApiBase()}/info`);
    if (!infoRes.ok) return null;
    const info = (await infoRes.json()) as {
      nodeVersion?: string;
      nodeChains?: string[];
    };
    const networkId = info.nodeVersion ?? "development";
    const chains = [...(info.nodeChains ?? [])].sort((a, b) => Number(a) - Number(b));
    let cutHeight = 0;
    const chainHeights: Record<string, { hash: string; height: number }> = {};
    try {
      const cutRes = await fetch(`${getApiBase()}/chainweb/0.0/${encodeURIComponent(networkId)}/cut`);
      if (cutRes.ok) {
        const cut = (await cutRes.json()) as {
          height?: number;
          hashes?: Record<string, { hash: string; height: number }>;
        };
        if (typeof cut.height === "number") cutHeight = cut.height;
        if (cut.hashes) {
          for (const [cid, entry] of Object.entries(cut.hashes)) {
            chainHeights[cid] = entry;
          }
        }
      }
    } catch {
      // Ignore cut error if node is still booting.
    }
    return { networkId, chains, cutHeight, chainHeights };
  } catch {
    return null;
  }
}

export async function fetchRestRecentBlocks(
  info: RestNodeInfo,
  options?: { readonly chainId?: string | null; readonly height?: number | null; readonly window?: number },
): Promise<BlockSummary[]> {
  const windowSize = options?.window ?? 6;
  const targetChains = options?.chainId ? [options.chainId] : info.chains.slice(0, 20);
  const net = encodeURIComponent(info.networkId);

  const results = await Promise.all(
    targetChains.map(async (cid) => {
      const head = info.chainHeights[cid]?.height ?? 0;
      const maxH = options?.height !== null && options?.height !== undefined ? options.height : head;
      const minH =
        options?.height !== null && options?.height !== undefined
          ? options.height
          : Math.max(0, maxH - windowSize + 1);
      try {
        const res = await fetch(
          `${getApiBase()}/chainweb/0.0/${net}/chain/${encodeURIComponent(cid)}/header?minheight=${minH}&maxheight=${maxH}&limit=${windowSize}`,
          { headers: { accept: "application/json;blockheader-encoding=object" } },
        );
        if (!res.ok) return [] as BlockSummary[];
        const body = (await res.json()) as { items?: RawHeaderObject[] };
        return (body.items ?? []).map((h) => mapRestHeader(h));
      } catch {
        return [] as BlockSummary[];
      }
    }),
  );

  return results
    .flat()
    .sort((a, b) => (b.height !== a.height ? b.height - a.height : a.chainId - b.chainId));
}

export async function fetchRestBlockDetail(
  info: RestNodeInfo,
  hash: string,
  hintChain?: string | null,
): Promise<BlockDetail | null> {
  const net = encodeURIComponent(info.networkId);
  const searchChains = hintChain
    ? [hintChain, ...info.chains.filter((c) => c !== hintChain)]
    : [...info.chains];

  let header: RawHeaderObject | null = null;
  for (const cid of searchChains) {
    try {
      const res = await fetch(
        `${getApiBase()}/chainweb/0.0/${net}/chain/${encodeURIComponent(cid)}/header/${encodeURIComponent(hash)}`,
        { headers: { accept: "application/json;blockheader-encoding=object" } },
      );
      if (res.ok) {
        header = (await res.json()) as RawHeaderObject;
        break;
      }
    } catch {
      // Try next chain.
    }
  }
  if (!header) return null;

  let coinbase = "{}";
  const transactions: TxSummary[] = [];
  const events: EventItem[] = [];

  try {
    const payRes = await fetch(
      `${getApiBase()}/chainweb/0.0/${net}/chain/${header.chainId}/payload/${encodeURIComponent(header.payloadHash)}/outputs`,
    );
    if (payRes.ok) {
      const payload = (await payRes.json()) as {
        coinbase?: string;
        transactions?: [string, string][];
      };
      if (payload.coinbase) {
        try {
          coinbase = decodeBase64UrlUtf8(payload.coinbase);
        } catch {
          coinbase = payload.coinbase;
        }
      }
      for (const pair of payload.transactions ?? []) {
        try {
          const txObj = JSON.parse(decodeBase64UrlUtf8(pair[0])) as {
            hash?: string;
            cmd?: string;
          };
          const outObj = JSON.parse(decodeBase64UrlUtf8(pair[1])) as {
            reqKey?: string;
            gas?: number;
            result?: { status?: string };
            events?: { name: string; module: { namespace?: string | null; name: string }; params: unknown[] }[];
          };
          const parsedCmd = txObj.cmd
            ? (JSON.parse(txObj.cmd) as {
                meta?: { sender?: string; gasLimit?: number; gasPrice?: number; creationTime?: number };
                payload?: { exec?: { code?: string }; cont?: { pactId?: string; step?: number } };
              })
            : {};
          const reqKey = outObj.reqKey ?? txObj.hash ?? "";
          const isCont = Boolean(parsedCmd.payload?.cont);
          const code = isCont
            ? `cont ${parsedCmd.payload?.cont?.pactId ?? ""} (step ${parsedCmd.payload?.cont?.step ?? 0})`
            : (parsedCmd.payload?.exec?.code ?? "").replace(/\s+/g, " ").trim();
          const txEvents = outObj.events ?? [];
          txEvents.forEach((ev, idx) => {
            const modName = ev.module.namespace ? `${ev.module.namespace}.${ev.module.name}` : ev.module.name;
            events.push({
              qualifiedName: `${modName}.${ev.name}`,
              moduleName: modName,
              name: ev.name,
              parameterText: JSON.stringify(ev.params ?? []),
              chainId: header!.chainId,
              height: header!.height,
              requestKey: reqKey,
              orderIndex: idx,
              blockHash: header!.hash,
              creationTime: headerTimeIso(header!.creationTime),
            });
          });
          transactions.push({
            hash: reqKey,
            chainId: header.chainId,
            sender: parsedCmd.meta?.sender ?? "",
            creationTime: headerTimeIso(header.creationTime),
            gasLimit: Number(parsedCmd.meta?.gasLimit ?? 0),
            gasPrice: String(parsedCmd.meta?.gasPrice ?? "0"),
            gas: Number(outObj.gas ?? 0),
            status: outObj.result?.status === "success" ? "success" : "failure",
            codePreview: code.slice(0, 120),
            kind: isCont ? "cont" : "exec",
            blockHash: header.hash,
            blockHeight: header.height,
            eventCount: txEvents.length,
          });
        } catch {
          // Ignore malformed tx tuple.
        }
      }
    }
  } catch {
    // Payload optional if pruned.
  }

  return {
    hash: header.hash,
    chainId: header.chainId,
    height: header.height,
    creationTime: headerTimeIso(header.creationTime),
    payloadHash: header.payloadHash,
    powHash: "",
    difficulty: "0",
    nonce: header.nonce,
    coinbase,
    totalGasUsedInKda: "0",
    parent: header.height > 0 ? { hash: header.parent, height: header.height - 1 } : null,
    neighbors: Object.entries(header.adjacents ?? {}).map(([chainId, h]) => ({ chainId, hash: h })),
    transactions,
    txTotal: transactions.length,
    events,
    eventTotal: events.length,
  };
}

export async function runRestLocal(
  networkId: string,
  chainId: string,
  code: string,
): Promise<{ status: string; result: unknown; error: string | null }> {
  const cmd = JSON.stringify({
    networkId,
    payload: { exec: { data: {}, code } },
    signers: [],
    meta: {
      creationTime: Math.floor(Date.now() / 1000) - 10,
      ttl: 600,
      gasLimit: 150000,
      chainId: String(chainId),
      gasPrice: 1e-8,
      sender: "",
    },
    nonce: `exp-${Date.now()}`,
  });
  const hash = pactHashText(cmd);
  const res = await fetch(
    `${getApiBase()}/chainweb/0.0/${encodeURIComponent(networkId)}/chain/${encodeURIComponent(chainId)}/pact/api/v1/local?preflight=false&signatureVerification=false`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ cmd, hash, sigs: [] }),
    },
  );
  if (!res.ok) {
    return { status: "error", result: null, error: `HTTP ${res.status}` };
  }
  const body = (await res.json()) as {
    result?: { status?: string; data?: unknown; error?: { message?: string } };
  };
  if (body.result?.status === "success") {
    return { status: "success", result: body.result.data, error: null };
  }
  return {
    status: "error",
    result: null,
    error: body.result?.error?.message ?? "Local call failed",
  };
}

export async function fetchRestAccountDetail(
  info: RestNodeInfo,
  accountName: string,
): Promise<AccountDetail | null> {
  const escaped = JSON.stringify(accountName);
  const holdings = await Promise.all(
    info.chains.map(async (cid): Promise<ChainAccountHolding | null> => {
      const res = await runRestLocal(info.networkId, cid, `(coin.details ${escaped})`);
      if (res.status !== "success" || !res.result || typeof res.result !== "object") return null;
      const obj = res.result as { balance?: number | { decimal?: string }; guard?: unknown };
      const bal =
        typeof obj.balance === "number"
          ? obj.balance
          : typeof obj.balance === "object" && obj.balance && "decimal" in obj.balance
            ? Number(obj.balance.decimal ?? 0)
            : Number(obj.balance ?? 0);
      const rawGuard = JSON.stringify(obj.guard ?? {});
      return {
        chainId: cid,
        balance: Number.isFinite(bal) ? bal : 0,
        guard: parseGuardRaw(rawGuard),
      };
    }),
  );
  const found = holdings.filter((h): h is ChainAccountHolding => h !== null);
  if (found.length === 0) return null;
  const total = found.reduce((acc, h) => acc + h.balance, 0);
  return {
    accountName,
    fungibleName: "coin",
    totalBalance: String(total),
    chainAccounts: found,
    transactions: [],
    txTotal: 0,
    transfers: [],
    transferTotal: 0,
  };
}

export async function fetchRestModulesList(networkId: string, chainId: string): Promise<string[]> {
  const res = await runRestLocal(networkId, chainId, "(list-modules)");
  if (res.status !== "success" || !Array.isArray(res.result)) return [];
  return res.result.map(String);
}

export async function fetchRestModuleDetail(
  networkId: string,
  chainId: string,
  moduleName: string,
): Promise<ModuleDetail | null> {
  const res = await runRestLocal(networkId, chainId, `(describe-module ${JSON.stringify(moduleName)})`);
  if (res.status !== "success") return null;
  return parseModuleDetail(chainId, moduleName, res.result);
}

export function subscribeRestHeaderUpdates(
  networkId: string,
  onBlock: (block: BlockSummary) => void,
  onError?: () => void,
): () => void {
  if (typeof EventSource === "undefined") return () => {};
  const url = `${getApiBase()}/chainweb/0.0/${encodeURIComponent(networkId)}/header/updates`;
  const es = new EventSource(url);
  es.addEventListener("BlockHeader", (ev) => {
    try {
      const parsed = JSON.parse((ev as MessageEvent).data as string) as {
        header?: RawHeaderObject;
        txCount?: number;
      };
      if (parsed.header) {
        onBlock(mapRestHeader(parsed.header, Number(parsed.txCount ?? 0)));
      }
    } catch {
      // Ignore malformed SSE event.
    }
  });
  es.onerror = () => {
    onError?.();
  };
  return () => {
    es.close();
  };
}
