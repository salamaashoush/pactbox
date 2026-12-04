import {
  Button,
  DescriptionList,
  IconButton,
  Inline,
  InlineAlert,
  MaskedValue,
  type SourceLocation,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import {
  Pane,
  PaneRow,
  PaneSection,
  type PipelineStep,
  type PipelineStepStatus,
  PipelineSteps,
  type PipelineTarget,
} from "@barqjs/arc-workbench";
import {
  type Child,
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
} from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Coins } from "@barqjs/lucide/icons/coins";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { ListChecks } from "@barqjs/lucide/icons/list-checks";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCcw } from "@barqjs/lucide/icons/rotate-ccw";
import { ScrollText } from "@barqjs/lucide/icons/scroll-text";
import { Field, FieldDescription, FieldLabel } from "@barqjs/ui/field";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";

import {
  type StepKind,
  groupLook,
  groupSteps,
  located,
  outcomeLook,
  summarise,
} from "../pact/deploy.ts";
import type { DeployOutcome, DeployReport, DeploySetup, DevNetwork } from "../pact/protocol.ts";
import { uriOf } from "../pact/workspace.ts";

const ICONS: Record<StepKind, Child> = {
  namespace: <Box />,
  keyset: <KeyRound />,
  fund: <Coins />,
  file: <FileCode />,
  transaction: <ScrollText />,
};

const STATUS: Record<DeployOutcome["status"], PipelineStepStatus> = {
  done: "success",
  skipped: "skipped",
  refused: "cancelled",
  failed: "failed",
  waiting: "queued",
  planned: "queued",
  deferred: "queued",
  sending: "running",
  sent: "running",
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
  /** The network the top bar has chosen, in words. */
  activeTargetLabel?: string;
  /** Clears the saved remote deploy journal of the chosen network. */
  onClearJournal?: () => void;
}

const BUSY_AFTER_MS = 200;

function gasText(gas: number | null): string | undefined {
  return gas === null ? undefined : `${gas.toLocaleString()} gas`;
}

/**
 * The Deploy view: the network, the signers' keys, one action labelled from
 * the plan, and the plan's steps on `PipelineSteps`, each chain's outcome
 * under its step where the chains disagree.
 */
export function DeployView(props: DeployViewProps) {
  const outcomes = (): DeployOutcome[] =>
    props.report !== undefined && "outcomes" in props.report ? props.report.outcomes : [];
  const failure = (): string | undefined =>
    props.report !== undefined && "error" in props.report ? props.report.error : undefined;
  const groups = createMemo(() => groupSteps(outcomes(), props.files));
  const accounts = () =>
    props.network !== undefined && "accounts" in props.network ? props.network.accounts : [];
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
  const networkId = createUniqueId();
  const blocked = (): boolean => props.running || missing().length > 0 || !usable();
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

  function where(outcome: DeployOutcome): SourceLocation | undefined {
    const at = located(outcome.detail, props.files);
    return at === undefined ? undefined : { uri: uriOf(at.path), line: at.line, column: at.column };
  }

  const steps = createMemo((): PipelineStep[] =>
    groups().map((group) => {
      const look = groupLook(group);
      const worst = group.outcomes.find((o) => outcomeLook(o).label === look.label);
      return {
        id: group.step,
        name: group.step,
        icon: ICONS[group.kind],
        status: worst === undefined ? "skipped" : STATUS[worst.status],
        outcome: look.label,
        cost: gasText(
          group.outcomes.reduce<number | null>(
            (total, o) => (o.gas === null ? total : (total ?? 0) + o.gas),
            null,
          ),
        ),
        targets: group.outcomes.map(
          (o): PipelineTarget => ({
            id: String(o.chain),
            label: `Chain ${String(o.chain)}`,
            status: STATUS[o.status],
            outcome: outcomeLook(o).label,
            detail: located(o.detail, props.files)?.message ?? o.detail,
            cost: gasText(o.gas),
            location: where(o),
          }),
        ),
      };
    }),
  );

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

  return (
    <Pane
      title="Deploy"
      actions={
        <>
          <IconButton
            label="Plan the deploy"
            size="xs"
            variant="ghost"
            isDisabled={blocked()}
            onPress={props.onPlan}
          >
            <ListChecks />
          </IconButton>
          <Show when={props.onClearJournal !== undefined}>
            <IconButton
              label="Clear the remote deploy journal"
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
    >
      <PaneSection title="Network" collapsible={false} divided={false} bodyPadding="padded">
        <Stack gap={2}>
          <Show when={props.activeTargetLabel}>
            {(label) => (
              <Text as="span" size="xs" color="muted" lines={1} title={label()}>
                {`Target ${label()}`}
              </Text>
            )}
          </Show>
          <Show
            when={networks().length > 0}
            fallback={
              <Text as="span" size="xs" color="muted">
                {networkLine()}
              </Text>
            }
          >
            <Field>
              <FieldLabel for={networkId}>Manifest network</FieldLabel>
              <NativeSelect
                id={networkId}
                size="sm"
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
              <For each={networks().filter((n) => !n.usable)}>
                {(n) => <FieldDescription>{`${n.name}: ${n.reason ?? ""}`}</FieldDescription>}
              </For>
            </Field>
          </Show>
          <Show when={missing().length > 0}>
            <InlineAlert tone="warning" title="Keys missing">
              {missing()
                .map((signer) => `${signer.name}: ${signer.error ?? ""}`)
                .join(" ")}
            </InlineAlert>
          </Show>
          <Inline gap={1.5}>
            <Button size="sm" onPress={props.onDeploy} isPending={busy()} isDisabled={blocked()}>
              <Rocket aria-hidden="true" />
              {upgrading() ? "Upgrade" : "Deploy"}
            </Button>
            <Text as="span" size="xs" color="muted" numeric>
              {summary()}
            </Text>
          </Inline>
          <Show when={props.deployed.length > 0}>
            <Inline gap={1} wrap>
              <For each={props.deployed}>
                {(name) => (
                  <Button size="xs" variant="outline" onPress={() => props.onOpenModule(name)}>
                    {name}
                  </Button>
                )}
              </For>
            </Inline>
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
        </Stack>
      </PaneSection>

      <Show when={signers().length > 0}>
        <PaneSection
          title="Signers"
          count={signers().length}
          bodyPadding="list"
          defaultOpen={missing().length > 0 || signers().length <= 3}
        >
          <For each={signers()}>
            {(signer) => (
              <PaneRow
                icon={
                  <StatusIcon
                    kind={signer.error === null ? "success" : "failure"}
                    label={signer.error === null ? `Key from ${signer.source}` : signer.error}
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

      <PaneSection title="Steps" count={steps().length} defaultOpen>
        <PipelineSteps
          flush
          steps={steps()}
          busyAfter={BUSY_AFTER_MS}
          onOpenLocation={props.onSelect}
          emptyTitle="Plan or deploy to see the project's steps on each chain"
        />
      </PaneSection>

      <Show when={accounts().length > 0}>
        <PaneSection
          title="Dev accounts"
          count={accounts().length}
          defaultOpen={false}
          bodyPadding="padded"
          maxBodyHeight="14rem"
        >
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
        </PaneSection>
      </Show>
    </Pane>
  );
}
