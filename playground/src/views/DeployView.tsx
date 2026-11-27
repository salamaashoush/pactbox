import {
  Button,
  Code,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  EmptyState,
  InlineAlert,
  Inline,
  MaskedValue,
  type SourceLocation,
  StatusIcon,
  Text,
  type TreeNode,
  TreeView,
} from "@barqjs/arc";
import { place } from "@barqjs/arc/style";
import { type Child, Show, createMemo, createSignal } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Coins } from "@barqjs/lucide/icons/coins";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { ScrollText } from "@barqjs/lucide/icons/scroll-text";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";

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
import type { DeployOutcome, DeployReport, DevNetwork } from "../pact/protocol.ts";
import { uriOf } from "../pact/workspace.ts";
import { shell, viewHeader } from "../shell.ts";

const ICONS: Record<StepKind, Child> = {
  namespace: <Box />,
  keyset: <KeyRound />,
  fund: <Coins />,
  file: <FileCode />,
  transaction: <ScrollText />,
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
}

function outcomeId(o: DeployOutcome): string {
  return `${o.step}#${String(o.chain)}`;
}

/** What a step's row shows: its outcome on every chain. */
function signature(group: StepGroup): string {
  const chains = group.outcomes.map(
    (o) => `${String(o.chain)}:${o.status}:${o.action}:${String(o.gas)}`,
  );
  return `${group.step}\0${group.kind}\0${chains.join(",")}`;
}

function gasText(gas: number | null): string {
  return gas === null ? "" : `${gas.toLocaleString()} gas`;
}

/** An outcome as every outcome list shows one: its glyph, then its word. */
function OutcomeMark(props: { look: Look }) {
  return (
    <Inline gap={1}>
      <StatusIcon kind={props.look.kind} />
      <Text as="span" size="xs">
        {props.look.label}
      </Text>
    </Inline>
  );
}

function Pane(props: { title: string; children: Child }) {
  return (
    <div class={shell.view}>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>{props.title}</span>
      </div>
      <div class={shell.scroll}>{props.children}</div>
    </div>
  );
}

/**
 * The Deploy and run view: deploy the workspace's project to the network,
 * each step's outcome on each chain as it lands, and the network's accounts.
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

  /**
   * Whether a step is open, as the reader left it across deploys; until
   * they choose, a step opens where its chains disagree or one was refused
   * or failed, and its own row says the rest.
   */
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

  // The tree keeps a row while its item is the same object, so a step whose
  // outcome did not change hands it the item it already drew.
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
        label: `chain ${String(o.chain)}`,
        end: (
          <Inline gap={2}>
            <Text as="span" size="xs" color="muted" numeric>
              {gasText(o.gas)}
            </Text>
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
        details: <OutcomeMark look={outcomeLook(o)} />,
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
        action: <CopyButton value={key} label="Copy request key" size="icon-sm" variant="ghost" />,
      });
    }
    return items;
  }

  function summary(): string {
    if (outcomes().length === 0) return failure() === undefined ? "Not deployed yet" : "Stopped";
    const s = summarise(outcomes());
    const parts =
      s.planned + s.deferred > 0 ? [`${String(s.planned)} planned`] : [`${String(s.sent)} sent`];
    if (s.deferred > 0) parts.push(`${String(s.deferred)} deferred`);
    if (s.skipped > 0) parts.push(`${String(s.skipped)} skipped`);
    if (s.refused > 0) parts.push(`${String(s.refused)} refused`);
    if (s.failed > 0) parts.push(`${String(s.failed)} failed`);
    if (s.gas > 0) parts.push(`${s.gas.toLocaleString()} gas`);
    return parts.join(" · ");
  }

  function networkLine(): string {
    const network = props.network;
    if (network === undefined) return "Local network";
    if ("error" in network) return network.error;
    return `Local network · chains ${network.chains.join(", ")}`;
  }

  function Outcome() {
    const found = (): ReturnType<typeof find> => find(selected());
    return (
      <Show
        when={found()}
        fallback={
          <div class={place.padded}>
            <EmptyState
              placement="section"
              heading="No step chosen"
              description="Choose a step to see what it did on each chain."
            />
          </div>
        }
      >
        {(current) => (
          <div class={shell.section}>
            <Inline gap={2} justify="between">
              <Text as="span" weight="medium">
                {current().outcome === undefined
                  ? `${KIND_LABELS[current().group.kind]}: ${current().group.step}`
                  : `${current().group.step}, chain ${String(current().outcome?.chain)}`}
              </Text>
              <Show when={where(current().group, current().outcome)}>
                {(location) => (
                  <Button size="sm" variant="ghost" onPress={() => props.onSelect(location())}>
                    Go to source
                  </Button>
                )}
              </Show>
            </Inline>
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
    );
  }

  return (
    <>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>Deploy and run</span>
      </div>
      <div class={shell.section}>
        <Inline gap={2}>
          <Button size="sm" onPress={props.onDeploy} isDisabled={props.running}>
            <Rocket aria-hidden="true" />
            Deploy
          </Button>
          <Button size="sm" variant="ghost" onPress={props.onPlan} isDisabled={props.running}>
            Preview plan
          </Button>
        </Inline>
        <Text as="span" size="xs" color="muted" numeric>
          {summary()}
        </Text>
        <Text as="span" size="xs" color="muted">
          {networkLine()}
        </Text>
        <Show when={failure()}>
          {(message) => (
            <InlineAlert
              tone="danger"
              title="Deploy stopped"
              actions={
                <Button size="sm" variant="outline" onPress={props.onShowProblems}>
                  Show in Problems
                </Button>
              }
            >
              {located(message(), props.files)?.message ?? message()}
            </InlineAlert>
          )}
        </Show>
      </div>
      <ResizablePanelGroup orientation="vertical" autoSaveId="pact-playground-deploy-view">
        <ResizablePanel id="deploy-steps" defaultSize={50} minSize={15}>
          <Pane title="Steps">
            <Show
              when={outcomes().length > 0}
              fallback={
                <div class={place.padded}>
                  <EmptyState
                    placement="section"
                    icon={<Rocket />}
                    heading="Nothing deployed"
                    description="Deploy sends the project in pact.toml to the local network, step by step."
                  />
                </div>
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
          </Pane>
        </ResizablePanel>
        <ResizableHandle />
        <ResizablePanel id="deploy-outcome" defaultSize={25} minSize={10}>
          <Pane title="Outcome">
            <Outcome />
          </Pane>
        </ResizablePanel>
        <ResizableHandle />
        <ResizablePanel id="deploy-accounts" defaultSize={25} minSize={10}>
          <Pane title="Accounts">
            <Show
              when={accounts().length > 0}
              fallback={
                <div class={place.padded}>
                  <EmptyState
                    placement="section"
                    heading="No local network"
                    description="Accounts come from the local network in pact.toml."
                  />
                </div>
              }
            >
              <div class={shell.section}>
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
            </Show>
          </Pane>
        </ResizablePanel>
      </ResizablePanelGroup>
    </>
  );
}
