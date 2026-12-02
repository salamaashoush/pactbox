import {
  Badge,
  Button,
  Code,
  CopyButton,
  DataTable,
  type DataTableColumn,
  type DescriptionItem,
  DescriptionList,
  EmptyState,
  Heading,
  IconButton,
  Inline,
  Input,
  List,
  ListItem,
  ResponsiveTabs,
  StatusIcon,
  Text,
  type TreeNode,
  TreeView,
} from "@barqjs/arc";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";
import { Box } from "@barqjs/lucide/icons/box";
import { Braces } from "@barqjs/lucide/icons/braces";
import { Component } from "@barqjs/lucide/icons/component";
import { Hash } from "@barqjs/lucide/icons/hash";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { SquareFunction } from "@barqjs/lucide/icons/square-function";
import { Table } from "@barqjs/lucide/icons/table";
import { Workflow } from "@barqjs/lucide/icons/workflow";
import { Zap } from "@barqjs/lucide/icons/zap";
import { MonacoDiff, MonacoEditor, type MonacoLanguageClient, type monaco } from "@barqjs/arc-monaco";
import { place } from "@barqjs/arc/style";
import { For, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from "@barqjs/core";
import { EyeOff } from "@barqjs/lucide/icons/eye-off";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { SquareArrowOutUpRight } from "@barqjs/lucide/icons/square-arrow-out-up-right";

import { outcomeLook } from "../pact/deploy.ts";
import { type DefGroup, GROUP_LABELS, capabilityKind, groupOf, literal } from "../pact/modules.ts";
import type {
  CallAnswer,
  CallRequest,
  ChainResult,
  DeployOutcome,
  DevAccount,
  SurfaceDef,
  TableRows,
} from "../pact/protocol.ts";
import { CallForm, type CallFormProps, type OfferedCap } from "./CallForm.tsx";
import { shell, viewHeader } from "../shell.ts";
import type { Described } from "./ModulesView.tsx";

/** What the workspace holds of a module: the file that defines it and its text. */
export interface WorkspaceCopy {
  path: string;
  text: string;
}

export interface ModulePageProps {
  chain: number;
  name: string;
  chains: readonly number[];
  /** The member to show first, when the page was opened from one. */
  focus?: string;
  surface: (chain: number, name: string) => Promise<Described | undefined>;
  hash: (chain: number, name: string) => Promise<string | undefined>;
  code: (chain: number, name: string) => Promise<string | undefined>;
  /** A read on `chain` through `/local`. */
  read: (chain: number, code: string) => Promise<ChainResult>;
  /** A page of a table's rows on `chain`. */
  rows: (
    chain: number,
    module: string,
    table: string,
    offset: number,
    limit: number,
  ) => Promise<TableRows>;
  /** The workspace file that defines the module, if one does. */
  workspace: () => Promise<WorkspaceCopy | undefined>;
  /** What the deploy's dry run says the workspace file would do on `chain`. */
  planned: (path: string, chain: number) => Promise<DeployOutcome | undefined>;
  /** Opens the code as the chain holds it, at the zero-based `line` when one is given. */
  onOpenSource: (line: number | undefined) => void;
  /** Moves each time the page is asked to show `focus` again. */
  focusAt: number;
  /** The URI registered for this module's code in the language server. */
  uri: string;
  /** The playground's Monaco language client. */
  lsp: MonacoLanguageClient;
  /** The code's outline, as the language server's document symbols. */
  symbols: () => readonly DocumentSymbol[] | undefined;
  /** Moves whenever a workspace file changes. */
  revision: number;
  /** Moves whenever the network changes: a deploy, a send, a reset. */
  version: number;
  onOpenModule: (name: string) => void;
  /** Optional chain switcher to open this same module on another deployed chain. */
  onOpenChain?: (chain: number) => void;
  accounts: readonly DevAccount[];
  account: string | undefined;
  call: CallFormProps["call"];
  /** A read for a watch, which the Transactions panel does not keep. */
  peek: (request: CallRequest) => Promise<CallAnswer>;
  onShowTransaction: (id: string) => void;
  /** A recorded call to fill its function's form with again, and when it was asked for. */
  rerun: { request: CallRequest; at: number } | undefined;
}

/** A symbol of the language server's outline of a document. */
type DocumentSymbol = NonNullable<ReturnType<MonacoLanguageClient["symbols"]>>[number];

type Section = "code" | "overview" | DefGroup | "compare";

const PAGE = 20;

interface Row {
  key: string;
  values: Record<string, string>;
}

/** Why a read failed: the chain's message, or the request's. */
function failureOf(result: ChainResult): string {
  if ("error" in result && typeof result.error === "string") return result.error;
  const outcome = (result as Record<string, unknown>).result as
    { error?: { message?: string } } | undefined;
  return outcome?.error?.message ?? "The read failed.";
}

function success(result: ChainResult): unknown {
  if ("error" in result) return undefined;
  const outcome = result.result as { status?: string; data?: unknown } | undefined;
  return outcome?.status === "success" ? outcome.data : undefined;
}

/**
 * A module as a chain holds it: its facts, its members by kind with their
 * declared and inferred types, its tables' rows, and how the workspace's
 * copy differs.
 */
export function ModulePage(props: ModulePageProps) {
  const [surface, setSurface] = createSignal<Described | undefined>();
  const [failure, setFailure] = createSignal<string | undefined>();
  const [hashes, setHashes] = createSignal<ReadonlyMap<number, string | undefined>>(new Map());
  const [keyset, setKeyset] = createSignal<string | undefined>();
  const [section, setSection] = createSignal<Section>("code");
  const [code, setCode] = createSignal<string | undefined>();
  const [manualTick, setManualTick] = createSignal(0);
  const [totalTableRows, setTotalTableRows] = createSignal<number | null>(null);
  const [lastSyncedAt, setLastSyncedAt] = createSignal<string>("");
  const effectiveVersion = () => props.version + manualTick();
  /** The function whose call form is shown, in the Functions and Pacts tabs. */
  const [chosen, setChosen] = createSignal<string | undefined>();
  /** A recorded call the chosen function's form starts from. */
  const [initial, setInitial] = createSignal<{ request: CallRequest; at: number } | undefined>();
  /** Reads rerun after every change to the network, by function. */
  const [watches, setWatches] = createSignal<ReadonlyMap<string, CallRequest>>(new Map());
  const [watched, setWatched] = createSignal<
    ReadonlyMap<string, { code: string; value: string | null; error: string | null }>
  >(new Map());

  /** Shows a recorded call's function with its form filled as the call was. */
  function refill(rerun: { request: CallRequest; at: number }, found: Described | undefined): void {
    const def = found?.defs.find((d) => d.name === rerun.request.function);
    if (def === undefined) return;
    setInitial(rerun);
    setChosen(def.name);
    setSection(groupOf(def));
  }

  createEffect(
    () => props.rerun,
    (rerun) => {
      if (rerun !== undefined) refill(rerun, untrack(surface));
    },
  );

  let watchEpoch = 0;
  async function reread(name: string, request: CallRequest, epoch: number): Promise<void> {
    const answer = await props.peek(request);
    if (epoch !== watchEpoch || !untrack(watches).has(name)) return;
    const shown =
      "error" in answer
        ? { code: `(${request.module}.${name} …)`, value: null, error: answer.error }
        : { code: answer.call, value: answer.shown.value, error: answer.shown.error };
    setWatched(new Map([...untrack(watched), [name, shown]]));
  }

  createEffect(
    () => [effectiveVersion(), watches()] as const,
    ([, all]) => {
      const epoch = ++watchEpoch;
      for (const [name, request] of all) void reread(name, request, epoch);
    },
  );

  function watch(name: string, request: CallRequest): void {
    const next = new Map(watches());
    if (next.has(name)) {
      next.delete(name);
      const values = new Map(watched());
      values.delete(name);
      setWatched(values);
    } else {
      next.set(name, request);
    }
    setWatches(next);
  }

  /** The capabilities a signer can scope to: this module's, and gas. */
  function offeredCaps(): OfferedCap[] {
    const own = defs("capabilities").map((d) => ({
      name: `${props.name}.${d.name}`,
      params: d.params,
      docs: d.docs,
    }));
    return own.some((c) => c.name === "coin.GAS")
      ? own
      : [{ name: "coin.GAS", params: [], docs: "Pays for the transaction's gas" }, ...own];
  }
  let view: monaco.editor.IStandaloneCodeEditor | undefined;
  /** A line to show once the code's editor is up. */
  let pending: { line: number; name?: string } | undefined;

  /** Shows the code at the zero-based `line`, its definition's name selected. */
  function jump(line: number, name?: string): void {
    setSection("code");
    if (view === undefined) pending = { line, name };
    else reveal(view, line, name);
  }

  /** Selects `name` on the zero-based `line` of `editor` and scrolls to it. */
  function reveal(editor: monaco.editor.IStandaloneCodeEditor, line: number, name?: string): void {
    const model = editor.getModel();
    if (!model) return;
    const lineNum = Math.max(1, Math.min(line + 1, model.getLineCount()));
    const text = model.getLineContent(lineNum);
    const column = name === undefined ? -1 : text.indexOf(name);
    const startCol = column === -1 ? 1 : column + 1;
    const endCol = column === -1 ? 1 : startCol + (name?.length ?? 0);
    const range = { startLineNumber: lineNum, startColumn: startCol, endLineNumber: lineNum, endColumn: endCol };
    editor.setSelection(range);
    editor.revealRangeInCenterIfOutsideViewport(range);
    editor.focus();
  }

  createEffect(
    () => [props.focus, props.focusAt] as const,
    ([wanted]) => {
      const found = untrack(surface)?.defs.find((d) => d.name === wanted);
      if (found !== undefined) jump(found.line, found.name);
      else setSection("code");
    },
  );

  let loadEpoch = 0;
  let lastModuleIdentity = "";
  createEffect(
    () => [props.chain, props.name, effectiveVersion()] as const,
    ([chain, name]) => {
      const epoch = ++loadEpoch;
      const identity = `${String(chain)}/${name}`;
      const isInitialForModule = identity !== lastModuleIdentity;
      lastModuleIdentity = identity;
      setFailure(undefined);
      void (async () => {
        const found = await props.surface(chain, name);
        if (epoch !== loadEpoch) return;
        if (found === undefined) setFailure(`Chain ${String(chain)} has no module ${name}.`);
        setSurface(found);
        const latestCode = await props.code(chain, name);
        if (epoch !== loadEpoch) return;
        setCode(latestCode);
        // Only jump to focus/rerun on initial load of this module — never yank
        // the user away from Tables or Functions when a new transaction mines!
        if (isInitialForModule) {
          const wanted = untrack(() => props.focus);
          const focus = found?.defs.find((d) => d.name === wanted);
          const rerun = untrack(() => props.rerun);
          if (focus !== undefined) jump(focus.line, focus.name);
          else if (rerun !== undefined) refill(rerun, found);
        }
        // Keep a live total row count across all tables so the Tables tab badge updates on every tx.
        const tableDefs = (found?.defs ?? []).filter((d) => groupOf(d) === "tables");
        if (tableDefs.length > 0) {
          const counts = await Promise.all(
            tableDefs.map(async (t) => {
              const res = await props.rows(chain, name, t.name, 0, 1);
              return "error" in res ? null : res.total;
            }),
          );
          if (epoch !== loadEpoch) return;
          const valid = counts.filter((c): c is number => c !== null);
          setTotalTableRows(valid.length > 0 ? valid.reduce((a, b) => a + b, 0) : null);
        } else {
          setTotalTableRows(null);
        }
        const chainList = untrack(() => props.chains);
        const hashPairs = await Promise.all(
          chainList.map(async (at) => [at, await props.hash(at, name)] as const),
        );
        const next = new Map<number, string | undefined>(hashPairs);
        if (epoch !== loadEpoch) return;
        setHashes(next);
        const governance = found?.governance;
        if (governance !== null && governance !== undefined && "keyset" in governance) {
          const keys = success(
            await props.read(chain, `(describe-keyset ${literal(governance.keyset)})`),
          );
          if (epoch !== loadEpoch) return;
          const set = keys as { pred?: string; keys?: string[] } | undefined;
          setKeyset(
            set?.keys === undefined ? undefined : `${set.pred ?? ""} of ${set.keys.join(", ")}`,
          );
        }
        setLastSyncedAt(new Date().toLocaleTimeString());
      })();
    },
  );

  function defs(group: DefGroup): SurfaceDef[] {
    return (surface()?.defs ?? []).filter((d) => groupOf(d) === group);
  }

  const groups: DefGroup[] = [
    "functions",
    "capabilities",
    "pacts",
    "tables",
    "schemas",
    "constants",
  ];

  function tabs() {
    return [
      { id: "code", label: "Code" },
      { id: "overview", label: "Overview" },
      ...groups
        .filter((g) => defs(g).length > 0)
        .map((g) => ({
          id: g,
          label: GROUP_LABELS[g],
          count: g === "tables" && totalTableRows() !== null ? totalTableRows()! : defs(g).length,
        })),
      { id: "compare", label: "Compare" },
    ];
  }

  function chainsText(): DescriptionItem["details"] {
    const own = hashes().get(props.chain);
    return (
      <Inline gap={2}>
        <For each={[...hashes()]}>
          {([at, hash]) => (
            <Inline gap={1}>
              <StatusIcon
                kind={hash === undefined ? "skipped" : hash === own ? "success" : "warning"}
                label={
                  hash === undefined
                    ? `Not on chain ${String(at)}`
                    : hash === own
                      ? `Same on chain ${String(at)}`
                      : `Differs on chain ${String(at)}`
                }
              />
              <Text as="span" size="xs">{`Chain ${String(at)}`}</Text>
            </Inline>
          )}
        </For>
      </Inline>
    );
  }

  function overview(found: Described): DescriptionItem[] {
    const governance = found.governance;
    const items: DescriptionItem[] = [
      {
        id: "hash",
        term: "Hash",
        details: <Code>{found.hash}</Code>,
        action: <CopyButton value={found.hash} label="Copy hash" size="icon-sm" variant="ghost" />,
      },
      {
        id: "governance",
        term: "Governance",
        details:
          governance === null
            ? found.interface
              ? "An interface has no governance"
              : "Not known"
            : "keyset" in governance
              ? `Keyset ${governance.keyset}${keyset() === undefined ? "" : `: ${keyset() ?? ""}`}`
              : `Capability ${governance.capability}`,
      },
      { id: "chains", term: "Chains", details: chainsText() },
    ];
    if (found.implements.length > 0) {
      items.push({ id: "implements", term: "Implements", details: links(found.implements) });
    }
    if (found.uses.length > 0) items.push({ id: "uses", term: "Uses", details: links(found.uses) });
    if (found.docs !== null) items.push({ id: "docs", term: "Docs", details: found.docs });
    if (!found.checked) {
      items.push({
        id: "checked",
        term: "Types",
        details: "Not checked: a module it needs is not on this chain.",
      });
    }
    return items;
  }

  function links(names: readonly string[]) {
    return (
      <Inline gap={1}>
        <For each={[...names]}>
          {(name) => (
            <Button size="sm" variant="link" onPress={() => props.onOpenModule(name)}>
              {name}
            </Button>
          )}
        </For>
      </Inline>
    );
  }

  /** A function list beside the chosen function's call form. */
  function callable(group: DefGroup) {
    const current = (): SurfaceDef | undefined => {
      const all = defs(group);
      return all.find((d) => d.name === chosen()) ?? all[0];
    };
    return (
      <ResizablePanelGroup orientation="horizontal" autoSaveId="pact-playground-module-call">
        <ResizablePanel id="module-call-list" defaultSize={36} minSize="12rem">
          <div class={shell.view}>
            <div class={shell.scroll}>{members(group, () => current()?.name)}</div>
          </div>
        </ResizablePanel>
        <ResizableHandle />
        <ResizablePanel id="module-call-form" defaultSize={64} minSize="18rem">
          <div class={shell.view}>
            <div class={shell.scroll}>
              <For
                each={current() === undefined ? [] : [current()]}
                keyed={(d) => `${d?.name ?? ""}@${String(initial()?.at ?? 0)}`}
              >
                {(def) => (
                  <Show when={def()}>
                    {(d) => (
                      <CallForm
                        chain={props.chain}
                        module={props.name}
                        def={d()}
                        caps={offeredCaps()}
                        accounts={props.accounts}
                        account={props.account}
                        initial={
                          untrack(initial)?.request.function === d().name
                            ? untrack(initial)?.request
                            : undefined
                        }
                        watched={watches().has(d().name)}
                        call={props.call}
                        onWatch={(request) => watch(d().name, request)}
                        onShowTransaction={props.onShowTransaction}
                        onShowInCode={() => jump(d().line, d().name)}
                      />
                    )}
                  </Show>
                )}
              </For>
            </div>
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>
    );
  }

  function members(group: DefGroup, selected?: () => string | undefined) {
    const choosing = group === "functions" || group === "pacts";
    return (
      <List
        aria-label={GROUP_LABELS[group]}
        items={defs(group)}
        getKey={(d: SurfaceDef) => d.name}
        getTextValue={(d: SurfaceDef) => d.name}
        selectionMode={choosing ? "single" : "none"}
        disallowEmptySelection={choosing}
        selectedKeys={[selected?.()].filter((k) => k !== undefined)}
        onSelectionChange={(keys) => {
          if (keys === "all") return;
          const key = [...keys][0];
          if (key !== undefined) {
            setInitial(undefined);
            setChosen(String(key));
          }
        }}
        divided
      >
        {(d: SurfaceDef) => (
          <ListItem
            size="sm"
            title={<Code>{d.name}</Code>}
            description={
              <span>
                <Text as="span" size="xs" mono>
                  {d.head}
                </Text>
                <Show when={d.inferred !== null && d.kind !== "defschema"}>
                  <Text as="span" size="xs" color="muted" mono>
                    {` inferred ${d.inferred ?? ""}`}
                  </Text>
                </Show>
                <Show when={d.docs}>
                  {(docs) => (
                    <Text as="span" size="xs" color="muted">
                      {` ${docs()}`}
                    </Text>
                  )}
                </Show>
              </span>
            }
            meta={group === "capabilities" ? capabilityKind(d) : undefined}
            actions={
              <IconButton
                label={`Show ${d.name} in the code`}
                size="sm"
                onPress={() => jump(d.line, d.name)}
              >
                <FileCode />
              </IconButton>
            }
          />
        )}
      </List>
    );
  }

  return (
    <div class={shell.view}>
      <div class={shell.section}>
        <Inline gap={2} justify="between">
          <Inline gap={2}>
            <Heading level={2} size="sm">
              {props.name}
            </Heading>
            <Badge variant="secondary">
              {`${surface()?.interface === true ? "Interface" : "Module"} · Chain ${String(props.chain)}`}
            </Badge>
            <Show when={lastSyncedAt() !== ""}>
              <Text as="span" size="xs" color="muted" title={`Live-synced at ${lastSyncedAt()}`}>
                {`Live · ${lastSyncedAt()}`}
              </Text>
            </Show>
          </Inline>
          <Inline gap={1}>
            <Show when={props.onOpenChain !== undefined && [...hashes().values()].filter(Boolean).length > 1}>
              <select
                aria-label="Inspect module on chain"
                value={String(props.chain)}
                onChange={(e) => props.onOpenChain?.(Number(e.currentTarget.value))}
                style={{
                  height: "1.75rem",
                  padding: "0 0.5rem",
                  "border-radius": "var(--radius)",
                  border: "1px solid var(--border)",
                  "background-color": "var(--secondary)",
                  color: "var(--secondary-foreground)",
                  "font-size": "0.75rem",
                  "font-family": "inherit",
                  cursor: "pointer",
                }}
              >
                <For each={[...hashes()].filter(([, h]) => h !== undefined)}>
                  {([at]) => <option value={String(at)}>{`Chain ${String(at)}`}</option>}
                </For>
              </select>
            </Show>
            <IconButton
              label="Refresh contract state"
              size="sm"
              onPress={() => setManualTick((n) => n + 1)}
            >
              <RefreshCw />
            </IconButton>
            <IconButton
              label="Open in an editor tab"
              size="sm"
              onPress={() => props.onOpenSource(undefined)}
            >
              <SquareArrowOutUpRight />
            </IconButton>
            <CopyButton value={props.name} label="Copy name" size="sm" variant="ghost">
              Copy name
            </CopyButton>
          </Inline>
        </Inline>
        <Show when={watched().size > 0}>
          <DescriptionList
            aria-label="Watched reads"
            density="compact"
            items={[...watched()].map(([name, w]) => ({
              id: name,
              term: <Code>{w.code}</Code>,
              details:
                w.error === null ? (
                  <Code>{w.value ?? ""}</Code>
                ) : (
                  <Text as="span" size="xs" color="danger">
                    {w.error}
                  </Text>
                ),
              action: (
                <IconButton
                  label={`Stop watching ${name}`}
                  size="sm"
                  variant="ghost"
                  onPress={() => watch(name, watches().get(name) as CallRequest)}
                >
                  <EyeOff />
                </IconButton>
              ),
            }))}
          />
        </Show>
      </div>
      <Show
        when={surface()}
        fallback={
          <div class={place.padded}>
            <EmptyState
              placement="section"
              heading={failure() === undefined ? "Reading the module" : "No such module"}
              description={failure() ?? "Its code, types and tables come from the chain."}
            />
          </div>
        }
      >
        {(found) => (
          <ResponsiveTabs
            aria-label={`${props.name} sections`}
            fill
            keepMounted
            selectedKey={section()}
            onSelectionChange={(id) => setSection(id as Section)}
            items={tabs()}
          >
            {(tab) => (
              <div class={shell.scroll}>
                {tab.id === "code" ? (
                  <CodeView
                    code={code()}
                    name={props.name}
                    uri={props.uri}
                    lsp={props.lsp}
                    symbols={props.symbols}
                    onEditor={(given) => {
                      view = given;
                      if (pending === undefined) {
                        // Opening a module lands in its code.
                        given.focus();
                      } else {
                        const { line, name } = pending;
                        pending = undefined;
                        reveal(given, line, name);
                      }
                      return () => {
                        view = undefined;
                      };
                    }}
                    onJump={(line, name) => jump(line, name)}
                  />
                ) : tab.id === "overview" ? (
                  <div class={place.padded}>
                    <DescriptionList
                      aria-label="Facts"
                      density="compact"
                      items={overview(found())}
                    />
                  </div>
                ) : tab.id === "tables" ? (
                  <Tables
                    chain={props.chain}
                    module={props.name}
                    version={effectiveVersion()}
                    tables={defs("tables")}
                    schemas={defs("schemas")}
                    rows={props.rows}
                    onRefresh={() => setManualTick((n) => n + 1)}
                  />
                ) : tab.id === "compare" ? (
                  <Compare {...props} version={effectiveVersion()} shown={section() === "compare"} />
                ) : tab.id === "functions" || tab.id === "pacts" ? (
                  callable(tab.id)
                ) : (
                  members(tab.id as DefGroup)
                )}
              </div>
            )}
          </ResponsiveTabs>
        )}
      </Show>
    </div>
  );
}

interface CodeViewProps {
  code: string | undefined;
  name: string;
  uri: string;
  lsp: MonacoLanguageClient;
  symbols: () => readonly DocumentSymbol[] | undefined;
  onEditor: (editor: monaco.editor.IStandaloneCodeEditor) => () => void;
  onJump: (line: number, name: string) => void;
}

/** The language server's kinds as the outline's glyphs. */
function symbolIcon(kind: number) {
  switch (kind) {
    case 12:
      return <SquareFunction />;
    case 24:
      return <Zap />;
    case 6:
      return <Workflow />;
    case 19:
      return <Table />;
    case 23:
      return <Braces />;
    case 14:
      return <Hash />;
    case 11:
      return <Component />;
    default:
      return <Box />;
  }
}

function outlineNodes(symbols: readonly DocumentSymbol[], parent = ""): TreeNode[] {
  return symbols.map((s) => {
    const id = `${parent}/${s.name}@${String(s.selectionRange.start.line)}`;
    return {
      id,
      label: s.name,
      icon: symbolIcon(s.kind),
      children:
        s.children === undefined || s.children.length === 0 || s.kind === 23
          ? undefined
          : outlineNodes(s.children, id),
    };
  });
}

/** The module's code as the chain holds it, read-only, with its outline beside it. */
function CodeView(props: CodeViewProps) {
  const nodes = createMemo(() => outlineNodes(props.symbols() ?? []));
  /** The outline's modules the reader folded; every other one is open. */
  const [closed, setClosed] = createSignal<ReadonlySet<string>>(new Set());
  function choose(id: string): void {
    const at = id.lastIndexOf("@");
    const line = Number(id.slice(at + 1));
    const name = id.slice(id.lastIndexOf("/") + 1, at);
    props.onJump(line, name);
  }
  return (
    <ResizablePanelGroup orientation="horizontal" autoSaveId="pact-playground-module-code">
      <ResizablePanel id="module-code" defaultSize={76} minSize={40}>
        <Show
          when={props.code !== undefined}
          fallback={
            <div class={place.padded}>
              <Text as="span" size="xs" color="muted">
                Reading the code from the chain
              </Text>
            </div>
          }
        >
          <MonacoEditor
            label={`${props.name}, read-only`}
            language="pact"
            uri={props.uri}
            lsp={props.lsp}
            value={props.code ?? ""}
            readOnly
            onEditor={props.onEditor}
            class={place.fill}
            flush
            lineNumbers
            folding
            minHeight="100%"
            maxHeight="100%"
          />
        </Show>
      </ResizablePanel>
      <ResizableHandle />
      <ResizablePanel id="module-outline" defaultSize={24} minSize="10rem">
        <div class={shell.view}>
          <div class={viewHeader.header}>
            <span class={viewHeader.title}>Outline</span>
          </div>
          <div class={shell.scroll}>
            <TreeView
              aria-label={`Outline of ${props.name}`}
              items={nodes()}
              selectionMode="single"
              expandedKeys={nodes()
                .map((n) => n.id)
                .filter((id) => !closed().has(id))}
              onExpandedChange={(keys) => {
                setClosed(
                  new Set(
                    nodes()
                      .map((n) => n.id)
                      .filter((id) => !keys.has(id)),
                  ),
                );
              }}
              onSelectionChange={(keys) => {
                if (keys === "all") return;
                const key = [...keys][0];
                if (key !== undefined) choose(String(key));
              }}
            />
          </div>
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}

interface TablesProps {
  chain: number;
  module: string;
  version: number;
  tables: SurfaceDef[];
  schemas: SurfaceDef[];
  rows: ModulePageProps["rows"];
  onRefresh: () => void;
}

/**
 * A module's tables, and the chosen one's rows a page at a time, read live from
 * the chain's own database. Refreshes automatically on every transaction,
 * highlights newly added or modified rows, and supports filtering and row
 * inspection.
 */
function Tables(props: TablesProps) {
  const [table, setTable] = createSignal<string | undefined>(props.tables[0]?.name);
  const [page, setPage] = createSignal(0);
  const [filter, setFilter] = createSignal("");
  const [found, setFound] = createSignal<{ total: number; rows: Row[] }>({ total: 0, rows: [] });
  const [tableCounts, setTableCounts] = createSignal<ReadonlyMap<string, number>>(new Map());
  const [changedKeys, setChangedKeys] = createSignal<ReadonlyMap<string, "new" | "updated">>(
    new Map(),
  );
  const [selectedRowKey, setSelectedRowKey] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [failure, setFailure] = createSignal<string | undefined>();

  // Keep selected table valid if a redeploy adds/renames tables.
  createEffect(
    () => props.tables,
    (list) => {
      const current = untrack(table);
      if (list.length === 0) setTable(undefined);
      else if (current === undefined || !list.some((t) => t.name === current)) {
        setTable(list[0]?.name);
        setPage(0);
      }
    },
  );

  // Derive columns from both the declared Pact schema (normalizing `{schema}` /
  // `table:{schema}` / qualified names) AND any keys observed on actual rows.
  const fields = createMemo(() => {
    const rawType = props.tables.find((t) => t.name === table())?.type ?? "";
    const cleanSchema = rawType
      .replace(/^table:/i, "")
      .replace(/^object/i, "")
      .replace(/^\{|\}$/g, "")
      .trim();
    const shortSchema = cleanSchema.split(".").at(-1) ?? cleanSchema;
    const schemaDef = props.schemas.find(
      (s) => s.name === cleanSchema || s.name === shortSchema,
    );
    const cols: string[] = [...(schemaDef?.params.map((p) => p.name) ?? [])];
    for (const row of found().rows) {
      for (const k of Object.keys(row.values)) {
        if (!cols.includes(k)) cols.push(k);
      }
    }
    return cols;
  });

  // Track previous row snapshots per (chain, module, table) so new/changed rows
  // flash with a "New" / "Updated" badge after a transaction executes.
  const snapshots = new Map<string, Map<string, string>>();
  let clearBadgeTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => {
    if (clearBadgeTimer !== undefined) clearTimeout(clearBadgeTimer);
  });

  let rowsEpoch = 0;
  createEffect(
    () => [table(), page(), props.chain, props.module, props.version] as const,
    ([name, at, chain, module]) => {
      if (name === undefined) return;
      const epoch = ++rowsEpoch;
      setLoading(true);
      void (async () => {
        const result = await props.rows(chain, module, name, at * PAGE, PAGE);
        if (epoch !== rowsEpoch) return;
        setLoading(false);
        if ("error" in result) {
          setFailure(result.error);
          setFound({ total: 0, rows: [] });
          return;
        }
        setFailure(undefined);
        const nextRows: Row[] = result.rows.map((row) => ({ key: row.key, values: row.fields }));

        // Diff against previous snapshot for this table to highlight live mutations.
        const snapKey = `${String(chain)}/${module}/${name}@${String(at)}`;
        const prev = snapshots.get(snapKey);
        const nextSnap = new Map(nextRows.map((r) => [r.key, JSON.stringify(r.values)]));
        if (prev !== undefined) {
          const diff = new Map<string, "new" | "updated">();
          for (const [k, serialized] of nextSnap) {
            const before = prev.get(k);
            if (before === undefined) diff.set(k, "new");
            else if (before !== serialized) diff.set(k, "updated");
          }
          if (diff.size > 0) {
            setChangedKeys(diff);
            if (clearBadgeTimer !== undefined) clearTimeout(clearBadgeTimer);
            clearBadgeTimer = setTimeout(() => setChangedKeys(new Map()), 5000);
          }
        }
        snapshots.set(snapKey, nextSnap);

        setFound({ total: result.total, rows: nextRows });
        setTableCounts((prevCounts) => {
          const updated = new Map(prevCounts);
          updated.set(name, result.total);
          return updated;
        });

        // Also refresh counts for sibling tables so every pill stays accurate.
        const others = untrack(() => props.tables).filter((t) => t.name !== name);
        if (others.length > 0) {
          const entries = await Promise.all(
            others.map(async (t) => {
              const r = await props.rows(chain, module, t.name, 0, 1);
              return [t.name, "error" in r ? undefined : r.total] as const;
            }),
          );
          if (epoch !== rowsEpoch) return;
          setTableCounts((prevCounts) => {
            const updated = new Map(prevCounts);
            for (const [tName, count] of entries) {
              if (count !== undefined) updated.set(tName, count);
            }
            return updated;
          });
        }
      })();
    },
  );

  const visibleRows = createMemo(() => {
    const q = filter().trim().toLocaleLowerCase();
    if (q === "") return found().rows;
    return found().rows.filter((row) => {
      if (row.key.toLocaleLowerCase().includes(q)) return true;
      return Object.values(row.values).some((v) => v.toLocaleLowerCase().includes(q));
    });
  });

  const inspectedRow = createMemo(() => {
    const k = selectedRowKey();
    if (k === null) return undefined;
    return found().rows.find((r) => r.key === k);
  });

  function columns(): DataTableColumn<Row>[] {
    return [
      {
        id: "key",
        header: "Key",
        accessorFn: (row: Row) => row.key,
        cell: (info) => {
          const row = info.row.original;
          const badge = changedKeys().get(row.key);
          return (
            <Inline gap={1.5}>
              <Code>{row.key}</Code>
              <Show when={badge !== undefined}>
                <Badge variant={badge === "new" ? "default" : "secondary"}>
                  {badge === "new" ? "New" : "Updated"}
                </Badge>
              </Show>
            </Inline>
          );
        },
        width: "minmax(10rem, 1fr)",
      },
      ...fields().map((field): DataTableColumn<Row> => ({
        id: field,
        header: field,
        accessorFn: (row: Row) => row.values[field] ?? "",
        width: "minmax(8rem, 1fr)",
      })),
    ];
  }

  return (
    <div class={shell.section}>
      <Inline gap={2} justify="between">
        <Inline gap={1}>
          <For each={props.tables}>
            {(t) => {
              const count = () => tableCounts().get(t.name);
              return (
                <Button
                  size="sm"
                  variant={t.name === table() ? "secondary" : "ghost"}
                  onPress={() => {
                    setTable(t.name);
                    setPage(0);
                    setSelectedRowKey(null);
                  }}
                >
                  <span>{t.name}</span>
                  <Show when={count() !== undefined}>
                    <Badge variant="outline">{String(count() ?? 0)}</Badge>
                  </Show>
                </Button>
              );
            }}
          </For>
          <Text as="span" size="xs" color="muted" numeric>
            {loading()
              ? "Updating…"
              : `${String(found().total)} ${found().total === 1 ? "row" : "rows"}`}
          </Text>
        </Inline>
        <Inline gap={1.5}>
          <Input
            aria-label="Filter table rows"
            size="sm"
            placeholder="Filter rows…"
            value={filter()}
            onInput={(e: Event) => setFilter((e.currentTarget as HTMLInputElement).value)}
          />
          <IconButton label="Refresh table rows" size="sm" onPress={props.onRefresh}>
            <RefreshCw />
          </IconButton>
        </Inline>
      </Inline>

      <Show
        when={failure() === undefined}
        fallback={
          <EmptyState placement="section" heading="The rows did not read" description={failure()} />
        }
      >
        <DataTable
          label={`Rows of ${props.module}.${table() ?? ""}`}
          density="compact"
          data={visibleRows()}
          getRowId={(row) => row.key}
          columns={columns()}
          selectionMode="single"
          selectedKeys={new Set(selectedRowKey() === null ? [] : [selectedRowKey()!])}
          onSelectionChange={(keys) => {
            const next = [...keys][0] ?? null;
            setSelectedRowKey((prev) => (prev === next ? null : next));
          }}
          empty={filter().trim() !== "" ? "No rows match that filter" : "No rows yet"}
          pagination={{
            pageSize: PAGE,
            pageIndex: page(),
            onPageIndexChange: setPage,
            pageCount: Math.max(1, Math.ceil(found().total / PAGE)),
          }}
        />
      </Show>

      <Show when={inspectedRow()}>
        {(row) => (
          <div
            style={{
              padding: "calc(var(--spacing) * 2.5)",
              "border-radius": "var(--radius)",
              border: "1px solid var(--border)",
              "background-color": "var(--sunken)",
            }}
          >
            <Inline gap={2} justify="between">
              <Inline gap={1.5}>
                <Text as="span" size="xs" weight="strong">
                  Row details
                </Text>
                <Code>{row().key}</Code>
              </Inline>
              <CopyButton
                value={JSON.stringify({ key: row().key, ...row().values }, null, 2)}
                label="Copy row JSON"
                size="xs"
                variant="ghost"
              >
                Copy JSON
              </CopyButton>
            </Inline>
            <DescriptionList
              aria-label={`Row ${row().key} values`}
              density="compact"
              items={Object.entries(row().values).map(([k, v]) => ({
                id: k,
                term: k,
                details: <Code>{v}</Code>,
              }))}
            />
          </div>
        )}
      </Show>
    </div>
  );
}

/** The chain's code beside the workspace's, and what a deploy would make of the difference. */
/** The page's props, and whether the comparison is the section shown. */
interface CompareProps extends ModulePageProps {
  shown: boolean;
}

function Compare(props: CompareProps) {
  const [chainCode, setChainCode] = createSignal<string | undefined>();
  const [copy, setCopy] = createSignal<WorkspaceCopy | undefined>();
  const [outcome, setOutcome] = createSignal<DeployOutcome | undefined>();
  const [ready, setReady] = createSignal(false);

  let compareEpoch = 0;
  let compareTimer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    () => [props.chain, props.name, props.shown, props.revision, props.version] as const,
    ([chain, name, shown]) => {
      if (compareTimer !== undefined) {
        clearTimeout(compareTimer);
        compareTimer = undefined;
      }
      if (!shown) return;
      const epoch = ++compareEpoch;
      compareTimer = setTimeout(() => {
        compareTimer = undefined;
        void (async () => {
          const code = await props.code(chain, name);
          if (epoch !== compareEpoch) return;
          setChainCode(code);
          const found = await props.workspace();
          if (epoch !== compareEpoch) return;
          setCopy(found);
          const planned = found === undefined ? undefined : await props.planned(found.path, chain);
          if (epoch !== compareEpoch) return;
          setOutcome(planned);
          setReady(true);
        })();
      }, 200);
    },
  );

  return (
    <Show
      when={copy()}
      fallback={
        <div class={place.padded}>
          <EmptyState
            placement="section"
            heading={ready() ? "Not in the workspace" : "Reading the workspace"}
            description="Compare needs a workspace file that defines this module."
          />
        </div>
      }
    >
      {(file) => (
        <div class={shell.section}>
          <Show when={outcome()}>
            {(o) => (
              <Inline gap={2}>
                <StatusIcon kind={outcomeLook(o()).kind} />
                <Text as="span" size="sm" weight="medium">
                  {`A deploy of ${file().path}: ${outcomeLook(o()).label}`}
                </Text>
                <Text as="span" size="xs" color="muted">
                  {o().detail}
                </Text>
              </Inline>
            )}
          </Show>
          <MonacoDiff
            original={chainCode() ?? ""}
            modified={file().text}
            language="pact"
            sideBySide
            readOnly
            label={`Compare ${props.name} on chain ${String(props.chain)} with ${file().path}`}
            minHeight="24rem"
          />
        </div>
      )}
    </Show>
  );
}
