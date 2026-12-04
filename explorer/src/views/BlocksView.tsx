import { Badge, Button, DataTable, type DataTableColumn, Inline, PageHeader, Text } from "@barqjs/arc";
import { createEffect, createSignal, untrack } from "@barqjs/core";

import { type BlockSummary, fetchBlocks, formatKda, formatNumber, relativeTime } from "../api.ts";
import { BlockLink, ChainBadge, ErrorBanner, Section } from "../components/ui.tsx";
import { navigate } from "../router.ts";
import { ChainFilter, CursorPager, NumberFilter } from "./filters.tsx";

const COLUMNS: DataTableColumn<BlockSummary>[] = [
  { id: "height", header: "Height", cell: (info) => <BlockLink hash={info.row.original.hash} height={info.row.original.height} /> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "hash", header: "Block hash", cell: (info) => <BlockLink hash={info.row.original.hash} /> },
  {
    id: "txs",
    header: "Transactions",
    align: "end",
    cell: (info) => <Text as="span" numeric>{info.row.original.txCount}</Text>,
  },
  {
    id: "gas",
    header: "Gas used",
    align: "end",
    cell: (info) => <Text as="span" numeric>{`${formatKda(info.row.original.totalGasUsedInKda, 6)} KDA`}</Text>,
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

export function BlocksView(props: {
  readonly chain: string | null;
  readonly height: number | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly BlockSummary[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => [props.chain, props.height] as const,
    () => {
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.chain, props.height, pageIdx(), props.tick] as const,
    ([ch, h, idx]) => {
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchBlocks({ chainId: ch, height: h, after, first: 25 })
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
        heading="Blocks"
        description={`${formatNumber(totalCount())} indexed blocks`}
        badges={
          <>
            {props.chain !== null ? <Badge variant="outline">{`Chain ${props.chain}`}</Badge> : null}
            {props.height !== null ? <Badge variant="secondary">{`Height ${String(props.height)}`}</Badge> : null}
          </>
        }
        actions={
          <Inline gap={2} align="center">
            <ChainFilter
              chains={props.chains}
              value={props.chain}
              onChange={(chain) => navigate({ kind: "blocks", chain, height: props.height })}
            />
            <NumberFilter
              label="Height"
              value={props.height}
              onChange={(height) => navigate({ kind: "blocks", chain: props.chain, height })}
            />
            {props.chain !== null || props.height !== null ? (
              <Button size="sm" variant="ghost" onPress={() => navigate({ kind: "blocks", chain: null, height: null })}>
                Clear
              </Button>
            ) : null}
          </Inline>
        }
      />

      {error() !== null ? <ErrorBanner title="Failed to load blocks" detail={error() ?? ""} /> : null}

      <Section title="Blocks">
        <DataTable
          label="Blocks"
          density="compact"
          columns={COLUMNS}
          data={items()}
          isLoading={loading() && items().length === 0}
          getRowId={(b) => b.hash}
          empty="No matching blocks found."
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
