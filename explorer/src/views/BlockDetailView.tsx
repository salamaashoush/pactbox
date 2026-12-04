import {
  Badge,
  Code,
  DataTable,
  type DataTableColumn,
  DescriptionList,
  EmptyState,
  HashDisplay,
  Inline,
  PageHeader,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";

import {
  type BlockDetail,
  type EventItem,
  type TxSummary,
  fetchBlockDetail,
  formatKda,
  formatNumber,
  formatTimestamp,
  prettyJson,
  relativeTime,
  shortHash,
} from "../api.ts";
import {
  AccountLink,
  BlockLink,
  ChainBadge,
  CodeBlock,
  ErrorBanner,
  Link,
  Section,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { routeHref } from "../router.ts";

const TX_COLUMNS: DataTableColumn<TxSummary>[] = [
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.hash} /> },
  { id: "status", header: "Status", cell: (info) => <StatusBadge status={info.row.original.status} /> },
  { id: "sender", header: "Sender", cell: (info) => <AccountLink account={info.row.original.sender} /> },
  {
    id: "code",
    header: "Code",
    cell: (info) => (
      <Text as="span" size="xs" mono>
        {info.row.original.codePreview || "—"}
      </Text>
    ),
  },
  {
    id: "gas",
    header: "Gas",
    align: "end",
    cell: (info) => <Text as="span" numeric>{formatNumber(info.row.original.gas)}</Text>,
  },
];

const EVENT_COLUMNS: DataTableColumn<EventItem>[] = [
  { id: "event", header: "Event", cell: (info) => <Code>{info.row.original.qualifiedName}</Code> },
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
];

export function BlockDetailView(props: { readonly hash: string }) {
  const [detail, setDetail] = createSignal<BlockDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => props.hash,
    (h) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchBlockDetail(h)
        .then((res) => {
          if (seq !== reqSeq) return;
          setDetail(res);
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
        leading={<Link to={{ kind: "blocks", chain: null, height: null }}>All blocks</Link>}
        heading={detail() ? `Block ${formatNumber(detail()!.height)}` : `Block ${shortHash(props.hash, 10, 8)}`}
        badges={<Show when={detail()}>{(b) => <ChainBadge chainId={b().chainId} />}</Show>}
        description={detail() ? `${formatTimestamp(detail()!.creationTime)} (${relativeTime(detail()!.creationTime)})` : undefined}
      />

      {error() !== null ? <ErrorBanner title="Failed to load block" detail={error() ?? ""} /> : null}

      <Show
        when={detail()}
        fallback={
          <EmptyState
            placement="section"
            heading={loading() ? "Loading block…" : "Block not found"}
            description={loading() ? undefined : `Block "${props.hash}" is not in the index.`}
          />
        }
      >
        {(b) => (
          <>
            <Section title="Header">
              <DescriptionList
                density="compact"
                items={[
                  { id: "hash", term: "Block hash", details: <HashDisplay value={b().hash} mode="none" copyLabel="Copy block hash" /> },
                  {
                    id: "height",
                    term: "Height and chain",
                    details: (
                      <Inline gap={2} align="center">
                        <Text as="span" numeric>{formatNumber(b().height)}</Text>
                        <ChainBadge chainId={b().chainId} />
                      </Inline>
                    ),
                  },
                  {
                    id: "parent",
                    term: "Parent block",
                    details: (
                      <Show when={b().parent} fallback="Genesis block">
                        {(p) => <BlockLink hash={p().hash} full />}
                      </Show>
                    ),
                  },
                  {
                    id: "payload",
                    term: "Payload hash",
                    details: <HashDisplay value={b().payloadHash} mode="none" copyLabel="Copy payload hash" />,
                  },
                  { id: "pow", term: "PoW hash", details: <HashDisplay value={b().powHash} mode="none" /> },
                  { id: "difficulty", term: "Difficulty and nonce", details: <Code>{`${b().difficulty} · nonce ${b().nonce}`}</Code> },
                  { id: "gas", term: "Total gas used", details: `${formatKda(b().totalGasUsedInKda, 8)} KDA` },
                  ...(b().neighbors.length > 0
                    ? [
                        {
                          id: "neighbors",
                          term: "Adjacent chains",
                          details: (
                            <Inline gap={1} wrap>
                              {b().neighbors.map((n) => (
                                <Link to={{ kind: "block", hash: n.hash }} title={n.hash}>
                                  <Badge variant="outline">{`Chain ${n.chainId}: ${shortHash(n.hash, 6, 4)}`}</Badge>
                                </Link>
                              ))}
                            </Inline>
                          ),
                        },
                      ]
                    : []),
                ]}
              />
            </Section>

            <Tabs defaultValue="txs">
              <TabsList aria-label="Block contents">
                <TabsTrigger value="txs">{`Transactions (${String(b().txTotal)})`}</TabsTrigger>
                <TabsTrigger value="events">{`Events (${String(b().eventTotal)})`}</TabsTrigger>
                <TabsTrigger value="coinbase">Coinbase</TabsTrigger>
              </TabsList>
              <TabsContent value="txs">
                <DataTable
                  label="Transactions"
                  density="compact"
                  columns={TX_COLUMNS}
                  data={b().transactions}
                  getRowId={(t) => t.hash}
                  rowHref={(t) => routeHref({ kind: "tx", requestKey: t.hash })}
                  empty="No user transactions in this block."
                />
              </TabsContent>
              <TabsContent value="events">
                <DataTable
                  label="Events"
                  density="compact"
                  columns={EVENT_COLUMNS}
                  data={b().events}
                  getRowId={(e) => `${e.requestKey}:${String(e.orderIndex)}`}
                  empty="No events in this block."
                />
              </TabsContent>
              <TabsContent value="coinbase">
                <CodeBlock text={prettyJson(b().coinbase) || "(no coinbase output)"} />
              </TabsContent>
            </Tabs>
          </>
        )}
      </Show>
    </>
  );
}
