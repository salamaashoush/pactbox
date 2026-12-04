import {
  Badge,
  Code,
  DataTable,
  type DataTableColumn,
  EmptyState,
  HashDisplay,
  Inline,
  PageHeader,
  StatGroup,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";

import {
  type AccountDetail,
  type ChainAccountHolding,
  type TransferItem,
  type TxSummary,
  fetchAccountDetail,
  formatKda,
  formatNumber,
  relativeTime,
  shortHash,
} from "../api.ts";
import { AccountLink, ChainBadge, ErrorBanner, Section, StatusBadge, TxLink } from "../components/ui.tsx";

const age = (iso: string) => (
  <Text as="span" size="xs" color="muted">
    {relativeTime(iso)}
  </Text>
);

const CHAIN_COLUMNS: DataTableColumn<ChainAccountHolding>[] = [
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  {
    id: "balance",
    header: "Balance",
    align: "end",
    cell: (info) => <Text as="span" numeric weight="medium">{`${formatKda(info.row.original.balance, 8)} KDA`}</Text>,
  },
  {
    id: "guard",
    header: "Guard",
    cell: (info) => {
      const guard = info.row.original.guard;
      if (guard.kind === "keyset") {
        return (
          <Inline gap={1} align="center">
            <Badge variant="outline">{guard.predicate || "keys-all"}</Badge>
            <Code>{(guard.keys ?? []).map((k) => shortHash(k, 10, 8)).join(", ")}</Code>
          </Inline>
        );
      }
      if (guard.kind === "user") {
        return (
          <Inline gap={1} align="center">
            <Badge variant="secondary">user guard</Badge>
            <Code>{guard.fun ?? ""}</Code>
          </Inline>
        );
      }
      return <Code>{guard.raw || "—"}</Code>;
    },
  },
];

const TRANSFER_COLUMNS: DataTableColumn<TransferItem>[] = [
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.requestKey} /> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "from", header: "From", cell: (info) => <AccountLink account={info.row.original.senderAccount} /> },
  { id: "to", header: "To", cell: (info) => <AccountLink account={info.row.original.receiverAccount} /> },
  {
    id: "amount",
    header: "Amount",
    align: "end",
    cell: (info) => <Text as="span" numeric weight="medium">{`${formatKda(info.row.original.amount, 8)} KDA`}</Text>,
  },
  { id: "age", header: "Age", align: "end", cell: (info) => age(info.row.original.creationTime) },
];

const TX_COLUMNS: DataTableColumn<TxSummary>[] = [
  { id: "key", header: "Request key", cell: (info) => <TxLink requestKey={info.row.original.hash} /> },
  { id: "chain", header: "Chain", cell: (info) => <ChainBadge chainId={info.row.original.chainId} /> },
  { id: "status", header: "Status", cell: (info) => <StatusBadge status={info.row.original.status} /> },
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
  { id: "age", header: "Age", align: "end", cell: (info) => age(info.row.original.creationTime) },
];

export function AccountView(props: { readonly accountName: string }) {
  const [detail, setDetail] = createSignal<AccountDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => props.accountName,
    (acc) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchAccountDetail(acc)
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
        heading="Account"
        description={<HashDisplay value={props.accountName} mode="none" copyLabel="Copy account name" />}
      />

      {error() !== null ? <ErrorBanner title="Failed to load account" detail={error() ?? ""} /> : null}

      <Show
        when={detail()}
        fallback={
          <EmptyState
            placement="section"
            heading={loading() ? "Loading account…" : "No coin activity"}
            description={loading() ? undefined : `Account "${props.accountName}" has no indexed coin activity yet.`}
          />
        }
      >
        {(acc) => (
          <>
            <StatGroup
              aria-label="Account"
              stats={[
                {
                  label: "Balance",
                  value: `${formatKda(acc().totalBalance, 6)} KDA`,
                  description: `Across ${String(acc().chainAccounts.length)} ${acc().chainAccounts.length === 1 ? "chain" : "chains"}`,
                },
                { label: "Transfers", value: formatNumber(acc().transferTotal), description: "Coin transfers in and out" },
                { label: "Transactions", value: formatNumber(acc().txTotal), description: "Sent as the gas payer" },
              ]}
            />
            <Section title="Activity">
              <Tabs defaultValue="chains">
                <TabsList aria-label="Account activity">
                  <TabsTrigger value="chains">{`Chains and guards (${String(acc().chainAccounts.length)})`}</TabsTrigger>
                  <TabsTrigger value="transfers">{`Transfers (${String(acc().transferTotal)})`}</TabsTrigger>
                  <TabsTrigger value="txs">{`Transactions (${String(acc().txTotal)})`}</TabsTrigger>
                </TabsList>
                <TabsContent value="chains">
                  <DataTable
                    label="Chains"
                    density="compact"
                    columns={CHAIN_COLUMNS}
                    data={acc().chainAccounts}
                    getRowId={(c) => c.chainId}
                    empty="No chain balances indexed for this account."
                  />
                </TabsContent>
                <TabsContent value="transfers">
                  <DataTable
                    label="Transfers"
                    density="compact"
                    columns={TRANSFER_COLUMNS}
                    data={acc().transfers}
                    getRowId={(t) => `${t.requestKey}:${t.senderAccount}:${t.receiverAccount}:${t.amount}`}
                    empty="No transfers recorded for this account."
                  />
                </TabsContent>
                <TabsContent value="txs">
                  <DataTable
                    label="Transactions"
                    density="compact"
                    columns={TX_COLUMNS}
                    data={acc().transactions}
                    getRowId={(t) => t.hash}
                    empty="No transactions sent by this account."
                  />
                </TabsContent>
              </Tabs>
            </Section>
          </>
        )}
      </Show>
    </>
  );
}
