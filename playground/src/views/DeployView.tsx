import {
  Button,
  Code,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  IconButton,
  Inline,
  InlineAlert,
  MaskedValue,
  type SourceLocation,
  StatusIcon,
  Text,
  type TreeNode,
  TreeView,
} from "@barqjs/arc";
import { PaneHeader, PaneRow, PaneSection } from "@barqjs/arc-workbench";
import {
  type Child,
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
} from "@barqjs/core";
import { layer } from "@barqjs/css";
import { Box } from "@barqjs/lucide/icons/box";
import { Coins } from "@barqjs/lucide/icons/coins";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { ListChecks } from "@barqjs/lucide/icons/list-checks";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCcw } from "@barqjs/lucide/icons/rotate-ccw";
import { ScrollText } from "@barqjs/lucide/icons/scroll-text";
import { Label } from "@barqjs/ui/label";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";

import {
  KIND_LABELS,
  type Look,
  type StepGroup,
  type StepKind,
  groupLook,
  groupSteps,
  located,
  outcomeLook,
  summarise,
} from "../pact/deploy.ts";
import type { DeployOutcome, DeployReport, DeploySetup, DevNetwork } from "../pact/protocol.ts";
import { uriOf } from "../pact/workspace.ts";
import { shell } from "../shell.ts";

const ICONS: Record<StepKind, Child> = {
  namespace: <Box />,
  keyset: <KeyRound />,
  fund: <Coins />,
  file: <FileCode />,
  transaction: <ScrollText />,
};

const ui = layer("playground-deploy");
const s = {
  strip: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    paddingInline: "calc(var(--spacing) * 3)",
    paddingBlock: "calc(var(--spacing) * 2.5)",
    backgroundColor: "var(--sunken)",
    borderBlockEnd: "1px solid var(--border)",
    flexShrink: 0,
  }),
  rowBetween: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 1.5)",
    minWidth: 0,
  }),
  field: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 1)",
    minWidth: 0,
  }),
  fullWidth: ui({
    inlineSize: "100%",
  }),
  actionGrid: ui({
    display: "grid",
    gridTemplateColumns: "1fr 1fr",
    gap: "calc(var(--spacing) * 1.5)",
  }),
  statusPill: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "0.25rem",
    fontSize: "0.6875rem",
    color: "var(--muted-foreground)",
    whiteSpace: "nowrap",
    flexShrink: 0,
  }),
  dot: ui({
    inlineSize: "0.4375rem",
    blockSize: "0.4375rem",
    borderRadius: "9999px",
    display: "inline-block",
    flexShrink: 0,
  }),
  dotSuccess: ui({ backgroundColor: "var(--success-foreground)" }),
  dotDanger: ui({ backgroundColor: "var(--destructive)" }),
  dotWarning: ui({ backgroundColor: "var(--warning-foreground)" }),
  dotMuted: ui({ backgroundColor: "var(--muted-foreground)" }),
  emptyNote: ui({
    margin: 0,
    padding: "0.375rem 0.5rem 0.5rem",
    fontSize: "0.75rem",
    color: "var(--muted-foreground)",
  }),
  outcomeWrap: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 2)",
  }),
  deployedLinks: ui({
    display: "flex",
    flexWrap: "wrap",
    alignItems: "center",
    gap: "calc(var(--spacing) * 1)",
  }),
  moduleChip: ui({
    display: "inline-flex",
    alignItems: "center",
    blockSize: "1.375rem",
    paddingInline: "0.4375rem",
    borderRadius: "var(--radius-sm)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--background)",
    color: "var(--foreground)",
    fontFamily: "var(--font-mono)",
    fontSize: "0.71875rem",
    cursor: "pointer",
    transition: "background-color 110ms ease",
    "&:hover": {
      backgroundColor: "var(--muted)",
    },
    "&:focus-visible": {
      outline: "2px solid var(--ring)",
      outlineOffset: "1px",
    },
  }),
};

export interface DeployViewProps {
  report: DeployReport | undefined;
  network: DevNetwork | undefined;
  /** The workspace's paths, which tell a file step from a transaction. */
  files: ReadonlySet<string>;
  running: boolean;
  onDeploy: () => void;
  /** The dry run: what each step would do, with nothing sent. */
  onPlan: () => void;
  onSelect: (location: SourceLocation) => void;
  onShowProblems: () => void;
  /** The manifest's networks and each one's signers, with what keys they have. */
  setup: DeploySetup | undefined;
  /** The network deploys go to; `""` is the manifest's first local one. */
  chosenNetwork: string;
  onNetwork: (name: string) => void;
  /** The project's modules the last deploy holds. */
  deployed: readonly string[];
  onOpenModule: (name: string) => void;
  /** Human-readable label of the currently active top-bar network target. */
  activeTargetLabel?: string;
  /** Clears the saved IndexedDB remote deploy journal for the active target. */
  onClearJournal?: () => void;
}

const BUSY_AFTER_MS = 200;

function outcomeId(o: DeployOutcome): string {
  return `${o.step}#${String(o.chain)}`;
}

function signature(group: StepGroup): string {
  const chains = group.outcomes.map(
    (o) => `${String(o.chain)}:${o.status}:${o.action}:${String(o.gas)}`,
  );
  return `${group.step}\0${group.kind}\0${chains.join(",")}`;
}

function gasText(gas: number | null): string {
  return gas === null ? "" : `${gas.toLocaleString()} gas`;
}

function lookDotClass(look: Look): string {
  switch (look.kind) {
    case "success":
      return `${s.dot} ${s.dotSuccess}`;
    case "failure":
      return `${s.dot} ${s.dotDanger}`;
    case "warning":
    case "running":
      return `${s.dot} ${s.dotWarning}`;
    default:
      return `${s.dot} ${s.dotMuted}`;
  }
}

function OutcomeMark(props: { look: Look }) {
  return (
    <span class={s.statusPill}>
      <span class={lookDotClass(props.look)} aria-hidden="true" />
      <span>{props.look.label}</span>
    </span>
  );
}

/**
 * The Deploy view: deploy the workspace's project to the active network,
 * inspect each step's outcome across chains, and check signers/dev accounts.
 */
export function DeployView(props: DeployViewProps) {
  const [selected, setSelected] = createSignal<string | undefined>();
  const outcomes = (): DeployOutcome[] =>
    props.report !== undefined && "outcomes" in props.report ? props.report.outcomes : [];
  const failure = (): string | undefined =>
    props.report !== undefined && "error" in props.report ? props.report.error : undefined;
  const groups = createMemo(() => groupSteps(outcomes(), props.files));
  const accounts = () =>
    props.network !== undefined && "accounts" in props.network ? props.network.accounts : [];
  const networkId = createUniqueId();
  const networks = () =>
    props.setup !== undefined && "networks" in props.setup ? props.setup.networks : [];
  const chosen = (): string =>
    props.chosenNetwork === ""
      ? (networks().find((n) => n.kind === "local")?.name ?? "")
      : props.chosenNetwork;
  const usable = (): boolean => networks().find((n) => n.name === chosen())?.usable ?? true;
  const signers = () =>
    props.setup !== undefined && "signers" in props.setup
      ? (props.setup.signers[chosen()] ?? [])
      : [];
  const missing = () => signers().filter((signer) => signer.error !== null);
  const upgrading = (): boolean =>
    outcomes().some((o) => o.status === "planned" && o.action === "upgrade");
  const [busy, setBusy] = createSignal(false);
  createEffect(
    () => props.running,
    (running) => {
      if (!running) {
        setBusy(false);
        return undefined;
      }
      const timer = setTimeout(() => setBusy(true), BUSY_AFTER_MS);
      return () => clearTimeout(timer);
    },
  );

  const [toggled, setToggled] = createSignal<ReadonlyMap<string, boolean>>(new Map());
  const expanded = createMemo(() =>
    groups()
      .filter(
        (g) =>
          toggled().get(g.step) ??
          (new Set(g.outcomes.map((o) => outcomeLook(o).label)).size > 1 ||
            g.outcomes.some((o) => o.status === "refused" || o.status === "failed")),
      )
      .map((g) => g.step),
  );

  function remember(keys: Set<unknown>): void {
    const open = new Set(expanded());
    const next = new Map(toggled());
    for (const group of groups()) {
      if (keys.has(group.step) !== open.has(group.step)) next.set(group.step, keys.has(group.step));
    }
    setToggled(next);
  }

  function where(group: StepGroup, outcome?: DeployOutcome): SourceLocation | undefined {
    const at = outcome === undefined ? undefined : located(outcome.detail, props.files);
    if (at !== undefined) return { uri: uriOf(at.path), line: at.line, column: at.column };
    return group.kind === "file" ? { uri: uriOf(group.step), line: 1 } : undefined;
  }

  let drawn = new Map<string, TreeNode>();
  const nodes = createMemo<TreeNode[]>(() => {
    const kept = drawn;
    drawn = new Map();
    return groups().map((group) => {
      const shape = signature(group);
      const node = kept.get(shape) ?? step(group);
      drawn.set(shape, node);
      return node;
    });
  });

  function step(group: StepGroup): TreeNode {
    return {
      id: group.step,
      label: group.step,
      icon: ICONS[group.kind],
      end: <OutcomeMark look={groupLook(group)} />,
      children: group.outcomes.map((o) => ({
        id: outcomeId(o),
        label: `ch ${String(o.chain)}`,
        end: (
          <Inline gap={1.5}>
            <Show when={o.gas !== null}>
              <Text as="span" size="xs" color="muted" numeric>
                {gasText(o.gas)}
              </Text>
            </Show>
            <OutcomeMark look={outcomeLook(o)} />
          </Inline>
        ),
      })),
    };
  }

  function find(id: string | undefined): { group: StepGroup; outcome?: DeployOutcome } | undefined {
    if (id === undefined) return undefined;
    for (const group of groups()) {
      if (group.step === id) return { group };
      const outcome = group.outcomes.find((o) => outcomeId(o) === id);
      if (outcome !== undefined) return { group, outcome };
    }
    return undefined;
  }

  function outcomeItems(o: DeployOutcome): DescriptionItem[] {
    const items: DescriptionItem[] = [
      {
        id: "outcome",
        term: "Outcome",
        details: (
          <Inline gap={1}>
            <StatusIcon kind={outcomeLook(o).kind} />
            <Text as="span" size="xs">
              {outcomeLook(o).label}
            </Text>
          </Inline>
        ),
      },
      { id: "action", term: "Action", details: o.action },
      { id: "detail", term: "Detail", details: o.detail },
    ];
    if (o.gas !== null) items.push({ id: "gas", term: "Gas used", details: gasText(o.gas) });
    const key = o["request-key"];
    if (key !== null) {
      items.push({
        id: "key",
        term: "Request key",
        details: <Code>{key}</Code>,
        action: <CopyButton value={key} label="Copy request key" size="xs" variant="ghost" />,
      });
    }
    return items;
  }

  function summary(): string {
    if (outcomes().length === 0) return failure() === undefined ? "Not deployed yet" : "Stopped";
    const sum = summarise(outcomes());
    const parts =
      sum.planned + sum.deferred > 0 ? [`${String(sum.planned)} planned`] : [`${String(sum.sent)} sent`];
    if (sum.deferred > 0) parts.push(`${String(sum.deferred)} deferred`);
    if (sum.skipped > 0) parts.push(`${String(sum.skipped)} skipped`);
    if (sum.refused > 0) parts.push(`${String(sum.refused)} refused`);
    if (sum.failed > 0) parts.push(`${String(sum.failed)} failed`);
    if (sum.gas > 0) parts.push(`${sum.gas.toLocaleString()} gas`);
    return parts.join(" · ");
  }

  function networkLine(): string {
    const network = props.network;
    if (network === undefined) return "development";
    if ("error" in network) return network.error;
    return `development · chains ${network.chains.join(", ")}`;
  }

  const selectedEntry = () => find(selected());

  return (
    <>
      <PaneHeader
        title="Deploy"
        actions={
          <>
            <IconButton
              label="Preview deploy plan"
              size="xs"
              variant="ghost"
              isDisabled={props.running || missing().length > 0 || !usable()}
              onPress={props.onPlan}
            >
              <ListChecks />
            </IconButton>
            <Show when={props.onClearJournal !== undefined}>
              <IconButton
                label="Clear remote deploy journal"
                size="xs"
                variant="ghost"
                isDisabled={props.running}
                onPress={() => props.onClearJournal?.()}
              >
                <RotateCcw />
              </IconButton>
            </Show>
          </>
        }
      />

      <div class={shell.scroll}>
        <div class={s.strip}>
          <Show when={props.activeTargetLabel}>
            {(label) => (
              <div class={s.rowBetween}>
                <Text as="span" size="xs" color="muted">
                  Target
                </Text>
                <Text as="span" size="xs" mono lines={1} title={label()}>
                  {label()}
                </Text>
              </div>
            )}
          </Show>

          <Show when={networks().length > 0}>
            <div class={s.field}>
              <Label for={networkId}>
                <Text as="span" size="xs" color="muted">
                  Manifest network
                </Text>
              </Label>
              <NativeSelect
                id={networkId}
                size="sm"
                class={s.fullWidth}
                value={chosen()}
                disabled={props.running}
                onChange={(event: Event) =>
                  props.onNetwork((event.currentTarget as HTMLSelectElement).value)
                }
              >
                <For each={networks()}>
                  {(n) => (
                    <NativeSelectOption value={n.name} disabled={!n.usable}>
                      {`${n.name} · ${n.detail}`}
                    </NativeSelectOption>
                  )}
                </For>
              </NativeSelect>
            </div>
            <For each={networks().filter((n) => !n.usable)}>
              {(n) => (
                <Text as="span" size="xs" color="muted">
                  {`${n.name}: ${n.reason ?? ""}`}
                </Text>
              )}
            </For>
          </Show>

          <Show when={missing().length > 0}>
            <InlineAlert tone="warning" title="Keys missing">
              {missing()
                .map((signer) => `${signer.name}: ${signer.error ?? ""}`)
                .join(" ")}
            </InlineAlert>
          </Show>

          <div class={s.actionGrid}>
            <Button
              size="sm"
              onPress={props.onDeploy}
              isPending={busy()}
              isDisabled={props.running || missing().length > 0 || !usable()}
            >
              <Rocket aria-hidden="true" />
              {upgrading() ? "Upgrade" : "Deploy"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              onPress={props.onPlan}
              isDisabled={props.running || missing().length > 0 || !usable()}
            >
              Plan
            </Button>
          </div>

          <Text as="span" size="xs" color="muted" numeric>
            {summary()}
          </Text>

          <Show when={networks().length === 0}>
            <Text as="span" size="xs" color="muted">
              {networkLine()}
            </Text>
          </Show>

          <Show when={props.deployed.length > 0}>
            <div class={s.deployedLinks}>
              <For each={props.deployed}>
                {(name) => (
                  <button
                    type="button"
                    class={s.moduleChip}
                    title={`Inspect module ${name}`}
                    onClick={() => props.onOpenModule(name)}
                  >
                    {name}
                  </button>
                )}
              </For>
            </div>
          </Show>

          <Show when={failure()}>
            {(message) => (
              <InlineAlert
                tone="danger"
                title="Deploy stopped"
                actions={
                  <Button size="xs" variant="outline" onPress={props.onShowProblems}>
                    Show Problems
                  </Button>
                }
              >
                {located(message(), props.files)?.message ?? message()}
              </InlineAlert>
            )}
          </Show>
        </div>

        <Show when={signers().length > 0}>
          <PaneSection
            title="Signers"
            count={signers().length}
            divided={false}
            bodyPadding="list"
            defaultOpen={missing().length > 0 || signers().length <= 3}
          >
            <For each={signers()}>
              {(signer) => (
                <PaneRow
                  icon={
                    <span
                      class={
                        signer.error === null
                          ? `${s.dot} ${s.dotSuccess}`
                          : `${s.dot} ${s.dotDanger}`
                      }
                      role="img"
                      aria-label={signer.error === null ? `Key from ${signer.source}` : signer.error}
                    />
                  }
                  title={signer.name}
                  secondary={signer.public ? `${signer.public.slice(0, 8)}…` : signer.source}
                  titleText={signer.public ?? signer.error ?? signer.source}
                />
              )}
            </For>
          </PaneSection>
        </Show>

        <PaneSection
          title="Steps"
          count={groups().length}
          divided={signers().length > 0}
          defaultOpen
          maxBodyHeight="18rem"
        >
          <Show
            when={outcomes().length > 0}
            fallback={
              <p class={s.emptyNote}>
                Run Deploy or Plan to send the project in pact.toml step by step.
              </p>
            }
          >
            <TreeView
              aria-label="Deploy steps"
              items={nodes()}
              selectionMode="single"
              selectedKeys={selected() === undefined ? [] : [selected() as string]}
              onSelectionChange={(keys) => {
                if (keys === "all") return;
                setSelected([...keys].map(String)[0]);
              }}
              expandedKeys={expanded()}
              onExpandedChange={remember}
            />
          </Show>
        </PaneSection>

        <PaneSection
          title="Outcome"
          defaultOpen
          actions={
            <Show when={selectedEntry()}>
              {(current) => (
                <Show when={where(current().group, current().outcome)}>
                  {(location) => (
                    <Button size="xs" variant="ghost" onPress={() => props.onSelect(location())}>
                      Source
                    </Button>
                  )}
                </Show>
              )}
            </Show>
          }
        >
          <Show
            when={selectedEntry()}
            fallback={
              <p class={s.emptyNote}>
                Select a step above to inspect its result per chain.
              </p>
            }
          >
            {(current) => (
              <div class={s.outcomeWrap}>
                <Text as="span" size="xs" weight="medium">
                  {current().outcome === undefined
                    ? `${KIND_LABELS[current().group.kind]}: ${current().group.step}`
                    : `${current().group.step} · chain ${String(current().outcome?.chain)}`}
                </Text>
                <Show
                  when={current().outcome}
                  fallback={
                    <DescriptionList
                      aria-label={`${current().group.step} by chain`}
                      layout="stacked"
                      density="compact"
                      items={current().group.outcomes.map((o) => ({
                        id: String(o.chain),
                        term: `Chain ${String(o.chain)}`,
                        details: o.detail,
                        action: <OutcomeMark look={outcomeLook(o)} />,
                      }))}
                    />
                  }
                >
                  {(o) => (
                    <DescriptionList
                      aria-label="Outcome"
                      layout="stacked"
                      density="compact"
                      items={outcomeItems(o())}
                    />
                  )}
                </Show>
              </div>
            )}
          </Show>
        </PaneSection>

        <Show when={accounts().length > 0}>
          <PaneSection
            title="Dev accounts"
            count={accounts().length}
            defaultOpen={false}
            maxBodyHeight="14rem"
          >
            <div class={s.outcomeWrap}>
              <DescriptionList
                aria-label="Development accounts"
                layout="stacked"
                density="compact"
                items={accounts().map((a) => ({
                  id: a.name,
                  term: a.name,
                  details: (
                    <Text
                      as="div"
                      size="xs"
                      mono
                      lines={1}
                      title={a.account === a.name ? a.public : a.account}
                    >
                      {a.account === a.name ? a.public : a.account}
                    </Text>
                  ),
                  action: <MaskedValue label={`secret key of ${a.name}`} value={a.secret} />,
                }))}
              />
            </div>
          </PaneSection>
        </Show>
      </div>
    </>
  );
}
