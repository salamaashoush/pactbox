import { outcomeLook } from "./deploy.ts";
import type { CallAnswer, CallRequest, DeployOutcome, RawInspected } from "./protocol.ts";

/** A command the playground ran: a call through `/local` or `/send`, or a deploy step. */
export interface Transaction {
  id: string;
  time: number;
  chain: number;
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

const KEY = "pact-playground-transactions";
/** The log keeps the latest of these. */
const KEPT = 200;

export function loadTransactions(): Transaction[] {
  try {
    const raw = localStorage.getItem(KEY);
    return raw === null ? [] : (JSON.parse(raw) as Transaction[]);
  } catch {
    return [];
  }
}

export function saveTransactions(log: readonly Transaction[]): void {
  localStorage.setItem(KEY, JSON.stringify(log.slice(-KEPT)));
}

let counter = 0;
function nextId(): string {
  counter += 1;
  return `${String(Date.now())}-${String(counter)}`;
}

/** A call's answer as a row of the log. */
export function fromCall(request: CallRequest, answer: CallAnswer): Transaction {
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
  const meta = answer.result.metaData as { blockHeight?: number } | null | undefined;
  return {
    id: nextId(),
    time: Date.now(),
    chain: request.chain,
    kind,
    request,
    code: answer.call,
    sent: answer.code === answer.call ? null : answer.code,
    data: answer.data,
    requestKey: typeof answer.result.reqKey === "string" ? answer.result.reqKey : null,
    ok: answer.shown.error === null,
    gas: answer.shown.gas,
    blockHeight: kind === "send" ? (meta?.blockHeight ?? null) : null,
    value: answer.shown.value,
    inspected: answer.shown.inspected,
    error: answer.shown.error,
    events: answer.shown.events,
  };
}

/** A deploy step that sent a command, as a row of the log. */
export function fromDeploy(outcome: DeployOutcome): Transaction | undefined {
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
