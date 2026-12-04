import type { RunEntry } from "@barqjs/arc-workbench";

import { outcomeLook } from "./deploy.ts";
import type { CallAnswer, CallRequest, DeployOutcome, RawInspected } from "./protocol.ts";

/** A command the playground ran: a call through `/local` or `/send`, or a deploy step. */
export interface TransactionData {
  id: string;
  time: number;
  chain: number;
  /** Network scope (`development`, `testnet06`, `mainnet01`, or custom node URL/id). */
  networkId?: string;
  kind: "local" | "send";
  /** The call it was, to fill the call form again; a deploy step has none. */
  request: CallRequest | null;
  /** What ran, as a reader reads it. */
  code: string;
  /** The code sent with `data`, where it differs from `code`. */
  sent: string | null;
  data: Record<string, unknown> | null;
  requestKey: string | null;
  ok: boolean;
  gas: number | null;
  blockHeight: number | null;
  value: string | null;
  /** The value as the engine describes it for an inspector. */
  inspected: RawInspected | null;
  error: string | null;
  events: { name: string; params: string[]; inspected?: RawInspected[] }[];
}

/** A command as a row of the run log, which keeps it with the project. */
export type Transaction = TransactionData & RunEntry;

/** `data` as the run log shows it: its code, chain, gas and request key. */
export function asRun(data: TransactionData, explorer?: (requestKey: string) => string | undefined): Transaction {
  return {
    ...data,
    title: data.code,
    scope: `chain ${String(data.chain)}`,
    status: data.ok ? "passed" : "failed",
    ...(data.gas === null ? {} : { cost: { label: "Gas", value: data.gas.toLocaleString() } }),
    ...(data.requestKey === null
      ? {}
      : {
          reference: {
            label: "Request key",
            value: data.requestKey,
            ...(explorer?.(data.requestKey) === undefined ? {} : { href: explorer(data.requestKey) }),
          },
        }),
  };
}

let counter = 0;
function nextId(): string {
  counter += 1;
  return `${String(Date.now())}-${String(counter)}`;
}

/** A call's answer as a row of the log. */
export function fromCall(request: CallRequest, answer: CallAnswer): TransactionData {
  const kind = request.mode === "send" ? "send" : "local";
  if ("error" in answer) {
    return {
      id: nextId(),
      time: Date.now(),
      chain: request.chain,
      kind,
      request,
      code: `(${request.module}.${request.function} …)`,
      sent: null,
      data: null,
      requestKey: null,
      ok: false,
      gas: null,
      blockHeight: null,
      value: null,
      inspected: null,
      error: answer.error,
      events: [],
    };
  }
  return {
    id: nextId(),
    time: Date.now(),
    chain: request.chain,
    kind,
    request,
    code: answer.call,
    sent: answer.code === answer.call ? null : answer.code,
    data: answer.data,
    requestKey: answer.shown.requestKey,
    ok: answer.shown.error === null,
    gas: answer.shown.gas,
    blockHeight: kind === "send" ? answer.shown.blockHeight : null,
    value: answer.shown.value,
    inspected: answer.shown.inspected,
    error: answer.shown.error,
    events: answer.shown.events,
  };
}

/** A deploy step that sent a command, as a row of the log. */
export function fromDeploy(outcome: DeployOutcome): TransactionData | undefined {
  if (outcome["request-key"] === null) return undefined;
  const ok = outcome.status === "done";
  return {
    id: nextId(),
    time: Date.now(),
    chain: outcome.chain,
    kind: "send",
    request: null,
    code: `${outcome.step}: ${outcomeLook(outcome).label}`,
    sent: null,
    data: null,
    requestKey: outcome["request-key"],
    ok,
    gas: outcome.gas,
    blockHeight: null,
    value: ok ? outcome.detail : null,
    inspected: null,
    error: ok ? null : outcome.detail,
    events: [],
  };
}

/**
 * Decodes a raw Chainweb `/send` batch (such as a dApp transaction submitted
 * through the live preview bridge) plus its polled outcomes into `Transaction`
 * rows for the Transactions panel.
 */
export function fromRawSend(
  chain: number,
  body: string,
  sendResult: Record<string, unknown>,
  pollResult?: Record<string, unknown>,
): TransactionData[] {
  const keys = Array.isArray(sendResult.requestKeys)
    ? (sendResult.requestKeys as unknown[]).filter((k): k is string => typeof k === "string")
    : [];
  let cmds: { cmd?: string; hash?: string }[] = [];
  try {
    const parsed = JSON.parse(body) as { cmds?: { cmd?: string; hash?: string }[] };
    if (Array.isArray(parsed.cmds)) cmds = parsed.cmds;
  } catch {
    // Keep empty cmds if body wasn't valid JSON.
  }

  const count = Math.max(keys.length, cmds.length);
  const out: TransactionData[] = [];
  for (let i = 0; i < count; i++) {
    const reqKey = keys[i] ?? cmds[i]?.hash ?? null;
    let code = "(dApp transaction)";
    let data: Record<string, unknown> | null = null;
    try {
      const payload = JSON.parse(cmds[i]?.cmd ?? "{}") as {
        payload?: { exec?: { code?: string; data?: Record<string, unknown> } };
      };
      if (typeof payload.payload?.exec?.code === "string") {
        code = payload.payload.exec.code;
      }
      if (payload.payload?.exec?.data && typeof payload.payload.exec.data === "object") {
        data = payload.payload.exec.data;
      }
    } catch {
      // Fall back to generic label.
    }

    const entry = reqKey && pollResult ? (pollResult[reqKey] as Record<string, unknown> | undefined) : undefined;
    const resObj = entry?.result as
      | { status?: string; data?: unknown; error?: { message?: string } }
      | undefined;
    const ok = resObj ? resObj.status === "success" : !("error" in sendResult);
    const gas = typeof entry?.gas === "number" ? entry.gas : null;
    const meta = entry?.metaData as { blockHeight?: number } | null | undefined;
    const blockHeight = typeof meta?.blockHeight === "number" ? meta.blockHeight : null;
    const value =
      ok && resObj?.data !== undefined
        ? typeof resObj.data === "string"
          ? resObj.data
          : JSON.stringify(resObj.data)
        : null;
    const error = !ok
      ? (resObj?.error?.message ??
        (typeof sendResult.error === "string" ? sendResult.error : "Transaction failed"))
      : null;
    const rawEvents = Array.isArray(entry?.events)
      ? (entry.events as { name?: string; module?: { name?: string; namespace?: string | null }; params?: unknown[] }[])
      : [];
    const events = rawEvents.map((ev) => {
      const modPrefix = ev.module?.name
        ? `${ev.module.namespace ? `${ev.module.namespace}.` : ""}${ev.module.name}.`
        : "";
      return {
        name: `${modPrefix}${ev.name ?? "event"}`,
        params: (ev.params ?? []).map((p) => (typeof p === "string" ? p : JSON.stringify(p))),
      };
    });

    out.push({
      id: nextId(),
      time: Date.now(),
      chain,
      kind: "send",
      request: null,
      code,
      sent: null,
      data,
      requestKey: reqKey,
      ok,
      gas,
      blockHeight,
      value,
      inspected: null,
      error,
      events,
    });
  }
  return out;
}
