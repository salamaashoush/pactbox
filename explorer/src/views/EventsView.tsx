import { Badge, Button, Code, DataTable, type DataTableColumn, Inline, PageHeader, Text } from "@barqjs/arc";
import { createEffect, createSignal, untrack } from "@barqjs/core";

import { type EventItem, fetchEvents, formatNumber, relativeTime } from "../api.ts";
import { BlockLink, ChainBadge, ErrorBanner, Section, TxLink } from "../components/ui.tsx";
import { navigate } from "../router.ts";
import { ChainFilter, CursorPager, TextFilter } from "./filters.tsx";

const COLUMNS: DataTableColumn<EventItem>[] = [
  { id: "event", header: "Event", cell: (info) => <Code>{info.row.original.qualifiedName}</Code> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  {
    id: "block",
    header: "Block",
    cell: (info) =>
      info.row.original.blockHash ? (
        <BlockLink hash={info.row.original.blockHash} height={info.row.original.height} />
      ) : (
        `#${String(info.row.original.height)}`
      ),
  },
  {
    id: "params",
    header: "Parameters",
    cell: (info) => (
      <Text as="span" size="xs" mono color="muted">
        {info.row.original.parameterText}
      </Text>
    ),
  },
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.requestKey} /> },
  {
    id: "age",
    header: "Age",
    align: "end",
    cell: (info) => (
      <Text as="span" size="xs" color="muted">
        {info.row.original.creationTime ? relativeTime(info.row.original.creationTime) : "—"}
      </Text>
    ),
  },
];

export function EventsView(props: {
  readonly name: string | null;
  readonly chain: string | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly EventItem[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => [props.name, props.chain] as const,
    () => {
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.name, props.chain, pageIdx(), props.tick] as const,
    ([raw, ch, idx]) => {
      const rawName = raw?.trim() || null;
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);

      const isQualified = Boolean(rawName && /\.[A-Z_][A-Z0-9_-]*$/.test(rawName));
      void fetchEvents({
        qualifiedEventName: isQualified ? rawName : null,
        moduleName: isQualified ? null : rawName,
        chainId: ch,
        after,
        first: 30,
      })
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
        heading="Events"
        description={`${formatNumber(totalCount())} indexed events`}
        badges={
          <>
            {props.name !== null ? <Badge variant="secondary">{props.name}</Badge> : null}
            {props.chain !== null ? <Badge variant="outline">{`Chain ${props.chain}`}</Badge> : null}
          </>
        }
        actions={
          <Inline gap={2} align="center">
            <ChainFilter
              chains={props.chains}
              value={props.chain}
              onChange={(chain) => navigate({ kind: "events", name: props.name, chain })}
            />
            <TextFilter
              label="Event or module"
              placeholder="coin.TRANSFER or coin"
              value={props.name}
              onChange={(name) => navigate({ kind: "events", name, chain: props.chain })}
            />
            {props.name !== null || props.chain !== null ? (
              <Button size="sm" variant="ghost" onPress={() => navigate({ kind: "events", name: null, chain: null })}>
                Clear
              </Button>
            ) : null}
          </Inline>
        }
      />

      {error() !== null ? <ErrorBanner title="Failed to load events" detail={error() ?? ""} /> : null}

      <Section title="Events">
        <DataTable
          label="Events"
          density="compact"
          columns={COLUMNS}
          data={items()}
          isLoading={loading() && items().length === 0}
          getRowId={(e) => `${e.requestKey}:${String(e.orderIndex)}`}
          empty="No matching events found."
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
