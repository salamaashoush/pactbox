import { Badge, Button, DataTable, type DataTableColumn, Inline, PageHeader, Stack, Text } from "@barqjs/arc";
import { createEffect, createSignal, untrack } from "@barqjs/core";

import { type TxSummary, fetchTransactions, formatNumber, relativeTime, txFeeKda } from "../api.ts";
import { AccountLink, BlockLink, ChainBadge, ErrorBanner, Section, StatusBadge, TxLink } from "../components/ui.tsx";
import { navigate } from "../router.ts";
import { ChainFilter, CursorPager, TextFilter } from "./filters.tsx";

export const TX_COLUMNS: DataTableColumn<TxSummary>[] = [
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.hash} /> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "status", header: "Status", cell: (info) => <StatusBadge status={info.row.original.status} /> },
  {
    id: "block",
    header: "Block",
    cell: (info) => {
      const tx = info.row.original;
      if (tx.blockHash) return <BlockLink hash={tx.blockHash} height={tx.blockHeight} />;
      return tx.blockHeight !== null ? `#${String(tx.blockHeight)}` : "—";
    },
  },
  { id: "sender", header: "Sender", cell: (info) => <AccountLink account={info.row.original.sender} /> },
  {
    id: "code",
    header: "Pact code",
    hideBelow: "lg",
    cell: (info) => (
      <Text as="span" size="xs" mono title={info.row.original.codePreview}>
        {info.row.original.codePreview || "—"}
      </Text>
    ),
  },
  {
    id: "gas",
    header: "Gas and fee",
    align: "end",
    cell: (info) => (
      <Stack gap={0}>
        <Text as="span" numeric>
          {formatNumber(info.row.original.gas)}
        </Text>
        <Text as="span" size="xs" color="muted" numeric>
          {`${txFeeKda(info.row.original.gas, info.row.original.gasPrice)} KDA`}
        </Text>
      </Stack>
    ),
  },
  {
    id: "age",
    header: "Age",
    align: "end",
    cell: (info) => (
      <Text as="span" size="xs" color="muted">
        {relativeTime(info.row.original.creationTime)}
      </Text>
    ),
  },
];

export function TransactionsView(props: {
  readonly chain: string | null;
  readonly account: string | null;
  readonly q: string | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly TxSummary[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => [props.chain, props.account, props.q] as const,
    () => {
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.chain, props.account, props.q, pageIdx(), props.tick] as const,
    ([ch, acc, q, idx]) => {
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchTransactions({ chainId: ch, accountName: acc, codeSearch: q, after, first: 25 })
        .then((res) => {
          if (seq !== reqSeq) return;
          setItems(res.items);
          setTotalCount(res.totalCount);
          setHasNext(res.hasNextPage);
          setEndCursor(res.endCursor);
        })
        .catch((err) => {
          if (seq !== reqSeq) return;
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (seq === reqSeq) setLoading(false);
        });
    },
  );

  return (
    <>
      <PageHeader
        heading="Transactions"
        description={
          props.q ? `${formatNumber(items().length)} matching transactions` : `${formatNumber(totalCount())} indexed transactions`
        }
        badges={
          <>
            {props.chain !== null ? <Badge variant="outline">{`Chain ${props.chain}`}</Badge> : null}
            {props.q !== null ? <Badge variant="secondary">{`Code: ${props.q}`}</Badge> : null}
            {props.account !== null ? <Badge variant="secondary">{`Account: ${props.account}`}</Badge> : null}
          </>
        }
        actions={
          <Inline gap={2} align="center">
            <ChainFilter
              chains={props.chains}
              value={props.chain}
              onChange={(chain) => navigate({ kind: "txs", chain, account: props.account, q: props.q })}
            />
            <TextFilter
              label="Account"
              placeholder="Account (k:…)"
              value={props.account}
              onChange={(account) => navigate({ kind: "txs", chain: props.chain, account, q: props.q })}
            />
            <TextFilter
              label="Pact code"
              placeholder="Code contains…"
              value={props.q}
              onChange={(q) => navigate({ kind: "txs", chain: props.chain, account: props.account, q })}
            />
            {props.chain !== null || props.account !== null || props.q !== null ? (
              <Button
                size="sm"
                variant="ghost"
                onPress={() => navigate({ kind: "txs", chain: null, account: null, q: null })}
              >
                Clear
              </Button>
            ) : null}
          </Inline>
        }
      />

      {error() !== null ? <ErrorBanner title="Failed to load transactions" detail={error() ?? ""} /> : null}

      <Section title="Transactions">
        <DataTable
          label="Transactions"
          density="compact"
          columns={TX_COLUMNS}
          data={items()}
          isLoading={loading() && items().length === 0}
          getRowId={(t) => t.hash}
          empty="No matching transactions found."
          footer={
            <CursorPager
              page={pageIdx()}
              hasNext={hasNext() && endCursor() !== null}
              onPrevious={() => setPageIdx(Math.max(0, pageIdx() - 1))}
              onNext={() => {
                const next = endCursor();
                if (!next) return;
                setCursors([...cursors().slice(0, pageIdx() + 1), next]);
                setPageIdx(pageIdx() + 1);
              }}
            />
          }
        />
      </Section>
    </>
  );
}
