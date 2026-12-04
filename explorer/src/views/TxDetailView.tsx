import {
  Badge,
  Code,
  DataTable,
  type DataTableColumn,
  DescriptionList,
  EmptyState,
  HashDisplay,
  Inline,
  List,
  ListItem,
  PageHeader,
  Stack,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import { KeyRound } from "@barqjs/lucide/icons/key-round";

import {
  type EventItem,
  type TransferItem,
  type TxDetail,
  fetchTxDetail,
  formatKda,
  formatNumber,
  formatTimestamp,
  prettyJson,
  relativeTime,
  shortHash,
  txFeeKda,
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

const TRANSFER_COLUMNS: DataTableColumn<TransferItem>[] = [
  { id: "module", header: "Module", cell: (info) => <Code>{info.row.original.moduleName}</Code> },
  { id: "from", header: "From", cell: (info) => <AccountLink account={info.row.original.senderAccount} /> },
  { id: "to", header: "To", cell: (info) => <AccountLink account={info.row.original.receiverAccount} /> },
  {
    id: "amount",
    header: "Amount",
    align: "end",
    cell: (info) => (
      <Text as="span" numeric weight="medium">
        {`${formatKda(info.row.original.amount, 8)}${info.row.original.moduleName === "coin" ? " KDA" : ""}`}
      </Text>
    ),
  },
  {
    id: "cross",
    header: "Cross-chain",
    cell: (info) => (
      <Show when={info.row.original.crossChain} fallback="—">
        {(cc) => (
          <Inline gap={1} align="center">
            <ChainBadge chainId={cc().chainId} clickable={false} />
            <TxLink requestKey={cc().requestKey} />
          </Inline>
        )}
      </Show>
    ),
  },
];

const EVENT_COLUMNS: DataTableColumn<EventItem>[] = [
  {
    id: "index",
    header: "#",
    width: "3rem",
    cell: (info) => <Text as="span" numeric color="muted">{info.row.original.orderIndex}</Text>,
  },
  {
    id: "event",
    header: "Event",
    cell: (info) => (
      <Link to={{ kind: "events", name: info.row.original.qualifiedName, chain: null }}>
        <Code>{info.row.original.qualifiedName}</Code>
      </Link>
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
];

export function TxDetailView(props: { readonly requestKey: string }) {
  const [detail, setDetail] = createSignal<TxDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => props.requestKey,
    (rk) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchTxDetail(rk)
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
        leading={<Link to={{ kind: "txs", chain: null, account: null, q: null }}>All transactions</Link>}
        heading="Transaction"
        badges={<Show when={detail()}>{(tx) => <StatusBadge status={tx().status} />}</Show>}
        description={
          detail()
            ? `${formatTimestamp(detail()!.block?.creationTime ?? detail()!.creationTime)} (${relativeTime(detail()!.block?.creationTime ?? detail()!.creationTime)})`
            : undefined
        }
      />

      {error() !== null ? <ErrorBanner title="Failed to load transaction" detail={error() ?? ""} /> : null}

      <Show
        when={detail()}
        fallback={
          <EmptyState
            placement="section"
            heading={loading() ? "Loading transaction…" : "Transaction not found"}
            description={loading() ? undefined : `Request key "${props.requestKey}" is not in the index.`}
          />
        }
      >
        {(tx) => (
          <>
            <Section title="Overview">
              <DescriptionList
                density="compact"
                items={[
                  { id: "key", term: "Request key", details: <HashDisplay value={tx().hash} mode="none" copyLabel="Copy request key" /> },
                  { id: "status", term: "Status", details: <StatusBadge status={tx().status} /> },
                  {
                    id: "block",
                    term: "Block",
                    details: (
                      <Show when={tx().block} fallback="Pending in the mempool">
                        {(blk) => (
                          <Inline gap={2} align="center">
                            <BlockLink hash={blk().hash} height={blk().height} />
                            <Text as="span" size="xs" color="muted" mono>
                              {shortHash(blk().hash, 10, 8)}
                            </Text>
                          </Inline>
                        )}
                      </Show>
                    ),
                  },
                  {
                    id: "chain",
                    term: "Chain and network",
                    details: (
                      <Inline gap={2} align="center">
                        <ChainBadge chainId={tx().chainId} />
                        <Badge variant="secondary">{tx().networkId || "development"}</Badge>
                      </Inline>
                    ),
                  },
                  { id: "sender", term: "Sender, who pays gas", details: <AccountLink account={tx().sender} full /> },
                  {
                    id: "gas",
                    term: "Gas and fee",
                    details: (
                      <Text as="span" numeric>
                        {`${formatNumber(tx().gas)} of ${formatNumber(tx().gasLimit)} gas at ${tx().gasPrice} KDA · ${txFeeKda(tx().gas, tx().gasPrice)} KDA`}
                      </Text>
                    ),
                  },
                  {
                    id: "nonce",
                    term: "Nonce and TTL",
                    details: (
                      <Code>
                        {`${tx().nonce || "—"} · TTL ${formatNumber(tx().ttl)}s${tx().transactionId ? ` · TxId ${tx().transactionId}` : ""}`}
                      </Code>
                    ),
                  },
                ]}
              />
            </Section>

            <Section title="Result">
              <Stack gap={2}>
                <Show when={tx().goodResult !== null}>
                  <CodeBlock text={prettyJson(tx().goodResult)} />
                </Show>
                <Show when={tx().badResult !== null}>
                  <CodeBlock text={prettyJson(tx().badResult)} error />
                </Show>
                <Show when={tx().goodResult === null && tx().badResult === null}>
                  <Text as="p" size="sm" color="muted">
                    The transaction has not run yet.
                  </Text>
                </Show>
                <Show when={tx().continuation !== null}>
                  <Text as="span" size="xs" color="muted">
                    Continuation
                  </Text>
                  <CodeBlock text={prettyJson(tx().continuation)} />
                </Show>
              </Stack>
            </Section>

            <Section title={tx().kind === "cont" ? "Continuation" : "Code and data"}>
              <Stack gap={2}>
                <Show when={tx().kind === "exec"}>
                  <CodeBlock text={tx().code || "(empty)"} />
                </Show>
                <Show when={tx().kind === "cont"}>
                  <DescriptionList
                    density="compact"
                    items={[
                      { id: "pact", term: "Pact id", details: <Code>{tx().pactId ?? "—"}</Code> },
                      { id: "step", term: "Step", details: String(tx().step ?? 0) },
                      { id: "rollback", term: "Rollback", details: String(Boolean(tx().rollback)) },
                      ...(tx().proof
                        ? [{ id: "proof", term: "SPV proof", details: <HashDisplay value={tx().proof ?? ""} chars={16} /> }]
                        : []),
                    ]}
                  />
                </Show>
                <Text as="span" size="xs" color="muted">
                  Message data
                </Text>
                <CodeBlock text={prettyJson(tx().data) || "{}"} />
              </Stack>
            </Section>

            <Show when={tx().transfers.length > 0}>
              <Section title={`Transfers (${String(tx().transfers.length)})`}>
                <DataTable
                  label="Transfers"
                  density="compact"
                  columns={TRANSFER_COLUMNS}
                  data={tx().transfers}
                  getRowId={(t) => `${t.requestKey}:${t.senderAccount}:${t.receiverAccount}:${t.amount}`}
                />
              </Section>
            </Show>

            <Section title={`Events (${String(tx().events.length)})`}>
              <DataTable
                label="Events"
                density="compact"
                columns={EVENT_COLUMNS}
                data={tx().events}
                getRowId={(e) => String(e.orderIndex)}
                empty="This transaction emitted no events."
              />
            </Section>

            <Section title={`Signers and capabilities (${String(tx().signers.length)})`}>
              <Show when={tx().signers.length > 0} fallback={<EmptyState placement="section" heading="No signers" />}>
                <List aria-label="Signers" items={tx().signers.map((signer, i) => ({ id: String(i), signer, sig: tx().sigs[i] }))}>
                  {(row) => (
                    <ListItem
                      media={<KeyRound aria-hidden="true" />}
                      title={<HashDisplay value={row.signer.pubkey} chars={12} copyLabel="Copy public key" />}
                      meta={<Badge variant="outline">{row.signer.scheme || "ED25519"}</Badge>}
                      description={
                        row.signer.clist.length === 0 ? (
                          "Unscoped: signs for anything in the transaction"
                        ) : (
                          <Stack gap={0.5}>
                            {row.signer.clist.map((c) => (
                              <Code>{`(${c.name} ${c.args})`}</Code>
                            ))}
                          </Stack>
                        )
                      }
                      footer={
                        row.sig ? (
                          <Inline gap={1} align="center">
                            <Text as="span" size="xs" color="muted">
                              Signature
                            </Text>
                            <HashDisplay value={row.sig} chars={14} copyLabel="Copy signature" />
                          </Inline>
                        ) : undefined
                      }
                    />
                  )}
                </List>
              </Show>
            </Section>
          </>
        )}
      </Show>
    </>
  );
}
