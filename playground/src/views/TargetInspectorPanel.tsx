import {
  Badge,
  Button,
  Code,
  CopyButton,
  EmptyState,
  Inline,
  InlineAlert,
  type SourceLocation,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import {
  Pane,
  PaneRow,
  PaneSection,
  PaneSummary,
  type Problem,
} from "@barqjs/arc-workbench";
import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { Cpu } from "@barqjs/lucide/icons/cpu";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Layers } from "@barqjs/lucide/icons/layers";
import { Play } from "@barqjs/lucide/icons/play";
import { Shield } from "@barqjs/lucide/icons/shield";
import { Terminal } from "@barqjs/lucide/icons/terminal";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";

import { type CompileTarget, TARGET_INFO } from "../pact/target.ts";
import { uriOf } from "../pact/workspace.ts";
import {
  type ZkCompileResult,
  inspectPactZkSource,
} from "../pact/zk-client.ts";

export interface TargetInspectorPanelProps {
  readonly target: CompileTarget;
  readonly filePath: string | undefined;
  readonly source: string;
  readonly diagnostics: readonly Problem[];
  readonly onCompile: (
    target: CompileTarget,
    path: string,
    source: string,
  ) => Promise<ZkCompileResult>;
  readonly onSelect: (location: SourceLocation) => void;
}

const ui = layer("playground-target-inspector");
const s = {
  emptyNote: ui({
    margin: 0,
    padding: "calc(var(--spacing) * 1.5) calc(var(--spacing) * 2)",
    fontSize: "var(--text-xs)",
    color: "var(--muted-foreground)",
  }),
  cmdRow: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 1.5) calc(var(--spacing) * 2)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
  }),
  cmdMeta: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 0.5)",
    minInlineSize: 0,
  }),
  artifactPre: ui({
    margin: 0,
    padding: "calc(var(--spacing) * 2)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
    fontFamily: "var(--font-mono)",
    fontSize: "0.71875rem",
    lineHeight: 1.45,
    overflowX: "auto",
    whiteSpace: "pre-wrap",
    wordBreak: "break-word",
    color: "var(--foreground)",
  }),
};

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${String(bytes)} B`;
  return `${(bytes / 1024).toFixed(1)} KB`;
}

/**
 * Progressive-disclosure bottom panel for `kadena-zk` and `midnight` targets.
 * Hidden completely when `compileTarget === "kadena"`.
 */
export function TargetInspectorPanel(props: TargetInspectorPanelProps) {
  const [compiling, setCompiling] = createSignal(false);
  const [compileResult, setCompileResult] = createSignal<ZkCompileResult | undefined>();
  const [compileError, setCompileError] = createSignal<string | undefined>();
  const [expandedArtifact, setExpandedArtifact] = createSignal<string | undefined>();

  const info = () => TARGET_INFO[props.target];

  const inspection = createMemo(() =>
    props.filePath === undefined
      ? undefined
      : inspectPactZkSource(props.filePath, props.source, props.target),
  );

  // Clear stale compile output whenever the target or active file changes.
  createEffect(
    () => [props.target, props.filePath] as const,
    () => {
      setCompileResult(undefined);
      setCompileError(undefined);
      setExpandedArtifact(undefined);
    },
  );

  async function runCompile(): Promise<void> {
    const path = props.filePath;
    if (path === undefined || compiling()) return;
    setCompiling(true);
    setCompileError(undefined);
    try {
      const result = await props.onCompile(props.target, path, props.source);
      setCompileResult(result);
    } catch (error) {
      setCompileError(error instanceof Error ? error.message : String(error));
    } finally {
      setCompiling(false);
    }
  }

  function jumpToLine(line: number): void {
    if (props.filePath === undefined) return;
    props.onSelect({ uri: uriOf(props.filePath), line, column: 1 });
  }

  return (
    <ResizablePanelGroup
      orientation="horizontal"
      autoSaveId="pact-playground-target-inspector"
    >
      <ResizablePanel id="target-profile" defaultSize={36} minSize="16rem">
        <Pane
          aria-label="Target profile"
          title={`${info().label} Profile`}
          actions={
            <Button
              size="xs"
              variant="default"
              isPending={compiling()}
              isDisabled={props.filePath === undefined || compiling()}
              onPress={() => void runCompile()}
            >
              <Play aria-hidden="true" />
              Compile &amp; Inspect
            </Button>
          }
          sticky={
            <PaneSummary
              indicator={<Shield aria-hidden="true" />}
              title={info().label}
              badge={info().id === "midnight" ? "BLS12-381" : "BN254"}
              subtitle={info().description}
              metricMeta={(() => {
                const cur = inspection();
                if (cur === undefined) return "No .pact module in workspace";
                const c = cur.circuits.length;
                const d = props.diagnostics.length;
                return `${String(c)} circuit${c === 1 ? "" : "s"} · ${String(cur.directives.length)} directive${cur.directives.length === 1 ? "" : "s"} · ${String(d)} ZK diagnostic${d === 1 ? "" : "s"}`;
              })()}
            />
          }
        >
          <PaneSection
            title="Target capabilities"
            divided={false}
            bodyPadding="list"
            defaultOpen
          >
            <PaneRow title="Curve" meta={info().curve} />
            <PaneRow title="Storage" meta={info().storage} />
            <PaneRow title="Taint analysis" meta={info().taintAnalysis} />
            <PaneRow title="Recursion" meta={info().recursion} />
            <PaneRow title="Proof system" meta={info().proofSystem} />
            <PaneRow title="Verification" meta={info().verification} />
          </PaneSection>
        </Pane>
      </ResizablePanel>

      <ResizableHandle />

      <ResizablePanel id="target-inspection" defaultSize={64} minSize="22rem">
        <Pane
          aria-label="ZK and Midnight inspection"
          title={props.filePath ?? "No Pact module"}
          actions={<Badge variant={info().badgeTone}>{info().shortLabel}</Badge>}
        >
          <Show
            when={inspection()}
            fallback={
              <EmptyState
                placement="section"
                icon={<FileCode />}
                heading="No Pact module open"
                description="Open a .pact file to inspect @model directives, ZK circuits, zk.* intrinsics, and target diagnostics."
              />
            }
          >
            {(data) => (
              <>
                <PaneSection
                  title="ZK & Target Diagnostics"
                  count={props.diagnostics.length}
                  hideZeroCount={false}
                  divided={false}
                  bodyPadding="list"
                  defaultOpen
                >
                  <Show
                    when={props.diagnostics.length > 0}
                    fallback={
                      <p class={s.emptyNote}>
                        No active zk-taint-leak, target-incompatible, or zk-unbounded diagnostics.
                      </p>
                    }
                  >
                    <For each={props.diagnostics}>
                      {(diag) => (
                        <PaneRow
                          density="double"
                          icon={
                            <StatusIcon
                              kind={diag.severity === "error" ? "failure" : "warning"}
                              label={diag.severity}
                            />
                          }
                          title={diag.code ?? "diagnostic"}
                          secondary={diag.message}
                          meta={`Ln ${String(diag.location.line)}`}
                          onPress={() => props.onSelect(diag.location)}
                        />
                      )}
                    </For>
                  </Show>
                </PaneSection>

                <PaneSection
                  title="ZK Circuits"
                  count={data().circuits.length}
                  hideZeroCount={false}
                  bodyPadding="list"
                  defaultOpen
                >
                  <Show
                    when={data().circuits.length > 0}
                    fallback={
                      <p class={s.emptyNote}>
                        No @model [(zk)] circuits or zk.* functions found in this file.
                      </p>
                    }
                  >
                    <For each={data().circuits}>
                      {(circuit) => (
                        <PaneRow
                          density={circuit.fieldBits || circuit.circuitBound ? "double" : "single"}
                          icon={<Shield aria-hidden="true" />}
                          title={circuit.name}
                          secondary={[
                            circuit.explicitZk ? "@model [(zk)]" : "uses zk.*",
                            circuit.fieldBits ? `field-bits ${circuit.fieldBits}` : undefined,
                            circuit.circuitBound ? `bound ${circuit.circuitBound}` : undefined,
                          ]
                            .filter((part): part is string => part !== undefined)
                            .join(" · ")}
                          meta={`Ln ${String(circuit.line)}`}
                          onPress={() => jumpToLine(circuit.line)}
                        />
                      )}
                    </For>
                  </Show>
                </PaneSection>

                <PaneSection
                  title="@model Directives"
                  count={data().directives.length}
                  hideZeroCount={false}
                  bodyPadding="list"
                  defaultOpen={data().directives.length > 0}
                >
                  <Show
                    when={data().directives.length > 0}
                    fallback={
                      <p class={s.emptyNote}>
                        No target or privacy @model directives declared.
                      </p>
                    }
                  >
                    <For each={data().directives}>
                      {(dir) => (
                        <PaneRow
                          icon={<Layers aria-hidden="true" />}
                          title={dir.kind}
                          secondary={dir.summary}
                          titleText={dir.summary}
                          meta={`Ln ${String(dir.line)}`}
                          onPress={() => jumpToLine(dir.line)}
                        />
                      )}
                    </For>
                  </Show>
                </PaneSection>

                <PaneSection
                  title="zk.* Intrinsics & Storage ADTs"
                  count={data().intrinsics.length + data().tables.length}
                  hideZeroCount={false}
                  bodyPadding="list"
                  defaultOpen
                >
                  <Show
                    when={data().intrinsics.length > 0 || data().tables.length > 0}
                    fallback={
                      <p class={s.emptyNote}>
                        No zk.* intrinsics or deftable declarations found in this file.
                      </p>
                    }
                  >
                    <For each={data().intrinsics}>
                      {(item) => (
                        <PaneRow
                          icon={<Cpu aria-hidden="true" />}
                          title={item.name}
                          secondary={`lines ${item.lines.join(", ")}`}
                          meta={`${String(item.count)}×`}
                          onPress={() => {
                            const firstLine = item.lines[0];
                            if (firstLine !== undefined) jumpToLine(firstLine);
                          }}
                        />
                      )}
                    </For>
                    <For each={data().tables}>
                      {(tbl) => (
                        <PaneRow
                          icon={<Layers aria-hidden="true" />}
                          title={tbl.name}
                          secondary={`${tbl.privacy} · {${tbl.schema}}`}
                          meta={tbl.adt}
                          onPress={() => jumpToLine(tbl.line)}
                        />
                      )}
                    </For>
                  </Show>
                </PaneSection>

                <PaneSection
                  title="Compile & Inspect"
                  bodyPadding="padded"
                  defaultOpen
                  actions={
                    <Button
                      size="xs"
                      variant="ghost"
                      isDisabled={compiling()}
                      onPress={() => void runCompile()}
                    >
                      <Terminal aria-hidden="true" />
                      {compiling() ? "Inspecting…" : "Run"}
                    </Button>
                  }
                >
                  <Stack gap={2}>
                    <Show when={compileError()}>
                      {(msg) => <InlineAlert tone="danger">{msg()}</InlineAlert>}
                    </Show>

                    <Show
                      when={compileResult()}
                      fallback={
                        <Inline gap={2} justify="between">
                          <Text as="span" size="xs" color="muted">
                            Run Compile &amp; Inspect to probe optional @pact-toolbox/zk-wasm or copy exact CLI build commands.
                          </Text>
                          <Button
                            size="xs"
                            variant="secondary"
                            isPending={compiling()}
                            onPress={() => void runCompile()}
                          >
                            <Play aria-hidden="true" />
                            Compile &amp; Inspect
                          </Button>
                        </Inline>
                      }
                    >
                      {(res) => (
                        <Stack gap={2}>
                          <Show when={res().error}>
                            {(err) => (
                              <InlineAlert tone="danger" title="Compilation failed">
                                {err()}
                              </InlineAlert>
                            )}
                          </Show>

                          <Show when={res().wasmAvailable && res().artifacts.length > 0}>
                            <Stack gap={1}>
                              <Text as="span" size="xs" weight="medium">
                                {`Generated ${String(res().artifacts.length)} artifact${res().artifacts.length === 1 ? "" : "s"}`}
                              </Text>
                              <For each={res().artifacts}>
                                {(art) => (
                                  <PaneRow
                                    icon={<FileCode aria-hidden="true" />}
                                    title={art.path}
                                    secondary={art.kind}
                                    meta={formatBytes(art.size)}
                                    expanded={expandedArtifact() === art.path}
                                    onToggleExpand={
                                      art.preview !== undefined
                                        ? () =>
                                            setExpandedArtifact((prev) =>
                                              prev === art.path ? undefined : art.path,
                                            )
                                        : undefined
                                    }
                                    detail={
                                      art.preview !== undefined ? (
                                        <pre class={s.artifactPre}>{art.preview}</pre>
                                      ) : undefined
                                    }
                                  />
                                )}
                              </For>
                            </Stack>
                          </Show>

                          <Show when={!res().wasmAvailable}>
                            <InlineAlert
                              tone="info"
                              title="Browser ZK WASM module not built"
                            >
                              {res().wasmUnavailableReason ??
                                "Build @pact-toolbox/zk-wasm or run the CLI commands below locally."}
                            </InlineAlert>
                          </Show>

                          <Stack gap={1.5}>
                            <Text as="span" size="xs" weight="medium" color="muted">
                              CLI commands
                            </Text>
                            <For each={res().cliCommands}>
                              {(entry) => (
                                <div class={s.cmdRow}>
                                  <div class={s.cmdMeta}>
                                    <Text as="span" size="xs" color="muted">
                                      {entry.label}
                                    </Text>
                                    <Code>{entry.command}</Code>
                                  </div>
                                  <CopyButton
                                    value={entry.command}
                                    label={`Copy ${entry.command}`}
                                    size="xs"
                                    variant="ghost"
                                  />
                                </div>
                              )}
                            </For>
                          </Stack>
                        </Stack>
                      )}
                    </Show>
                  </Stack>
                </PaneSection>
              </>
            )}
          </Show>
        </Pane>
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
