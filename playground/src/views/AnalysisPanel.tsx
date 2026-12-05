import { Code, CopyButton, type DescriptionItem, EmptyState, type SourceLocation } from "@barqjs/arc";
import {
  FindingDetail,
  type OpenFocus,
  type ResultGrouping,
  type ResultItem,
  type ResultStatusLook,
  ResultTree,
  type ResultTreeControls,
} from "@barqjs/arc-workbench";
import { type Child, createMemo } from "@barqjs/core";
import { CircleSlash } from "@barqjs/lucide/icons/circle-slash";
import { Cpu } from "@barqjs/lucide/icons/cpu";
import { Database } from "@barqjs/lucide/icons/database";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Flame } from "@barqjs/lucide/icons/flame";
import { Shield } from "@barqjs/lucide/icons/shield";
import { ShieldAlert } from "@barqjs/lucide/icons/shield-alert";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import { ShieldQuestion } from "@barqjs/lucide/icons/shield-question";
import { ShieldX } from "@barqjs/lucide/icons/shield-x";

import {
  type GasReport,
  type PactAnalysis,
  type Verification,
  type VerifyCheck,
  checkLocation,
  gasText,
} from "../pact/analysis.ts";
import { type CompileTarget, TARGET_INFO } from "../pact/target.ts";
import { uriOf } from "../pact/workspace.ts";
import type { CircuitInfo, IntrinsicUsage, TableAdtInfo } from "../pact/zk-client.ts";

/** What `pact.verify` concludes, in the verifier's words, never a severity's. */
const VERDICTS: Readonly<Record<string, string>> = {
  verified: "proved",
  falsified: "falsified",
  unknown: "unknown",
  unsupported: "unsupported",
  vacuous: "vacuous",
  "invalid-property": "invalid",
};

const STATUSES: Readonly<Record<string, ResultStatusLook>> = {
  invalid: { label: "Invalid property", tone: "danger", icon: ShieldX },
  vacuous: { label: "Vacuous", tone: "warning", icon: ShieldAlert },
  unsupported: { label: "Unsupported", tone: "neutral", icon: ShieldQuestion },
  "not-run": { label: "Not run", tone: "neutral", icon: CircleSlash },
};

/** The target checker's codes as what they mean. */
const DIAGNOSTIC_TITLES: Readonly<Record<string, string>> = {
  "zk-taint-leak": "Private value reaches a public output",
  "target-incompatible": "Not supported by the target",
  "zk-unbounded": "Unbounded work in a circuit",
  "zk-unsupported-builtin": "Builtin the target cannot compile",
  "zk-meta-syntax": "Malformed @model directive",
};

const GROUPS = {
  diagnostics: { label: "Target diagnostics", icon: Shield },
  circuits: { label: "Circuits", icon: Cpu },
  verification: { label: "Verification", icon: ShieldCheck },
  storage: { label: "Storage", icon: Database },
  gas: { label: "Gas", icon: Flame },
} as const;

type Group = keyof typeof GROUPS;

/** What a row is about, for its detail. */
type Subject =
  | { kind: "group"; group: Group }
  | { kind: "diagnostic"; code: string | undefined; severity: string; message: string; location: SourceLocation }
  | { kind: "circuit"; circuit: CircuitInfo; path: string }
  | { kind: "check"; check: VerifyCheck; module: string; path: string }
  | { kind: "unverified"; verification: Verification & { error: string } }
  | { kind: "table"; table: TableAdtInfo; path: string }
  | { kind: "intrinsic"; intrinsic: IntrinsicUsage; path: string }
  | { kind: "form"; form: GasReport["forms"][number]; report: GasReport; text: string };

export interface AnalysisPanelProps {
  analysis: PactAnalysis;
  target: CompileTarget;
  file: string | undefined;
  controls: ResultTreeControls;
  read: (path: string) => string | undefined;
  onGo: (location: SourceLocation, how: OpenFocus) => void;
}

function plural(count: number, one: string, many = `${one}s`): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

function at(path: string, line: number): SourceLocation {
  return { uri: uriOf(path), line, column: 1 };
}

function groupOf(item: ResultItem): Group {
  return (item.keys?.group ?? "diagnostics") as Group;
}

/**
 * The Analysis panel: the target's diagnostics, the circuits and storage a
 * ZK target compiles, `pact.verify`'s verdicts and the gas of the last
 * profiled script, as one tree grouped by kind, with the chosen row's
 * detail beside it.
 */
export function AnalysisPanel(props: AnalysisPanelProps) {
  const model = createMemo(() => {
    const subjects = new Map<string, Subject>();
    const items: ResultItem[] = [];
    const add = (item: ResultItem, subject: Subject): void => {
      subjects.set(item.id, subject);
      items.push(item);
    };
    const zk = props.target !== "kadena";

    if (zk) {
      for (const [index, problem] of props.analysis.diagnostics().entries()) {
        add(
          {
            id: `diagnostic:${String(index)}`,
            label: problem.message,
            status: problem.severity,
            ...(problem.code === undefined ? {} : { code: { value: problem.code } }),
            location: problem.location,
            keys: { group: "diagnostics" },
          },
          {
            kind: "diagnostic",
            code: problem.code,
            severity: problem.severity,
            message: problem.message,
            location: problem.location,
          },
        );
      }
    }

    const inspection = props.analysis.inspection();
    if (zk && inspection !== undefined) {
      for (const circuit of inspection.circuits) {
        add(
          {
            id: `circuit:${circuit.name}`,
            label: circuit.name,
            icon: Cpu,
            description: [
              circuit.explicitZk ? "@model [(zk)]" : "uses zk.*",
              circuit.fieldBits === undefined ? undefined : `field bits ${circuit.fieldBits}`,
              circuit.circuitBound === undefined ? undefined : `bound ${circuit.circuitBound}`,
            ]
              .filter((part) => part !== undefined)
              .join(" · "),
            location: at(inspection.path, circuit.line),
            keys: { group: "circuits" },
          },
          { kind: "circuit", circuit, path: inspection.path },
        );
      }
      for (const table of inspection.tables) {
        add(
          {
            id: `table:${table.name}`,
            label: table.name,
            icon: Database,
            description: `${table.adt} · ${table.privacy}`,
            location: at(inspection.path, table.line),
            keys: { group: "storage" },
          },
          { kind: "table", table, path: inspection.path },
        );
      }
      for (const intrinsic of inspection.intrinsics) {
        add(
          {
            id: `intrinsic:${intrinsic.name}`,
            label: intrinsic.name,
            icon: Cpu,
            description: plural(intrinsic.count, "use"),
            ...(intrinsic.lines[0] === undefined ? {} : { location: at(inspection.path, intrinsic.lines[0]) }),
            keys: { group: "storage" },
          },
          { kind: "intrinsic", intrinsic, path: inspection.path },
        );
      }
    }

    for (const verified of props.analysis.verification()) {
      if ("error" in verified) {
        add(
          {
            id: `unverified:${verified.module}`,
            label: verified.module,
            description: verified.error,
            status: "not-run",
            location: at(verified.path, 1),
            keys: { group: "verification" },
          },
          { kind: "unverified", verification: verified },
        );
        continue;
      }
      if (verified.checks.length === 0) {
        add(
          {
            id: `unchecked:${verified.module}`,
            label: `No @model properties in ${verified.module}`,
            location: at(verified.path, 1),
            keys: { group: "verification" },
          },
          { kind: "group", group: "verification" },
        );
      }
      for (const [index, check] of verified.checks.entries()) {
        const location = checkLocation(verified.path, check);
        add(
          {
            id: `check:${verified.module}:${String(index)}`,
            label: `${check.function} ${check.kind}`,
            description: verified.module,
            status: VERDICTS[check.verdict] ?? check.verdict,
            ...(location === undefined ? {} : { location }),
            keys: { group: "verification" },
          },
          { kind: "check", check, module: verified.module, path: verified.path },
        );
      }
    }

    const gas = props.analysis.gas();
    if (gas !== undefined) {
      const lines = (props.read(gas.path) ?? "").split("\n");
      for (const form of gas.forms.filter((one) => one.gas > 0 || one.milligas > 0)) {
        const text = (lines[form.line] ?? "").trim();
        add(
          {
            id: `form:${String(form.line)}`,
            label: text === "" ? `Line ${String(form.line + 1)}` : text,
            end: gasText(form.gas, form.milligas),
            location: at(gas.path, form.line + 1),
            keys: { group: "gas" },
          },
          { kind: "form", form, report: gas, text },
        );
      }
    }
    for (const group of Object.keys(GROUPS) as Group[]) subjects.set(`group:${group}`, { kind: "group", group });
    return { items, subjects };
  });

  function groupRow(group: Group): ResultItem {
    const held = model().items.filter(
      (item) => groupOf(item) === group && model().subjects.get(item.id)?.kind !== "group",
    ).length;
    const gas = props.analysis.gas();
    const verified = props.analysis.verification();
    const description: Record<Group, string | undefined> = {
      diagnostics: TARGET_INFO[props.target].label,
      circuits: props.file,
      verification: verified.length === 0 ? undefined : verified.map((one) => one.module).join(", "),
      storage: props.file,
      gas:
        gas === undefined ? undefined : `${gas.path} · ${gasText(gas.totalGas, gas.totalMilligas)}`,
    };
    const shown = description[group];
    return {
      id: `group:${group}`,
      label: GROUPS[group].label,
      icon: GROUPS[group].icon,
      ...(held === 0 ? {} : { count: held }),
      ...(shown === undefined ? {} : { description: shown }),
    };
  }

  const groupings: readonly ResultGrouping[] = [
    { id: "kind", label: "Kind", group: (item) => [groupRow(groupOf(item))] },
  ];

  function go(location: SourceLocation | undefined, preserveFocus: boolean): void {
    if (location !== undefined) props.onGo(location, { preserveFocus });
  }

  function detail(item: ResultItem): Child {
    const subject = model().subjects.get(item.id);
    if (subject === undefined) return null;
    const goTo = (label: string, location: SourceLocation | undefined) =>
      location === undefined ? [] : [{ id: "go", label, onAction: () => go(location, false) }];
    switch (subject.kind) {
      case "group":
        return <GroupDetail group={subject.group} target={props.target} analysis={props.analysis} />;
      case "diagnostic":
        return (
          <FindingDetail
            status={subject.severity}
            title={DIAGNOSTIC_TITLES[subject.code ?? ""] ?? "Target diagnostic"}
            {...(subject.code === undefined ? {} : { code: { value: subject.code } })}
            message={subject.message}
            actions={goTo("Go to source", subject.location)}
          />
        );
      case "circuit": {
        const compiled = props.analysis.compiled();
        const facts: DescriptionItem[] = [
          { term: "Declared", details: subject.circuit.explicitZk ? "@model [(zk)]" : "Uses zk.* intrinsics" },
          ...(subject.circuit.fieldBits === undefined ? [] : [{ term: "Field bits", details: subject.circuit.fieldBits }]),
          ...(subject.circuit.circuitBound === undefined ? [] : [{ term: "Bound", details: subject.circuit.circuitBound }]),
          ...(compiled?.artifacts ?? []).map((artifact) => ({
            term: artifact.path,
            details: `${artifact.kind}, ${bytes(artifact.size)}`,
          })),
          ...TARGET_INFO[props.target].cliCommands.map((command) => ({
            term: command.label,
            details: <Code>{command.command}</Code>,
            action: <CopyButton value={command.command} label={`Copy ${command.command}`} size="xs" variant="ghost" />,
          })),
        ];
        return (
          <FindingDetail
            title={subject.circuit.name}
            message={
              compiled === undefined
                ? "Analyse to compile the file for the target."
                : (compiled.error ??
                  (compiled.wasmAvailable
                    ? `Compiled to ${plural(compiled.artifacts.length, "artifact")}.`
                    : (compiled.wasmUnavailableReason ?? "The browser has no compiler for this target; build it with the command below.")))
            }
            facts={facts}
            actions={goTo("Go to circuit", at(subject.path, subject.circuit.line))}
          />
        );
      }
      case "check": {
        const check = subject.check;
        const status = VERDICTS[check.verdict] ?? check.verdict;
        const facts: DescriptionItem[] = [
          { term: "Module", details: subject.module },
          ...(check.detail === null ? [] : [{ term: "Why", details: check.detail }]),
          ...Object.entries(check.counterexample ?? {}).map(([name, value]) => ({
            term: <Code>{name}</Code>,
            details: <Code>{JSON.stringify(value)}</Code>,
          })),
        ];
        return (
          <FindingDetail
            status={status}
            {...(STATUSES[status] === undefined ? {} : { look: STATUSES[status] })}
            title={`${check.function} ${check.kind}`}
            message={check.message}
            facts={facts}
            actions={goTo("Go to property", checkLocation(subject.path, check))}
          />
        );
      }
      case "unverified":
        return (
          <FindingDetail
            status="not-run"
            look={STATUSES["not-run"]}
            title={`${subject.verification.module} was not verified`}
            message={subject.verification.error}
          />
        );
      case "table":
        return (
          <FindingDetail
            title={subject.table.name}
            message={`Stored as ${subject.table.adt}.`}
            facts={[
              { term: "Kind", details: subject.table.privacy },
              { term: "Schema", details: <Code>{subject.table.schema}</Code> },
            ]}
            actions={goTo("Go to table", at(subject.path, subject.table.line))}
          />
        );
      case "intrinsic":
        return (
          <FindingDetail
            title={subject.intrinsic.name}
            message={`Used ${plural(subject.intrinsic.count, "time")} in ${props.file ?? "the file"}.`}
            facts={[{ term: "Lines", details: subject.intrinsic.lines.join(", ") }]}
          />
        );
      case "form":
        return (
          <FindingDetail
            title={subject.text === "" ? `Line ${String(subject.form.line + 1)}` : subject.text}
            message={`Spent ${gasText(subject.form.gas, subject.form.milligas)} of the script's ${gasText(subject.report.totalGas, subject.report.totalMilligas)}.`}
            facts={[
              { term: "Milligas", details: subject.form.milligas.toLocaleString("en-US") },
              {
                term: "Lines",
                details:
                  subject.form.endLine === subject.form.line
                    ? String(subject.form.line + 1)
                    : `${String(subject.form.line + 1)} to ${String(subject.form.endLine + 1)}`,
              },
            ]}
            actions={goTo("Go to form", at(subject.report.path, subject.form.line + 1))}
          />
        );
    }
  }

  return (
    <ResultTree
      flush
      aria-label="Analysis"
      storageKey="pact-playground-analysis"
      controls={props.controls}
      items={model().items}
      statuses={STATUSES}
      groupings={groupings}
      defaultGroupBy="kind"
      isLoading={props.analysis.analysing() && model().items.length === 0}
      busy={props.analysis.analysing()}
      loadingText="Analysing…"
      {...(props.analysis.failure() === undefined ? {} : { errorMessage: props.analysis.failure() })}
      empty={
        <EmptyState
          placement="section"
          icon={<FileCode />}
          heading={props.analysis.analysedAt() === undefined ? "Not analysed yet" : "Nothing to report"}
          description={
            props.analysis.analysedAt() === undefined
              ? "Analyse the file in front: its properties are verified and the script's gas is measured."
              : `No properties, circuits or target diagnostics in ${props.file ?? "the workspace"}.`
          }
        />
      }
      onOpen={(_item, how) => go(how.location, how.preserveFocus)}
      detail={detail}
    />
  );
}

function bytes(size: number): string {
  return size < 1024 ? `${String(size)} B` : `${(size / 1024).toFixed(1)} KB`;
}

interface GroupDetailProps {
  group: Group;
  target: CompileTarget;
  analysis: PactAnalysis;
}

function GroupDetail(props: GroupDetailProps) {
  const info = () => TARGET_INFO[props.target];
  function body(): { message: string; facts: DescriptionItem[] } {
    switch (props.group) {
      case "diagnostics":
        return {
          message: info().description,
          facts: [
            { term: "Curve", details: info().curve },
            { term: "Storage", details: info().storage },
            { term: "Taint analysis", details: info().taintAnalysis },
            { term: "Recursion", details: info().recursion },
            { term: "Proof system", details: info().proofSystem },
            { term: "Verification", details: info().verification },
          ],
        };
      case "verification": {
        const verified = props.analysis.verification();
        return {
          message:
            verified.length === 0
              ? "No module verified yet."
              : verified.map((one) => ("error" in one ? `${one.module}: ${one.error}` : one.summary)).join(" "),
          facts: verified.flatMap((one) =>
            "checks" in one ? [{ term: one.module, details: plural(one.checks.length, "check") }] : [],
          ),
        };
      }
      case "gas": {
        const gas = props.analysis.gas();
        return gas === undefined
          ? { message: "Profile a script to see its gas.", facts: [] }
          : {
              message: gas.error ?? `${gas.path} spent ${gasText(gas.totalGas, gas.totalMilligas)}.`,
              facts: [
                { term: "Expectations", details: `${String(gas.passed)} passed, ${String(gas.failed)} failed` },
                { term: "Forms", details: String(gas.forms.length) },
              ],
            };
      }
      case "circuits":
        return { message: `Each function the ${info().label} target compiles to a circuit.`, facts: [] };
      case "storage":
        return { message: `Tables and zk.* intrinsics as ${info().label} stores them.`, facts: [] };
    }
  }
  return <FindingDetail title={GROUPS[props.group].label} message={body().message} facts={body().facts} />;
}
