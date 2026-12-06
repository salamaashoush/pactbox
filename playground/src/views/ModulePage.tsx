import {
  Button,
  Code,
  CopyButton,
  DataTable,
  type DataTableColumn,
  type DescriptionItem,
  EmptyState,
  IconButton,
  Inline,
  Input,
  type InspectedValue,
  StatusIcon,
  Text,
  type TreeNode,
  TreeView,
  ValueInspector,
} from "@barqjs/arc";
import {
  Pane,
  type SymbolMember,
  SymbolPage,
  type SymbolSection,
} from "@barqjs/arc-workbench";
import { MonacoDiff, MonacoEditor, type MonacoLanguageClient, type monaco } from "@barqjs/arc-monaco";
import { For, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Braces } from "@barqjs/lucide/icons/braces";
import { Component } from "@barqjs/lucide/icons/component";
import { EyeOff } from "@barqjs/lucide/icons/eye-off";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Hash } from "@barqjs/lucide/icons/hash";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { SquareArrowOutUpRight } from "@barqjs/lucide/icons/square-arrow-out-up-right";
import { SquareFunction } from "@barqjs/lucide/icons/square-function";
import { Table } from "@barqjs/lucide/icons/table";
import { Workflow } from "@barqjs/lucide/icons/workflow";
import { Zap } from "@barqjs/lucide/icons/zap";
import { place } from "@barqjs/arc/style";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";

import { outcomeLook } from "../pact/deploy.ts";
import { type DefGroup, GROUP_LABELS, capabilityKind, groupOf } from "../pact/modules.ts";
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
  read: (chain: number, code: string, data?: Readonly<Record<string, string | readonly string[]>>) => Promise<ChainResult>;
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
  /** Opens this same module on another chain it is deployed on. */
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

const PAGE = 20;

const GROUPS: readonly DefGroup[] = [
  "functions",
  "capabilities",
  "pacts",
  "tables",
  "schemas",
  "constants",
];

/** What a read answered, when it succeeded. */
function success(result: ChainResult): unknown {
  if ("error" in result) return undefined;
  const outcome = result.result as { status?: string; data?: unknown } | undefined;
  return outcome?.status === "success" ? outcome.data : undefined;
}

interface Watched {
  code: string;
  value: string | null;
  error: string | null;
}

/**
 * A module as a chain holds it, on `SymbolPage`: its facts, its code with
 * an outline, its members by kind with their declared and inferred types, a
 * call form beside each function, its tables' rows, and how the workspace's
 * copy differs.
 */
export function ModulePage(props: ModulePageProps) {
  const [surface, setSurface] = createSignal<Described | undefined>();
  const [failure, setFailure] = createSignal<string | undefined>();
  const [hashes, setHashes] = createSignal<ReadonlyMap<number, string | undefined>>(new Map());
  const [keyset, setKeyset] = createSignal<string | undefined>();
  const [section, setSection] = createSignal("code");
  const [member, setMember] = createSignal<string | undefined>();
  const [code, setCode] = createSignal<string | undefined>();
  const [manualTick, setManualTick] = createSignal(0);
  const [tableRows, setTableRows] = createSignal<ReadonlyMap<string, number>>(new Map());
  const [readAt, setReadAt] = createSignal("");
  const effectiveVersion = () => props.version + manualTick();
  /** A recorded call the chosen function's form starts from. */
  const [initial, setInitial] = createSignal<{ request: CallRequest; at: number } | undefined>();
  /** Reads rerun after every change to the network, by function. */
  const [watches, setWatches] = createSignal<ReadonlyMap<string, CallRequest>>(new Map());
  const [watched, setWatched] = createSignal<ReadonlyMap<string, Watched>>(new Map());

  /** Shows a recorded call's function with its form filled as the call was. */
  function refill(rerun: { request: CallRequest; at: number }, found: Described | undefined): void {
    const def = found?.defs.find((d) => d.name === rerun.request.function);
    if (def === undefined) return;
    setInitial(rerun);
    setMember(def.name);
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
    const range = {
      startLineNumber: lineNum,
      startColumn: startCol,
      endLineNumber: lineNum,
      endColumn: endCol,
    };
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
  let lastModule = "";
  createEffect(
    () => [props.chain, props.name, effectiveVersion()] as const,
    ([chain, name]) => {
      const epoch = ++loadEpoch;
      const identity = `${String(chain)}/${name}`;
      const first = identity !== lastModule;
      lastModule = identity;
      setFailure(undefined);
      void (async () => {
        const found = await props.surface(chain, name);
        if (epoch !== loadEpoch) return;
        if (found === undefined) setFailure(`Chain ${String(chain)} has no module ${name}.`);
        setSurface(found);
        const latest = await props.code(chain, name);
        if (epoch !== loadEpoch) return;
        setCode(latest);
        // A transaction mined while the page is open must not move the reader.
        if (first) {
          const focus = found?.defs.find((d) => d.name === untrack(() => props.focus));
          const rerun = untrack(() => props.rerun);
          if (focus !== undefined) jump(focus.line, focus.name);
          else if (rerun !== undefined) refill(rerun, found);
        }
        const tables = (found?.defs ?? []).filter((d) => groupOf(d) === "tables");
        const counts = await Promise.all(
          tables.map(async (t) => {
            const res = await props.rows(chain, name, t.name, 0, 1);
            return [t.name, "error" in res ? undefined : res.total] as const;
          }),
        );
        if (epoch !== loadEpoch) return;
        setTableRows(
          new Map(counts.flatMap(([table, total]) => (total === undefined ? [] : [[table, total]]))),
        );
        const hashPairs = await Promise.all(
          untrack(() => props.chains).map(async (at) => [at, await props.hash(at, name)] as const),
        );
        if (epoch !== loadEpoch) return;
        setHashes(new Map(hashPairs));
        const governance = found?.governance;
        if (governance !== null && governance !== undefined && "keyset" in governance) {
          const keys = success(
            await props.read(chain, '(describe-keyset (read-string "k"))', { k: governance.keyset }),
          );
          if (epoch !== loadEpoch) return;
          const set = keys as { pred?: string; keys?: string[] } | undefined;
          setKeyset(
            set?.keys === undefined ? undefined : `${set.pred ?? ""} of ${set.keys.join(", ")}`,
          );
        }
        setReadAt(new Date().toLocaleTimeString());
      })();
    },
  );

  function defs(group: DefGroup): SurfaceDef[] {
    return (surface()?.defs ?? []).filter((d) => groupOf(d) === group);
  }

  function chainsText() {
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

  const facts = createMemo((): DescriptionItem[] => {
    const found = surface();
    if (found === undefined) return [];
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
  });

  const pinned = createMemo((): DescriptionItem[] =>
    [...watched()].map(([name, w]) => ({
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
    })),
  );

  function showInCode(d: SurfaceDef) {
    return (
      <IconButton label={`Show ${d.name} in the code`} size="sm" onPress={() => jump(d.line, d.name)}>
        <FileCode />
      </IconButton>
    );
  }

  function members(group: DefGroup): SymbolMember[] {
    return defs(group).map((d) => ({
      id: d.name,
      name: d.name,
      signature: d.signature ?? d.head,
      ...(d.docs === null ? {} : { doc: d.docs }),
      ...(group === "capabilities" ? { description: capabilityKind(d) } : {}),
      ...(group === "tables" && tableRows().has(d.name)
        ? { description: rowCount(tableRows().get(d.name) ?? 0) }
        : {}),
      actions: group === "functions" || group === "pacts" ? undefined : showInCode(d),
      ...(group === "functions" || group === "pacts"
        ? { body: () => callForm(d) }
        : group === "tables"
          ? {
              body: () => (
                <TableRows
                  chain={props.chain}
                  module={props.name}
                  table={d}
                  schemas={defs("schemas")}
                  version={effectiveVersion()}
                  rows={props.rows}
                  onRefresh={() => setManualTick((n) => n + 1)}
                />
              ),
            }
          : {}),
    }));
  }

  /** A function's call form, filled again when a recorded call of it asks. */
  function callForm(d: SurfaceDef) {
    return (
      <For each={[initial()?.at ?? 0]} keyed>
        {() => (
          <CallForm
            chain={props.chain}
            module={props.name}
            def={d}
            caps={offeredCaps()}
            accounts={props.accounts}
            account={props.account}
            initial={
              untrack(initial)?.request.function === d.name ? untrack(initial)?.request : undefined
            }
            watched={watches().has(d.name)}
            call={props.call}
            onWatch={(request) => watch(d.name, request)}
            onShowTransaction={props.onShowTransaction}
            onShowInCode={() => jump(d.line, d.name)}
          />
        )}
      </For>
    );
  }

  const sections = createMemo((): SymbolSection[] => [
      {
        id: "code",
        label: "Code",
        content: () => (
          <CodeView
            code={code()}
            name={props.name}
            uri={props.uri}
            lsp={props.lsp}
            symbols={props.symbols}
            onEditor={(given) => {
              view = given;
              if (pending !== undefined) {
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
        ),
      },
      ...GROUPS.filter((g) => defs(g).length > 0).map(
        (g): SymbolSection => ({ id: g, label: GROUP_LABELS[g], members: members(g) }),
      ),
      {
        id: "compare",
        label: "Compare",
        content: () => (
          <Compare {...props} version={effectiveVersion()} shown={section() === "compare"} />
        ),
      },
  ]);

  return (
    <SymbolPage
      title={props.name}
      icon={surface()?.interface === true ? <Component /> : <Box />}
      meta={[
        surface()?.interface === true ? "Interface" : "Module",
        `Chain ${String(props.chain)}`,
        readAt() === "" ? undefined : `Read at ${readAt()}`,
      ]}
      actions={
        <>
          <Show
            when={
              props.onOpenChain !== undefined && [...hashes().values()].filter(Boolean).length > 1
            }
          >
            <NativeSelect
              aria-label="Show the module on chain"
              size="sm"
              value={String(props.chain)}
              onChange={(e: Event) =>
                props.onOpenChain?.(Number((e.currentTarget as HTMLSelectElement).value))
              }
            >
              <For each={[...hashes()].filter(([, h]) => h !== undefined)}>
                {([at]) => (
                  <NativeSelectOption value={String(at)}>{`Chain ${String(at)}`}</NativeSelectOption>
                )}
              </For>
            </NativeSelect>
          </Show>
          <IconButton label="Read it again" size="sm" onPress={() => setManualTick((n) => n + 1)}>
            <RefreshCw />
          </IconButton>
          <IconButton
            label="Open its code in an editor tab"
            size="sm"
            onPress={() => props.onOpenSource(undefined)}
          >
            <SquareArrowOutUpRight />
          </IconButton>
          <CopyButton value={props.name} label="Copy name" size="icon-sm" variant="ghost" />
        </>
      }
      pinned={pinned()}
      facts={facts()}
      sections={sections()}
      section={section()}
      onSectionChange={setSection}
      member={member()}
      onMemberChange={(id) => {
        setInitial(undefined);
        setMember(id);
      }}
      storageKey="pact-playground-module"
      empty={
        surface() === undefined
          ? {
              heading: failure() === undefined ? "Reading the module" : "No such module",
              description: failure() ?? "Its code, types and tables come from the chain.",
            }
          : undefined
      }
    />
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

function rowCount(rows: number): string {
  return `${String(rows)} ${rows === 1 ? "row" : "rows"}`;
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
          fallback={<EmptyState placement="section" heading="Reading the code from the chain" />}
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
        <Pane title="Outline">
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
        </Pane>
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}

interface Row {
  key: string;
  values: Record<string, string>;
}

interface TableRowsProps {
  chain: number;
  module: string;
  table: SurfaceDef;
  schemas: SurfaceDef[];
  version: number;
  rows: ModulePageProps["rows"];
  onRefresh: () => void;
}

/** A row as an inspector reads it: its key, then its fields as Pact shows them. */
function rowValue(row: Row): InspectedValue {
  return {
    kind: "object",
    entries: [
      { key: "key", value: { kind: "string", value: row.key } },
      ...Object.entries(row.values).map(([field, text]) => ({
        key: field,
        value: { kind: "other" as const, text },
      })),
    ],
  };
}

/**
 * A table's rows a page at a time, read from the chain's own database, read
 * again after every transaction, with what a transaction added or changed
 * marked for a few seconds.
 */
function TableRows(props: TableRowsProps) {
  const [page, setPage] = createSignal(0);
  const [filter, setFilter] = createSignal("");
  const [found, setFound] = createSignal<{ total: number; rows: Row[] }>({ total: 0, rows: [] });
  const [changed, setChanged] = createSignal<ReadonlyMap<string, "new" | "updated">>(new Map());
  const [chosen, setChosen] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [failure, setFailure] = createSignal<string | undefined>();

  /** Columns from the declared schema, then any key a row holds besides. */
  const fields = createMemo(() => {
    const raw = props.table.type ?? "";
    const schema = raw
      .replace(/^table:/i, "")
      .replace(/^object/i, "")
      .replace(/^\{|\}$/g, "")
      .trim();
    const short = schema.split(".").at(-1) ?? schema;
    const declared = props.schemas.find((s) => s.name === schema || s.name === short);
    const columns: string[] = [...(declared?.params.map((p) => p.name) ?? [])];
    for (const row of found().rows) {
      for (const key of Object.keys(row.values)) if (!columns.includes(key)) columns.push(key);
    }
    return columns;
  });

  const snapshots = new Map<string, Map<string, string>>();
  let clearTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => {
    if (clearTimer !== undefined) clearTimeout(clearTimer);
  });

  let epoch = 0;
  createEffect(
    () => [page(), props.chain, props.module, props.table.name, props.version] as const,
    ([at, chain, module, name]) => {
      const mine = ++epoch;
      setLoading(true);
      void (async () => {
        const result = await props.rows(chain, module, name, at * PAGE, PAGE);
        if (mine !== epoch) return;
        setLoading(false);
        if ("error" in result) {
          setFailure(result.error);
          setFound({ total: 0, rows: [] });
          return;
        }
        setFailure(undefined);
        const next: Row[] = result.rows.map((row) => ({ key: row.key, values: row.fields }));
        const key = `${String(chain)}/${module}/${name}@${String(at)}`;
        const before = snapshots.get(key);
        const now = new Map(next.map((r) => [r.key, JSON.stringify(r.values)]));
        if (before !== undefined) {
          const diff = new Map<string, "new" | "updated">();
          for (const [k, text] of now) {
            const was = before.get(k);
            if (was === undefined) diff.set(k, "new");
            else if (was !== text) diff.set(k, "updated");
          }
          if (diff.size > 0) {
            setChanged(diff);
            if (clearTimer !== undefined) clearTimeout(clearTimer);
            clearTimer = setTimeout(() => setChanged(new Map()), 5000);
          }
        }
        snapshots.set(key, now);
        setFound({ total: result.total, rows: next });
      })();
    },
  );

  const visible = createMemo(() => {
    const q = filter().trim().toLocaleLowerCase();
    if (q === "") return found().rows;
    return found().rows.filter(
      (row) =>
        row.key.toLocaleLowerCase().includes(q) ||
        Object.values(row.values).some((v) => v.toLocaleLowerCase().includes(q)),
    );
  });

  const inspected = createMemo(() => found().rows.find((r) => r.key === chosen()));

  function columns(): DataTableColumn<Row>[] {
    return [
      {
        id: "key",
        header: "Key",
        accessorFn: (row: Row) => row.key,
        cell: (info) => {
          const row = info.row.original;
          const mark = changed().get(row.key);
          return (
            <Inline gap={1.5} wrap={false}>
              <Text as="span" size="xs" mono lines={1} title={row.key}>
                {row.key}
              </Text>
              <Show when={mark !== undefined}>
                <Text as="span" size="xs" color="muted">
                  {mark === "new" ? "new" : "updated"}
                </Text>
              </Show>
            </Inline>
          );
        },
        width: "minmax(10rem, 1fr)",
      },
      ...fields().map(
        (field): DataTableColumn<Row> => ({
          id: field,
          header: field,
          accessorFn: (row: Row) => row.values[field] ?? "",
          cell: (info) => (
            <Text as="span" size="xs" mono lines={1} title={info.row.original.values[field] ?? ""}>
              {info.row.original.values[field] ?? ""}
            </Text>
          ),
          width: "minmax(8rem, 1fr)",
        }),
      ),
    ];
  }

  return (
    <Pane
      sticky={
        <Inline gap={1} wrap={false}>
          <Input
            aria-label="Filter the rows"
            size="sm"
            placeholder={loading() ? "Reading…" : "Filter rows"}
            value={filter()}
            onInput={(e: Event) => setFilter((e.currentTarget as HTMLInputElement).value)}
          />
          <IconButton label="Read the rows again" size="sm" onPress={props.onRefresh}>
            <RefreshCw />
          </IconButton>
        </Inline>
      }
    >
      <Show
        when={failure() === undefined}
        fallback={
          <EmptyState placement="section" heading="The rows did not read" description={failure()} />
        }
      >
        <DataTable
          label={`Rows of ${props.module}.${props.table.name}`}
          density="compact"
          data={visible()}
          getRowId={(row) => row.key}
          columns={columns()}
          selectionMode="single"
          selectedKeys={new Set(chosen() === null ? [] : [chosen() as string])}
          onSelectionChange={(keys) => {
            const next = [...keys][0] ?? null;
            setChosen((prev) => (prev === next ? null : next));
          }}
          empty={filter().trim() !== "" ? "No rows match that filter" : "No rows yet"}
          pagination={{
            pageSize: PAGE,
            pageIndex: page(),
            onPageIndexChange: setPage,
            pageCount: Math.max(1, Math.ceil(found().total / PAGE)),
          }}
        />
        <Show when={inspected()}>
          {(row) => (
            <ValueInspector aria-label={`Row ${row().key}`} name={row().key} value={rowValue(row())} />
          )}
        </Show>
      </Show>
    </Pane>
  );
}

/** The page's props, and whether the comparison is the section shown. */
interface CompareProps extends ModulePageProps {
  shown: boolean;
}

/** The chain's code beside the workspace's, and what a deploy would make of the difference. */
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
        <EmptyState
          placement="section"
          heading={ready() ? "Not in the workspace" : "Reading the workspace"}
          description="Compare needs a workspace file that defines this module."
        />
      }
    >
      {(file) => (
        <Pane
          sticky={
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
          }
        >
          <MonacoDiff
            original={chainCode() ?? ""}
            modified={file().text}
            language="pact"
            sideBySide
            readOnly
            label={`Compare ${props.name} on chain ${String(props.chain)} with ${file().path}`}
            minHeight="100%"
          />
        </Pane>
      )}
    </Show>
  );
}
