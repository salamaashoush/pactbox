import {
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
  List,
  ListItem,
  ResponsiveTabs,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { CodeDiff } from "@barqjs/arc/code";
import { place } from "@barqjs/arc/style";
import { For, Show, createEffect, createMemo, createSignal, untrack } from "@barqjs/core";
import { FileCode } from "@barqjs/lucide/icons/file-code";

import { outcomeLook } from "../pact/deploy.ts";
import { type DefGroup, GROUP_LABELS, capabilityKind, groupOf, literal } from "../pact/modules.ts";
import type { ChainResult, DeployOutcome, SurfaceDef, TableRows } from "../pact/protocol.ts";
import { shell } from "../shell.ts";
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
  /** Moves whenever a workspace file changes. */
  revision: number;
  onOpenModule: (name: string) => void;
}

type Section = "overview" | DefGroup | "compare";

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
  const [section, setSection] = createSignal<Section>("overview");

  createEffect(
    () => [props.chain, props.name] as const,
    ([chain, name]) => {
      void (async () => {
        const found = await props.surface(chain, name);
        if (found === undefined) setFailure(`Chain ${String(chain)} has no module ${name}.`);
        setSurface(found);
        const wanted = untrack(() => props.focus);
        const focus = found?.defs.find((d) => d.name === wanted);
        if (focus !== undefined) setSection(groupOf(focus));
        const next = new Map<number, string | undefined>();
        for (const at of untrack(() => props.chains)) next.set(at, await props.hash(at, name));
        setHashes(next);
        const governance = found?.governance;
        if (governance !== null && governance !== undefined && "keyset" in governance) {
          const keys = success(
            await props.read(chain, `(describe-keyset ${literal(governance.keyset)})`),
          );
          const set = keys as { pred?: string; keys?: string[] } | undefined;
          setKeyset(
            set?.keys === undefined ? undefined : `${set.pred ?? ""} of ${set.keys.join(", ")}`,
          );
        }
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
      { id: "overview", label: "Overview" },
      ...groups
        .filter((g) => defs(g).length > 0)
        .map((g) => ({ id: g, label: GROUP_LABELS[g], count: defs(g).length })),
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

  function members(group: DefGroup) {
    return (
      <List
        aria-label={GROUP_LABELS[group]}
        items={defs(group)}
        getKey={(d: SurfaceDef) => d.name}
        getTextValue={(d: SurfaceDef) => d.name}
        selectionMode="none"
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
                label={`Go to ${d.name} in the source`}
                size="sm"
                onPress={() => props.onOpenSource(d.line)}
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
            <Text as="span" size="xs" color="muted">
              {`${surface()?.interface === true ? "Interface" : "Module"} on chain ${String(props.chain)}`}
            </Text>
          </Inline>
          <Inline gap={1}>
            <Button size="sm" variant="ghost" onPress={() => props.onOpenSource(undefined)}>
              <FileCode aria-hidden="true" />
              Open source
            </Button>
            <CopyButton value={props.name} label="Copy name" size="sm" variant="ghost">
              Copy name
            </CopyButton>
          </Inline>
        </Inline>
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
                {tab.id === "overview" ? (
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
                    tables={defs("tables")}
                    schemas={defs("schemas")}
                    rows={props.rows}
                  />
                ) : tab.id === "compare" ? (
                  <Compare {...props} shown={section() === "compare"} />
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

interface TablesProps {
  chain: number;
  module: string;
  tables: SurfaceDef[];
  schemas: SurfaceDef[];
  rows: ModulePageProps["rows"];
}

/**
 * A module's tables, and the chosen one's rows a page at a time, read from
 * the chain's own database: Pact keeps a module's tables from code outside
 * it, so an explorer reads them where the chain stores them.
 */
function Tables(props: TablesProps) {
  const [table, setTable] = createSignal<string | undefined>(props.tables[0]?.name);
  const [page, setPage] = createSignal(0);
  const [found, setFound] = createSignal<{ total: number; rows: Row[] }>({ total: 0, rows: [] });
  const [failure, setFailure] = createSignal<string | undefined>();

  const fields = createMemo(() => {
    const schema = props.tables.find((t) => t.name === table())?.type ?? "";
    return props.schemas.find((s) => s.name === schema)?.params.map((p) => p.name) ?? [];
  });

  createEffect(
    () => [table(), page(), props.chain, props.module] as const,
    ([name, at, chain, module]) => {
      if (name === undefined) return;
      void (async () => {
        const result = await props.rows(chain, module, name, at * PAGE, PAGE);
        if ("error" in result) {
          setFailure(result.error);
          setFound({ total: 0, rows: [] });
          return;
        }
        setFailure(undefined);
        setFound({
          total: result.total,
          rows: result.rows.map((row) => ({ key: row.key, values: row.fields })),
        });
      })();
    },
  );

  function columns(): DataTableColumn<Row>[] {
    return [
      { id: "key", header: "Key", accessorFn: (row: Row) => row.key, width: "minmax(8rem, 1fr)" },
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
      <Inline gap={1}>
        <For each={props.tables}>
          {(t) => (
            <Button
              size="sm"
              variant={t.name === table() ? "secondary" : "ghost"}
              onPress={() => {
                setTable(t.name);
                setPage(0);
              }}
            >
              {t.name}
            </Button>
          )}
        </For>
        <Text as="span" size="xs" color="muted" numeric>
          {`${String(found().total)} ${found().total === 1 ? "row" : "rows"}`}
        </Text>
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
          data={found().rows}
          getRowId={(row) => row.key}
          columns={columns()}
          empty="No rows yet"
          pagination={{
            pageSize: PAGE,
            pageIndex: page(),
            onPageIndexChange: setPage,
            pageCount: Math.max(1, Math.ceil(found().total / PAGE)),
          }}
        />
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

  createEffect(
    () => [props.chain, props.name, props.shown, props.revision] as const,
    ([chain, name, shown]) => {
      // Read again each time it is shown, and as the workspace changes while it is.
      if (!shown) return;
      void (async () => {
        setChainCode(await props.code(chain, name));
        const found = await props.workspace();
        setCopy(found);
        setOutcome(found === undefined ? undefined : await props.planned(found.path, chain));
        setReady(true);
      })();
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
          <CodeDiff
            original={chainCode() ?? ""}
            modified={file().text}
            language="pact"
            layout="split"
            readOnly
            collapseUnchanged
            lineNumbers
            originalLabel={`On chain ${String(props.chain)}`}
            modifiedLabel={file().path}
          />
        </div>
      )}
    </Show>
  );
}
