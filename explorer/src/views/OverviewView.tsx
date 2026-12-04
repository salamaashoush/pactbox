import { Button, DataTable, type DataTableColumn, Grid, StatGroup, Text } from "@barqjs/arc";
import { ArrowRight } from "@barqjs/lucide/icons/arrow-right";

import {
  type BlockSummary,
  type ChainCounter,
  type OverviewData,
  type TxSummary,
  formatKda,
  formatNumber,
  relativeTime,
} from "../api.ts";
import { AccountLink, BlockLink, ChainBadge, Section, StatusBadge, TxLink } from "../components/ui.tsx";
import { routeHref } from "../router.ts";

const BLOCK_COLUMNS: DataTableColumn<BlockSummary>[] = [
  { id: "height", header: "Height", cell: (info) => <BlockLink hash={info.row.original.hash} height={info.row.original.height} /> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "txs", header: "Txs", align: "end", cell: (info) => <Text as="span" numeric>{info.row.original.txCount}</Text> },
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

const TX_COLUMNS: DataTableColumn<TxSummary>[] = [
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.hash} /> },
  { id: "chain", header: "Chain", hideBelow: "xl", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "status", header: "Status", cell: (info) => <StatusBadge status={info.row.original.status} /> },
  { id: "sender", header: "Sender", cell: (info) => <AccountLink account={info.row.original.sender} /> },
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

const CHAIN_COLUMNS: DataTableColumn<ChainCounter>[] = [
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  {
    id: "blocks",
    header: "Blocks",
    align: "end",
    cell: (info) => <Text as="span" numeric>{formatNumber(info.row.original.blocksCount)}</Text>,
  },
  {
    id: "txs",
    header: "Transactions",
    align: "end",
    cell: (info) => <Text as="span" numeric>{formatNumber(info.row.original.transactionCount)}</Text>,
  },
  {
    id: "gas",
    header: "Gas paid",
    align: "end",
    cell: (info) => <Text as="span" numeric>{`${formatKda(info.row.original.totalGasUsedInKda, 6)} KDA`}</Text>,
  },
];

function ViewAll(props: { readonly to: Parameters<typeof routeHref>[0] }) {
  return (
    <Button size="sm" variant="ghost" href={routeHref(props.to)}>
      View all
      <ArrowRight aria-hidden="true" />
    </Button>
  );
}

export function OverviewView(props: { readonly data: OverviewData | null; readonly loading: boolean }) {
  const info = () => props.data?.networkInfo;

  const totalGasKda = () => {
    const sum = (info()?.countersOfEachChain ?? []).reduce((acc, c) => acc + Number(c.totalGasUsedInKda || 0), 0);
    return formatKda(sum, 6);
  };

  const totalBlocks = () => (info()?.countersOfEachChain ?? []).reduce((acc, c) => acc + c.blocksCount, 0);

  const sortedChains = (): ChainCounter[] => {
    const net = info();
    if (!net) return [];
    const byId = new Map(net.countersOfEachChain.map((c) => [c.chainId, c]));
    return [...net.nodeChains]
      .sort((a, b) => Number(a) - Number(b))
      .map((id) => byId.get(id) ?? { chainId: id, blocksCount: 0, transactionCount: 0, totalGasUsedInKda: "0" });
  };

  return (
    <>
      <StatGroup
        aria-label="Network"
        loading={props.data === null && props.loading}
        stats={[
          {
            label: "Latest block height",
            value: formatNumber(props.data?.lastBlockHeight ?? 0),
            description: `${formatNumber(totalBlocks())} blocks indexed across all chains`,
          },
          {
            label: "Transactions",
            value: formatNumber(info()?.transactionCount ?? 0),
            description: `Network ${info()?.networkId ?? "—"}`,
          },
          {
            label: "Chains",
            value: formatNumber(info()?.numberOfChains ?? 0),
            description: "Braided Chainweb topology",
          },
          {
            label: "Gas paid",
            value: `${totalGasKda()} KDA`,
            description: `Supply ${formatKda(info()?.coinsInCirculation ?? 0, 2)} KDA`,
          },
        ]}
      />

      <Grid columns={{ base: 1, lg: 2 }} gap={4}>
        <Section title="Latest blocks" action={<ViewAll to={{ kind: "blocks", chain: null, height: null }} />}>
          <DataTable
            label="Latest blocks"
            density="compact"
            columns={BLOCK_COLUMNS}
            data={props.data?.blocks}
            isLoading={props.data === null && props.loading}
            getRowId={(b) => b.hash}
            empty="No blocks indexed yet."
          />
        </Section>
        <Section
          title="Latest transactions"
          action={<ViewAll to={{ kind: "txs", chain: null, account: null, q: null }} />}
        >
          <DataTable
            label="Latest transactions"
            density="compact"
            columns={TX_COLUMNS}
            data={props.data?.transactions}
            isLoading={props.data === null && props.loading}
            getRowId={(t) => t.hash}
            empty="No user transactions yet. Send one to see it here."
          />
        </Section>
      </Grid>

      <Section title={`Chains (${String(sortedChains().length)})`}>
        <DataTable
          label="Chains"
          density="compact"
          columns={CHAIN_COLUMNS}
          data={sortedChains()}
          isLoading={props.data === null && props.loading}
          getRowId={(c) => c.chainId}
          rowHref={(c) => routeHref({ kind: "blocks", chain: c.chainId, height: null })}
        />
      </Section>
    </>
  );
}
