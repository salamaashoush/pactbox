import {
  Button,
  Code,
  DataTable,
  type DataTableColumn,
  type DescriptionItem,
  DescriptionList,
  EmptyState,
  Inline,
  InlineAlert,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { place } from "@barqjs/arc/style";
import { layer } from "@barqjs/css";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { History } from "@barqjs/lucide/icons/history";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { RotateCcw } from "@barqjs/lucide/icons/rotate-ccw";
import { For, Show } from "@barqjs/core";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";
import type { DevAccount } from "../pact/protocol.ts";
import { explorerTxUrl, type IndexerInfo } from "../pact/remote.ts";
import type { Transaction } from "../pact/transactions.ts";
import { shell } from "../shell.ts";
import { ResultFacts } from "./CallForm.tsx";

export interface TransactionsPanelProps {
  transactions: readonly Transaction[];
  selected: string | undefined;
  accounts: readonly DevAccount[];
  indexer?: IndexerInfo;
  explorerUrl?: string;
  indexerLoading?: boolean;
  onRefreshIndexer?: () => void;
  onSelect: (id: string | undefined) => void;
  onRerun: (transaction: Transaction) => void;
}

const TIME = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

const ui = layer("playground-tx");
const s = {
  panel: ui({
    display: "flex",
    flexDirection: "column",
    blockSize: "100%",
    minBlockSize: 0,
  }),
  indexerBar: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
    minBlockSize: "1.625rem",
    paddingInline: "calc(var(--spacing) * 3)",
    paddingBlock: "calc(var(--spacing) * 0.5)",
    borderBlockEnd: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
    fontSize: "0.71875rem",
    color: "var(--muted-foreground)",
    flexShrink: 0,
  }),
  indexerMeta: ui({
    minWidth: 0,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    fontVariantNumeric: "tabular-nums",
  }),
  explorerLink: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "0.25rem",
    fontSize: "0.71875rem",
    fontWeight: 500,
    color: "var(--primary)",
    textDecoration: "none",
    whiteSpace: "nowrap",
    borderRadius: "var(--radius-xs)",
    "&:hover": {
      textDecoration: "underline",
    },
    "&:focus-visible": {
      outline: "2px solid var(--ring)",
      outlineOffset: "1px",
    },
  }),
};

/** Every command the playground ran, newest first, and the one chosen opened beside them. */
export function TransactionsPanel(props: TransactionsPanelProps) {
  const rows = (): Transaction[] => props.transactions.toReversed();
  const chosen = (): Transaction | undefined =>
    props.transactions.find((t) => t.id === props.selected);

  const columns: DataTableColumn<Transaction>[] = [
    {
      id: "time",
      header: "Time",
      accessorFn: (t: Transaction) => TIME.format(t.time),
      cell: (info) => (
        <Text as="span" size="xs" numeric color="muted">
          {TIME.format(info.row.original.time)}
        </Text>
      ),
      width: "6.75rem",
    },
    {
      id: "status",
      header: "Status",
      accessorFn: (t: Transaction) => (t.ok ? "Succeeded" : "Failed"),
      cell: (info) => (
        <Inline gap={1} wrap={false}>
          <StatusIcon
            kind={info.row.original.ok ? "success" : "failure"}
            label={info.row.original.ok ? "Succeeded" : "Failed"}
          />
          <Text as="span" size="xs">
            {info.row.original.ok ? "Succeeded" : "Failed"}
          </Text>
        </Inline>
      ),
      width: "6.75rem",
    },
    {
      id: "kind",
      header: "Kind",
      accessorFn: (t: Transaction) => (t.kind === "send" ? "Send" : "Local"),
      width: "4.5rem",
    },
    {
      id: "chain",
      header: "Chain",
      accessorFn: (t: Transaction) => t.chain,
      cell: (info) => (
        <Text as="span" size="xs" numeric>
          {String(info.row.original.chain)}
        </Text>
      ),
      align: "end",
      width: "4rem",
    },
    {
      id: "code",
      header: "Code",
      accessorFn: (t: Transaction) => t.code,
      cell: (info) => (
        <Text as="span" size="xs" mono lines={1}>
          {info.row.original.code}
        </Text>
      ),
      width: "minmax(12rem, 2fr)",
    },
    {
      id: "gas",
      header: "Gas",
      accessorFn: (t: Transaction) => t.gas ?? "",
      cell: (info) => (
        <Text as="span" size="xs" numeric color="muted">
          {info.row.original.gas !== null ? info.row.original.gas.toLocaleString() : "—"}
        </Text>
      ),
      align: "end",
      width: "5.25rem",
    },
    {
      id: "key",
      header: "Request key",
      accessorFn: (t: Transaction) => t.requestKey ?? "",
      cell: (info) => (
        <Text as="span" size="xs" mono lines={1}>
          {info.row.original.requestKey ?? ""}
        </Text>
      ),
      width: "minmax(8rem, 1fr)",
      hideBelow: "md",
    },
  ];

  const nameOf = (key: string): string =>
    props.accounts.find((a) => a.public === key)?.name ?? `${key.slice(0, 8)}…`;

  function facts(t: Transaction): DescriptionItem[] {
    const out: DescriptionItem[] = [{ id: "code", term: "Code", details: <Code>{t.code}</Code> }];
    if (t.sent !== null) {
      out.push({ id: "sent", term: "Sent as", details: <Code>{t.sent}</Code> });
    }
    if (t.data !== null && Object.keys(t.data).length > 0) {
      out.push({ id: "data", term: "Data", details: <Code>{JSON.stringify(t.data)}</Code> });
    }
    const signers = t.request?.signers ?? [];
    if (t.request !== null && t.kind === "send") {
      out.push({
        id: "sender",
        term: "Sender",
        details: t.request.sender ?? "",
      });
    }
    if (signers.length > 0) {
      out.push({
        id: "signers",
        term: "Signers",
        details: (
          <Stack gap={0.5}>
            <For each={signers}>
              {(s) => (
                <Text as="span" size="xs">
                  {`${nameOf(s.public)}: `}
                  {s.caps.length === 0 ? (
                    "unrestricted"
                  ) : (
                    <Code>
                      {s.caps
                        .map((c) => `(${c.name}${c.args.map((a) => ` ${a}`).join("")})`)
                        .join(" ")}
                    </Code>
                  )}
                </Text>
              )}
            </For>
          </Stack>
        ),
      });
    }
    if (t.blockHeight !== null) {
      out.push({ id: "block", term: "Block", details: t.blockHeight.toLocaleString() });
    }
    if (t.gas !== null) out.push({ id: "gas", term: "Gas", details: t.gas.toLocaleString() });
    return out;
  }

  const indexerBar = () => (
    <Show when={props.indexer}>
      {(idx) => (
        <div class={s.indexerBar}>
          <span class={s.indexerMeta} title={idx().graphqlUrl}>
            {`Indexed via ${idx().graphqlUrl}`}
            {idx().blockHeight !== undefined ? ` · height ${idx().blockHeight!.toLocaleString()}` : ""}
            {idx().transactionCount !== undefined ? ` · ${idx().transactionCount!.toLocaleString()} txs` : ""}
          </span>
          <Inline gap={1.5}>
            <a
              href={props.explorerUrl ?? idx().explorerUrl}
              target="_blank"
              rel="noopener noreferrer"
              class={s.explorerLink}
            >
              <span>Open Explorer</span>
              <ExternalLink size={12} aria-hidden="true" />
            </a>
            <Show when={props.onRefreshIndexer !== undefined}>
              <Button
                size="xs"
                variant="ghost"
                isDisabled={props.indexerLoading === true}
                onPress={() => props.onRefreshIndexer?.()}
              >
                <RefreshCw aria-hidden="true" />
                {props.indexerLoading ? "Syncing…" : "Refresh"}
              </Button>
            </Show>
          </Inline>
        </div>
      )}
    </Show>
  );

  return (
    <Show
      when={props.transactions.length > 0}
      fallback={
        <div class={s.panel}>
          {indexerBar()}
          <EmptyState
            placement="section"
            icon={<History />}
            heading="No transactions yet"
            description="Calls from a module page and the steps a deploy sends are kept here."
          />
        </div>
      }
    >
      <ResizablePanelGroup orientation="horizontal" autoSaveId="pact-playground-transactions">
        <ResizablePanel id="transactions-list" defaultSize={chosen() === undefined ? 100 : 60}>
          <div class={s.panel}>
            {indexerBar()}
            <div class={shell.scroll}>
              <DataTable
                label="Transactions"
                density="compact"
                data={rows()}
                getRowId={(t) => t.id}
                columns={columns}
                selectionMode="single"
                selectedKeys={new Set(props.selected === undefined ? [] : [props.selected])}
                onSelectionChange={(keys) => props.onSelect([...keys][0])}
              />
            </div>
          </div>
        </ResizablePanel>
        <Show when={chosen()}>
          {(t) => (
            <>
              <ResizableHandle />
              <ResizablePanel id="transactions-detail" defaultSize={40} minSize="16rem">
                <div class={shell.scroll}>
                  <Stack gap={1.5} class={place.padded}>
                    <Inline gap={1} justify="between">
                      <Inline gap={1}>
                        <StatusIcon
                          kind={t().ok ? "success" : "failure"}
                          label={t().ok ? "Succeeded" : "Failed"}
                        />
                        <Text as="span" size="sm" weight="medium">
                          {`${t().kind === "send" ? "Sent" : "Local"} on chain ${String(t().chain)}`}
                        </Text>
                      </Inline>
                      <Inline gap={1}>
                        <Show
                          when={
                            t().requestKey
                              ? explorerTxUrl(props.explorerUrl ?? props.indexer?.explorerUrl, t().requestKey!)
                              : undefined
                          }
                        >
                          {(href) => (
                            <a
                              href={href()}
                              target="_blank"
                              rel="noopener noreferrer"
                              class={s.explorerLink}
                            >
                              <span>Explorer</span>
                              <ExternalLink size={12} aria-hidden="true" />
                            </a>
                          )}
                        </Show>
                        <Show when={t().request !== null}>
                          <Button size="xs" variant="secondary" onPress={() => props.onRerun(t())}>
                            <RotateCcw aria-hidden="true" />
                            Re-run
                          </Button>
                        </Show>
                      </Inline>
                    </Inline>
                    <Show when={t().error}>
                      {(error) => <InlineAlert tone="danger">{error()}</InlineAlert>}
                    </Show>
                    <DescriptionList aria-label="Command" density="compact" items={facts(t())} />
                    <ResultFacts transaction={t()} />
                  </Stack>
                </div>
              </ResizablePanel>
            </>
          )}
        </Show>
      </ResizablePanelGroup>
    </Show>
  );
}
