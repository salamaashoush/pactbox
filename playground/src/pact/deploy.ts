import type { StatusIconKind } from "@barqjs/arc";

import type { DeployOutcome } from "./protocol.ts";

/** What a step of the plan does, in the order the plan runs them. */
export type StepKind = "namespace" | "keyset" | "fund" | "file" | "transaction";

export const KIND_LABELS: Record<StepKind, string> = {
  namespace: "Namespace",
  keyset: "Keyset",
  fund: "Account funding",
  file: "File",
  transaction: "Transaction",
};

/**
 * The report names a step and not its kind: the plan names the namespace,
 * keyset and funding steps by these words, and a file step by its path.
 */
export function stepKind(step: string, files: ReadonlySet<string>): StepKind {
  if (step === "namespace") return "namespace";
  if (step.startsWith("keyset ")) return "keyset";
  if (step.startsWith("fund ")) return "fund";
  return files.has(step) ? "file" : "transaction";
}

export interface Look {
  label: string;
  kind: StatusIconKind;
}

const DONE: Record<string, string> = {
  install: "Installed",
  upgrade: "Upgraded",
  define: "Defined",
  redefine: "Redefined",
  rotate: "Rotated",
  fund: "Funded",
  run: "Ran",
  resume: "Resumed",
};

export function outcomeLook(outcome: DeployOutcome): Look {
  switch (outcome.status) {
    case "done":
      return {
        label: DONE[outcome.action] ?? outcome.action,
        kind: "success",
      };
    case "skipped":
      return { label: "Skipped", kind: "skipped" };
    case "refused":
      return { label: "Refused", kind: "warning" };
    case "failed":
      return { label: "Failed", kind: "failure" };
    case "waiting":
      return { label: "Waiting for signatures", kind: "info" };
    case "planned":
      return { label: "Planned", kind: "pending" };
    case "deferred":
      return { label: "Deferred", kind: "pending" };
    case "sending":
      return { label: "Sending", kind: "running" };
    case "sent":
      return { label: "In the mempool", kind: "running" };
  }
}

/** A step and what it did on each chain, in plan order. */
export interface StepGroup {
  step: string;
  kind: StepKind;
  outcomes: DeployOutcome[];
}

export function groupSteps(
  outcomes: readonly DeployOutcome[],
  files: ReadonlySet<string>,
): StepGroup[] {
  const groups = new Map<string, StepGroup>();
  for (const outcome of outcomes) {
    let group = groups.get(outcome.step);
    if (group === undefined) {
      group = { step: outcome.step, kind: stepKind(outcome.step, files), outcomes: [] };
      groups.set(outcome.step, group);
    }
    group.outcomes.push(outcome);
  }
  return [...groups.values()];
}

/** A step's outcome across its chains: the worst one, so a refusal on one chain shows. */
export function groupLook(group: StepGroup): Look {
  const rank = (o: DeployOutcome): number =>
    [
      "failed",
      "refused",
      "sending",
      "sent",
      "waiting",
      "done",
      "planned",
      "deferred",
      "skipped",
    ].indexOf(o.status);
  const worst = [...group.outcomes].sort((a, b) => rank(a) - rank(b))[0];
  return worst === undefined ? { label: "", kind: "skipped" } : outcomeLook(worst);
}

export interface Summary {
  planned: number;
  deferred: number;
  sent: number;
  skipped: number;
  refused: number;
  failed: number;
  gas: number;
}

export function summarise(outcomes: readonly DeployOutcome[]): Summary {
  const count = (status: DeployOutcome["status"]): number =>
    outcomes.filter((o) => o.status === status).length;
  return {
    planned: count("planned"),
    deferred: count("deferred"),
    sent: count("done"),
    skipped: count("skipped"),
    refused: count("refused"),
    failed: count("failed"),
    gas: outcomes.reduce((total, o) => total + (o.gas ?? 0), 0),
  };
}

export interface Located {
  path: string;
  /** From 1, as a gutter counts. */
  line: number;
  column: number;
  message: string;
}

/**
 * A message that starts with its place, `token.pact:36:15: ...`, as the
 * planner writes a source error. Pact counts lines and columns from 0.
 */
export function located(text: string, files: ReadonlySet<string>): Located | undefined {
  const match = /^(.+?):(\d+):(\d+): ([\s\S]*)$/.exec(text);
  if (match === null) return undefined;
  const [, path = "", line = "0", column = "0", message = ""] = match;
  if (!files.has(path)) return undefined;
  return { path, line: Number(line) + 1, column: Number(column) + 1, message };
}
