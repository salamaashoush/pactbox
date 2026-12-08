import { unwrapPactCode } from "../lib/format.ts";
import type {
  AccountDetail,
  AccountSummary,
  BlockDetail,
  BlockNeighbor,
  BlockSummary,
  EventItem,
  GuardInfo,
  ModuleDetail,
  NetworkInfo,
  OverviewData,
  PageResult,
  TxDetail,
  TxSummary,
} from "./types.ts";

export class IndexerUnavailableError extends Error {
  constructor(message = "GraphQL indexer is not enabled on this node") {
    super(message);
    this.name = "IndexerUnavailableError";
  }
}

export function getApiBase(): string {
  if (typeof window === "undefined") return "";
  const params = new URLSearchParams(window.location.search);
  const override = params.get("node");
  if (override && /^https?:\/\//i.test(override)) {
    return override.replace(/\/+$/, "");
  }
  return "";
}

export interface RawGqlResponse {
  readonly status: number;
  readonly durationMs: number;
  readonly bytes: number;
  readonly text: string;
  readonly json: unknown;
}

export async function gqlRaw(
  query: string,
  variables?: Record<string, unknown>,
): Promise<RawGqlResponse> {
  const started = performance.now();
  const res = await fetch(`${getApiBase()}/graphql`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json" },
    body: JSON.stringify({ query, variables }),
  });
  const text = await res.text();
  const durationMs = Math.max(1, Math.round(performance.now() - started));
  let json: unknown = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = null;
  }
  return {
    status: res.status,
    durationMs,
    bytes: new TextEncoder().encode(text).length,
    text,
    json,
  };
}

export async function gql<T>(query: string, variables?: Record<string, unknown>): Promise<T> {
  const res = await fetch(`${getApiBase()}/graphql`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json" },
    body: JSON.stringify({ query, variables }),
  });
  if (res.status === 404 || res.status === 405) {
    throw new IndexerUnavailableError();
  }
  if (!res.ok) {
    throw new Error(`GraphQL request failed (HTTP ${res.status})`);
  }
  const body = (await res.json()) as { data?: T; errors?: readonly { message: string }[] };
  if (body.errors && body.errors.length > 0 && !body.data) {
    throw new Error(body.errors.map((e) => e.message).join("; "));
  }
  if (!body.data) {
    throw new Error("Empty GraphQL response");
  }
  return body.data;
}

export interface RawTxNode {
  hash: string;
  cmd: {
    meta: {
      chainId: number | string;
      sender: string;
      creationTime: string;
      gasLimit: number | string;
      gasPrice: string;
    };
    payload: {
      __typename?: string;
      code?: string | null;
      pactId?: string | null;
      step?: number | null;
    };
  };
  result: {
    __typename?: string;
    goodResult?: string | null;
    badResult?: string | null;
    gas?: number | string;
    eventCount?: number | string | null;
    status?: string | null;
    block?: { hash: string; height: number | string; creationTime: string } | null;
  };
}

export interface RawBlockNode {
  hash: string;
  chainId: number | string;
  height: number | string;
  creationTime: string;
  payloadHash: string;
  totalGasUsedInKda: string;
  parent?: { hash: string } | null;
  neighbors?: readonly BlockNeighbor[];
  transactions?: { totalCount: number } | null;
}

export function mapBlockSummary(node: RawBlockNode): BlockSummary {
  return {
    hash: node.hash,
    chainId: Number(node.chainId),
    height: Number(node.height),
    creationTime: node.creationTime,
    payloadHash: node.payloadHash,
    totalGasUsedInKda: node.totalGasUsedInKda,
    txCount: node.transactions?.totalCount ?? 0,
    parentHash: node.parent?.hash ?? null,
    neighbors: node.neighbors ?? [],
  };
}

export function mapTxSummary(n: RawTxNode): TxSummary {
  const isCont = n.cmd.payload.__typename === "ContinuationPayload" || Boolean(n.cmd.payload.pactId);
  const code = isCont
    ? `cont ${n.cmd.payload.pactId ?? ""} (step ${n.cmd.payload.step ?? 0})`
    : unwrapPactCode(n.cmd.payload.code).replace(/\s+/g, " ").trim();
  let status: "success" | "failure" | "pending" = "pending";
  if (n.result.__typename === "TransactionResult" || n.result.block) {
    status = n.result.badResult ? "failure" : "success";
  }
  return {
    hash: n.hash,
    chainId: Number(n.cmd.meta.chainId),
    sender: n.cmd.meta.sender,
    creationTime: n.result.block?.creationTime ?? n.cmd.meta.creationTime,
    gasLimit: Number(n.cmd.meta.gasLimit ?? 0),
    gasPrice: n.cmd.meta.gasPrice ?? "0",
    gas: Number(n.result.gas ?? 0),
    status,
    codePreview: code.slice(0, 120),
    kind: isCont ? "cont" : "exec",
    blockHash: n.result.block?.hash ?? null,
    blockHeight: n.result.block ? Number(n.result.block.height) : null,
    eventCount: Number(n.result.eventCount ?? 0),
  };
}

export const BLOCK_SUMMARY_FIELDS = `
  hash
  chainId
  height
  creationTime
  payloadHash
  totalGasUsedInKda
  parent { hash }
  neighbors { chainId hash }
  transactions(first: 1) { totalCount }
`;

export const TX_SUMMARY_FIELDS = `
  hash
  cmd {
    meta { chainId sender creationTime gasLimit gasPrice }
    payload {
      __typename
      ... on ExecutionPayload { code }
      ... on ContinuationPayload { pactId step }
    }
  }
  result {
    __typename
    ... on TransactionResult {
      goodResult
      badResult
      gas
      eventCount
      block { hash height creationTime }
    }
    ... on TransactionMempoolInfo { status }
  }
`;

export const TX_DETAIL_FIELDS = `
  hash
  sigs { sig }
  cmd {
    networkId
    nonce
    meta { chainId sender creationTime gasLimit gasPrice ttl }
    signers {
      pubkey
      scheme
      address
      clist { name args }
    }
    payload {
      __typename
      ... on ExecutionPayload { code data }
      ... on ContinuationPayload { data pactId step rollback proof }
    }
  }
  result {
    __typename
    ... on TransactionMempoolInfo { status }
    ... on TransactionResult {
      goodResult
      badResult
      gas
      continuation
      logs
      transactionId
      block { hash height chainId creationTime }
      events(first: 100) {
        edges {
          node {
            qualifiedName
            moduleName
            name
            parameterText
            chainId
            height
            requestKey
            orderIndex
          }
        }
      }
      transfers(first: 100) {
        edges {
          node {
            amount
            senderAccount
            receiverAccount
            moduleName
            chainId
            height
            requestKey
            creationTime
            crossChainTransfer { chainId requestKey }
          }
        }
      }
    }
  }
`;

export async function fetchOverview(): Promise<OverviewData> {
  const data = await gql<{
    networkInfo: NetworkInfo;
    lastBlockHeight: number | string | null;
    blocksFromDepth: { edges: { node: RawBlockNode }[] } | null;
    transactions: { edges: { node: RawTxNode }[] };
  }>(`
    query ExplorerOverview {
      networkInfo {
        networkId
        apiVersion
        coinsInCirculation
        transactionCount
        numberOfChains
        nodeChains
        countersOfEachChain {
          chainId
          blocksCount
          transactionCount
          totalGasUsedInKda
        }
      }
      lastBlockHeight
      blocksFromDepth(minimumDepth: 0, first: 80) {
        edges { node { ${BLOCK_SUMMARY_FIELDS} } }
      }
      transactions(first: 20) {
        edges { node { ${TX_SUMMARY_FIELDS} } }
      }
    }
  `);

  return {
    networkInfo: data.networkInfo,
    lastBlockHeight: Number(data.lastBlockHeight ?? 0),
    blocks: (data.blocksFromDepth?.edges ?? []).map(({ node }) => mapBlockSummary(node)),
    transactions: data.transactions.edges.map(({ node }) => mapTxSummary(node)),
  };
}

export async function fetchNetworkMetrics(): Promise<{
  networkInfo: NetworkInfo;
  lastBlockHeight: number;
}> {
  const data = await gql<{
    networkInfo: NetworkInfo;
    lastBlockHeight: number | string | null;
  }>(`
    query NetworkMetrics {
      networkInfo {
        networkId
        apiVersion
        coinsInCirculation
        transactionCount
        numberOfChains
        nodeChains
        countersOfEachChain {
          chainId
          blocksCount
          transactionCount
          totalGasUsedInKda
        }
      }
      lastBlockHeight
    }
  `);
  return {
    networkInfo: data.networkInfo,
    lastBlockHeight: Number(data.lastBlockHeight ?? 0),
  };
}

export async function fetchBlocks(opts: {
  chainId?: string | null;
  height?: number | null;
  after?: string | null;
  first?: number;
}): Promise<PageResult<BlockSummary>> {
  const first = opts.first ?? 25;
  const chainIds = opts.chainId ? [opts.chainId] : null;

  if (opts.height !== null && opts.height !== undefined && Number.isFinite(opts.height)) {
    const data = await gql<{
      blocksFromHeight: {
        totalCount: number;
        pageInfo: { hasNextPage: boolean; endCursor: string | null };
        edges: { node: RawBlockNode }[];
      };
    }>(
      `
      query BlocksAtHeight($h: Int!, $chainIds: [String!], $first: Int, $after: String) {
        blocksFromHeight(startHeight: $h, endHeight: $h, chainIds: $chainIds, first: $first, after: $after) {
          totalCount
          pageInfo { hasNextPage endCursor }
          edges { node { ${BLOCK_SUMMARY_FIELDS} } }
        }
      }
    `,
      { h: opts.height, chainIds, first, after: opts.after ?? null },
    );
    const conn = data.blocksFromHeight;
    return {
      items: conn.edges.map(({ node }) => mapBlockSummary(node)),
      totalCount: conn.totalCount,
      hasNextPage: conn.pageInfo.hasNextPage,
      endCursor: conn.pageInfo.endCursor,
    };
  }

  const data = await gql<{
    blocksFromDepth: {
      totalCount: number;
      pageInfo: { hasNextPage: boolean; endCursor: string | null };
      edges: { node: RawBlockNode }[];
    } | null;
  }>(
    `
    query BlocksList($chainIds: [String!], $first: Int, $after: String) {
      blocksFromDepth(minimumDepth: 0, chainIds: $chainIds, first: $first, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges { node { ${BLOCK_SUMMARY_FIELDS} } }
      }
    }
  `,
    { chainIds, first, after: opts.after ?? null },
  );

  const conn = data.blocksFromDepth;
  if (!conn) return { items: [], totalCount: 0, hasNextPage: false, endCursor: null };
  return {
    items: conn.edges.map(({ node }) => mapBlockSummary(node)),
    totalCount: conn.totalCount,
    hasNextPage: conn.pageInfo.hasNextPage,
    endCursor: conn.pageInfo.endCursor,
  };
}

export async function fetchBlockDetail(hash: string): Promise<BlockDetail | null> {
  const data = await gql<{
    block: {
      hash: string;
      chainId: number | string;
      height: number | string;
      creationTime: string;
      payloadHash: string;
      powHash: string;
      difficulty: number | string;
      nonce: string;
      coinbase: string;
      totalGasUsedInKda: string;
      parent: { hash: string; height: number | string } | null;
      neighbors: { chainId: string; hash: string }[];
      transactions: {
        totalCount: number;
        edges: { node: RawTxNode }[];
      };
      events: {
        totalCount: number;
        edges: {
          node: {
            qualifiedName: string;
            moduleName: string;
            name: string;
            parameterText: string;
            chainId: number | string;
            height: number | string;
            requestKey: string;
            orderIndex: number | string;
          };
        }[];
      };
    } | null;
  }>(
    `
    query BlockDetail($hash: String!) {
      block(hash: $hash) {
        hash
        chainId
        height
        creationTime
        payloadHash
        powHash
        difficulty
        nonce
        coinbase
        totalGasUsedInKda
        parent { hash height }
        neighbors { chainId hash }
        transactions(first: 50) {
          totalCount
          edges { node { ${TX_SUMMARY_FIELDS} } }
        }
        events(first: 50) {
          totalCount
          edges {
            node {
              qualifiedName
              moduleName
              name
              parameterText
              chainId
              height
              requestKey
              orderIndex
            }
          }
        }
      }
    }
  `,
    { hash },
  );

  const b = data.block;
  if (!b) return null;
  return {
    hash: b.hash,
    chainId: Number(b.chainId),
    height: Number(b.height),
    creationTime: b.creationTime,
    payloadHash: b.payloadHash,
    powHash: b.powHash,
    difficulty: String(b.difficulty),
    nonce: b.nonce,
    coinbase: b.coinbase,
    totalGasUsedInKda: b.totalGasUsedInKda,
    parent: b.parent ? { hash: b.parent.hash, height: Number(b.parent.height) } : null,
    neighbors: b.neighbors,
    transactions: b.transactions.edges.map(({ node }) => mapTxSummary(node)),
    txTotal: b.transactions.totalCount,
    events: b.events.edges.map(({ node }) => ({
      qualifiedName: node.qualifiedName,
      moduleName: node.moduleName,
      name: node.name,
      parameterText: node.parameterText,
      chainId: Number(node.chainId),
      height: Number(node.height),
      requestKey: node.requestKey,
      orderIndex: Number(node.orderIndex),
    })),
    eventTotal: b.events.totalCount,
  };
}

export async function fetchTransactions(opts: {
  chainId?: string | null;
  accountName?: string | null;
  codeSearch?: string | null;
  after?: string | null;
  first?: number;
}): Promise<PageResult<TxSummary>> {
  const first = opts.first ?? 25;

  if (opts.codeSearch && opts.codeSearch.trim().length > 0) {
    const data = await gql<{
      transactionsByPactCode: {
        pageInfo: { hasNextPage: boolean; endCursor: string | null };
        edges: {
          node: {
            requestKey: string;
            chainId: string;
            height: number | string;
            creationTime: string;
            code: string;
            badResult: string | null;
            gas: string;
          };
        }[];
      };
    }>(
      `
      query TxByCode($code: String!, $first: Int, $after: String) {
        transactionsByPactCode(pactCode: $code, first: $first, after: $after) {
          pageInfo { hasNextPage endCursor }
          edges {
            node {
              requestKey
              chainId
              height
              creationTime
              code
              badResult
              gas
            }
          }
        }
      }
    `,
      { code: opts.codeSearch.trim(), first, after: opts.after ?? null },
    );
    const conn = data.transactionsByPactCode;
    return {
      items: conn.edges.map(({ node }) => ({
        hash: node.requestKey,
        chainId: Number(node.chainId),
        sender: "",
        creationTime: node.creationTime,
        gasLimit: 0,
        gasPrice: "0",
        gas: Number(node.gas ?? 0),
        status: node.badResult ? "failure" : "success",
        codePreview: unwrapPactCode(node.code).replace(/\s+/g, " ").trim().slice(0, 120),
        kind: "exec",
        blockHash: null,
        blockHeight: Number(node.height),
        eventCount: 0,
      })),
      totalCount: conn.edges.length,
      hasNextPage: conn.pageInfo.hasNextPage,
      endCursor: conn.pageInfo.endCursor,
    };
  }

  const data = await gql<{
    transactions: {
      totalCount: number;
      pageInfo: { hasNextPage: boolean; endCursor: string | null };
      edges: { node: RawTxNode }[];
    };
  }>(
    `
    query TxList($chainId: String, $accountName: String, $first: Int, $after: String) {
      transactions(chainId: $chainId, accountName: $accountName, first: $first, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges { node { ${TX_SUMMARY_FIELDS} } }
      }
    }
  `,
    {
      chainId: opts.chainId || null,
      accountName: opts.accountName || null,
      first,
      after: opts.after ?? null,
    },
  );

  const conn = data.transactions;
  return {
    items: conn.edges.map(({ node }) => mapTxSummary(node)),
    totalCount: conn.totalCount,
    hasNextPage: conn.pageInfo.hasNextPage,
    endCursor: conn.pageInfo.endCursor,
  };
}

export interface RawTxDetail {
  hash: string;
  sigs: { sig: string }[];
  cmd: {
    networkId: string;
    nonce: string;
    meta: {
      chainId: number | string;
      sender: string;
      creationTime: string;
      gasLimit: number | string;
      gasPrice: string;
      ttl: number | string;
    };
    signers: {
      pubkey: string;
      scheme: string | null;
      address: string | null;
      clist: { name: string; args: string }[];
    }[];
    payload: {
      __typename?: string;
      code?: string | null;
      data?: string;
      pactId?: string | null;
      step?: number | null;
      rollback?: boolean | null;
      proof?: string | null;
    };
  };
  result: {
    __typename?: string;
    status?: string | null;
    goodResult?: string | null;
    badResult?: string | null;
    gas?: number | string;
    continuation?: string | null;
    logs?: string | null;
    transactionId?: number | string | null;
    block?: {
      hash: string;
      height: number | string;
      chainId: number | string;
      creationTime: string;
    } | null;
    events?: {
      edges: (
        | {
            node: {
              qualifiedName: string;
              moduleName: string;
              name: string;
              parameterText: string;
              chainId: number | string;
              height: number | string;
              requestKey: string;
              orderIndex: number | string;
            };
          }
        | null
      )[];
    };
    transfers?: {
      edges: (
        | {
            node: {
              amount: string;
              senderAccount: string;
              receiverAccount: string;
              moduleName: string;
              chainId: number | string;
              height: number | string;
              requestKey: string;
              creationTime: string;
              crossChainTransfer?: {
                chainId: number | string;
                requestKey: string;
              } | null;
            };
          }
        | null
      )[];
    };
  };
}

export function mapTxDetail(tx: RawTxDetail): TxDetail {
  const isCont = tx.cmd.payload.__typename === "ContinuationPayload" || Boolean(tx.cmd.payload.pactId);
  let status: "success" | "failure" | "pending" = "pending";
  if (tx.result.__typename === "TransactionResult" || tx.result.block) {
    status = tx.result.badResult ? "failure" : "success";
  }

  return {
    hash: tx.hash,
    networkId: tx.cmd.networkId,
    nonce: tx.cmd.nonce,
    chainId: Number(tx.cmd.meta.chainId),
    sender: tx.cmd.meta.sender,
    creationTime: tx.cmd.meta.creationTime,
    gasLimit: Number(tx.cmd.meta.gasLimit ?? 0),
    gasPrice: tx.cmd.meta.gasPrice ?? "0",
    ttl: Number(tx.cmd.meta.ttl ?? 0),
    kind: isCont ? "cont" : "exec",
    code: isCont ? null : unwrapPactCode(tx.cmd.payload.code),
    data: tx.cmd.payload.data ?? "{}",
    pactId: tx.cmd.payload.pactId ?? null,
    step: tx.cmd.payload.step ?? null,
    rollback: tx.cmd.payload.rollback ?? null,
    proof: tx.cmd.payload.proof ?? null,
    signers: tx.cmd.signers,
    sigs: tx.sigs.map((s) => s.sig),
    status,
    goodResult: tx.result.goodResult ?? null,
    badResult: tx.result.badResult ?? null,
    gas: Number(tx.result.gas ?? 0),
    continuation: tx.result.continuation ?? null,
    logs: tx.result.logs ?? null,
    transactionId: tx.result.transactionId != null ? String(tx.result.transactionId) : null,
    block: tx.result.block
      ? {
          hash: tx.result.block.hash,
          height: Number(tx.result.block.height),
          chainId: Number(tx.result.block.chainId),
          creationTime: tx.result.block.creationTime,
        }
      : null,
    events: (tx.result.events?.edges ?? [])
      .filter((e): e is NonNullable<typeof e> => e !== null)
      .map(({ node }) => ({
        qualifiedName: node.qualifiedName,
        moduleName: node.moduleName,
        name: node.name,
        parameterText: node.parameterText,
        chainId: Number(node.chainId),
        height: Number(node.height),
        requestKey: node.requestKey,
        orderIndex: Number(node.orderIndex),
      })),
    transfers: (tx.result.transfers?.edges ?? [])
      .filter((e): e is NonNullable<typeof e> => e !== null)
      .map(({ node }) => ({
        amount: node.amount,
        senderAccount: node.senderAccount,
        receiverAccount: node.receiverAccount,
        moduleName: node.moduleName,
        chainId: Number(node.chainId),
        height: Number(node.height),
        requestKey: node.requestKey,
        creationTime: node.creationTime,
        crossChain: node.crossChainTransfer
          ? {
              chainId: Number(node.crossChainTransfer.chainId),
              requestKey: node.crossChainTransfer.requestKey,
            }
          : null,
      })),
  };
}

export async function fetchTxDetail(requestKey: string): Promise<TxDetail | null> {
  const data = await gql<{ transaction: RawTxDetail | null }>(
    `
    query TxDetail($rk: String!) {
      transaction(requestKey: $rk) { ${TX_DETAIL_FIELDS} }
    }
  `,
    { rk: requestKey },
  );
  return data.transaction ? mapTxDetail(data.transaction) : null;
}

export function parseGuardRaw(raw: string): GuardInfo {
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (Array.isArray(parsed.keys) && typeof parsed.pred === "string") {
      return {
        kind: "keyset",
        raw,
        keys: parsed.keys.map(String),
        predicate: parsed.pred,
      };
    }
    if (typeof parsed.fun === "string") {
      return {
        kind: "user",
        raw,
        fun: parsed.fun,
        args: Array.isArray(parsed.args) ? parsed.args.map((a) => JSON.stringify(a)) : [],
      };
    }
    if (typeof parsed.moduleName === "object" && parsed.moduleName !== null) {
      const m = parsed.moduleName as { namespace?: string | null; name?: string };
      const modName = m.namespace ? `${m.namespace}.${m.name ?? ""}` : (m.name ?? "");
      return {
        kind: "module",
        raw,
        moduleName: modName,
        guardName: typeof parsed.name === "string" ? parsed.name : "",
      };
    }
  } catch {
    // Fall through to raw representation.
  }
  return { kind: "raw", raw };
}

export async function fetchAccountDetail(accountName: string): Promise<AccountDetail | null> {
  const data = await gql<{
    fungibleAccount: {
      accountName: string;
      fungibleName: string;
      totalBalance: string;
      chainAccounts: {
        chainId: string;
        balance: number;
        guard: {
          __typename?: string;
          raw: string;
          keys?: string[];
          predicate?: string;
          fun?: string;
          args?: string[];
        };
      }[];
      transactions: { totalCount: number; edges: { node: RawTxNode }[] };
      transfers: {
        totalCount: number;
        edges: {
          node: {
            amount: string;
            senderAccount: string;
            receiverAccount: string;
            moduleName: string;
            chainId: number | string;
            height: number | string;
            requestKey: string;
            creationTime: string;
            crossChainTransfer?: { chainId: number | string; requestKey: string } | null;
          };
        }[];
      };
    } | null;
  }>(
    `
    query AccountDetail($account: String!) {
      fungibleAccount(accountName: $account, fungibleName: "coin") {
        accountName
        fungibleName
        totalBalance
        chainAccounts {
          chainId
          balance
          guard {
            __typename
            raw
            ... on KeysetGuard { keys predicate }
            ... on UserGuard { fun args }
          }
        }
        transactions(first: 25) {
          totalCount
          edges { node { ${TX_SUMMARY_FIELDS} } }
        }
        transfers(first: 25) {
          totalCount
          edges {
            node {
              amount
              senderAccount
              receiverAccount
              moduleName
              chainId
              height
              requestKey
              creationTime
              crossChainTransfer { chainId requestKey }
            }
          }
        }
      }
    }
  `,
    { account: accountName },
  );

  const acc = data.fungibleAccount;
  if (!acc) return null;
  return {
    accountName: acc.accountName,
    fungibleName: acc.fungibleName,
    totalBalance: String(acc.totalBalance),
    chainAccounts: acc.chainAccounts.map((c) => {
      let guard: GuardInfo;
      if (c.guard.__typename === "KeysetGuard") {
        guard = {
          kind: "keyset",
          raw: c.guard.raw,
          keys: c.guard.keys ?? [],
          predicate: c.guard.predicate ?? "keys-all",
        };
      } else if (c.guard.__typename === "UserGuard") {
        guard = {
          kind: "user",
          raw: c.guard.raw,
          fun: c.guard.fun ?? "",
          args: c.guard.args ?? [],
        };
      } else {
        guard = parseGuardRaw(c.guard.raw);
      }
      return { chainId: c.chainId, balance: c.balance, guard };
    }),
    transactions: acc.transactions.edges.map(({ node }) => mapTxSummary(node)),
    txTotal: acc.transactions.totalCount,
    transfers: acc.transfers.edges.map(({ node }) => ({
      amount: node.amount,
      senderAccount: node.senderAccount,
      receiverAccount: node.receiverAccount,
      moduleName: node.moduleName,
      chainId: Number(node.chainId),
      height: Number(node.height),
      requestKey: node.requestKey,
      creationTime: node.creationTime,
      crossChain: node.crossChainTransfer
        ? {
            chainId: Number(node.crossChainTransfer.chainId),
            requestKey: node.crossChainTransfer.requestKey,
          }
        : null,
    })),
    transferTotal: acc.transfers.totalCount,
  };
}

export async function fetchAccountsByPublicKey(publicKey: string): Promise<readonly AccountSummary[]> {
  const data = await gql<{
    fungibleAccountsByPublicKey: {
      accountName: string;
      totalBalance: string;
      chainAccounts: { chainId: string }[];
    }[];
  }>(
    `
    query AccountsByPubKey($pk: String!) {
      fungibleAccountsByPublicKey(publicKey: $pk, fungibleName: "coin") {
        accountName
        totalBalance
        chainAccounts { chainId }
      }
    }
  `,
    { pk: publicKey },
  );
  return data.fungibleAccountsByPublicKey.map((a) => ({
    accountName: a.accountName,
    totalBalance: String(a.totalBalance),
    chainCount: a.chainAccounts.length,
  }));
}

export async function fetchEvents(opts: {
  qualifiedEventName?: string | null;
  moduleName?: string | null;
  chainId?: string | null;
  parametersFilter?: string | null;
  after?: string | null;
  first?: number;
}): Promise<PageResult<EventItem>> {
  const first = opts.first ?? 30;
  const data = await gql<{
    events: {
      totalCount: number;
      pageInfo: { hasNextPage: boolean; endCursor: string | null };
      edges: {
        node: {
          qualifiedName: string;
          moduleName: string;
          name: string;
          parameterText: string;
          chainId: number | string;
          height: number | string;
          requestKey: string;
          orderIndex: number | string;
          block: { hash: string; creationTime: string };
        };
      }[];
    };
  }>(
    `
    query EventsList(
      $qualified: String
      $module: String
      $chainId: String
      $params: String
      $first: Int
      $after: String
    ) {
      events(
        qualifiedEventName: $qualified
        moduleName: $module
        chainId: $chainId
        parametersFilter: $params
        first: $first
        after: $after
      ) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges {
          node {
            qualifiedName
            moduleName
            name
            parameterText
            chainId
            height
            requestKey
            orderIndex
            block { hash creationTime }
          }
        }
      }
    }
  `,
    {
      qualified: opts.qualifiedEventName || null,
      module: opts.qualifiedEventName ? null : opts.moduleName || null,
      chainId: opts.chainId || null,
      params: opts.parametersFilter || null,
      first,
      after: opts.after ?? null,
    },
  );
  const conn = data.events;
  return {
    items: conn.edges.map(({ node }) => ({
      qualifiedName: node.qualifiedName,
      moduleName: node.moduleName,
      name: node.name,
      parameterText: node.parameterText,
      chainId: Number(node.chainId),
      height: Number(node.height),
      requestKey: node.requestKey,
      orderIndex: Number(node.orderIndex),
      blockHash: node.block.hash,
      creationTime: node.block.creationTime,
    })),
    totalCount: conn.totalCount,
    hasNextPage: conn.pageInfo.hasNextPage,
    endCursor: conn.pageInfo.endCursor,
  };
}

export async function runPactQuery(
  chainId: string,
  code: string,
): Promise<{ status: string; result: unknown; error: string | null }> {
  const data = await gql<{
    pactQuery: { status: string; result: string | null; error: string | null }[];
  }>(
    `
    query RunPact($q: [PactQuery!]!) {
      pactQuery(pactQuery: $q) { status result error }
    }
  `,
    { q: [{ chainId, code }] },
  );
  const item = data.pactQuery[0];
  if (!item) return { status: "error", result: null, error: "Empty Pact query response" };
  let parsed: unknown = item.result;
  if (item.result) {
    try {
      parsed = JSON.parse(item.result);
    } catch {
      parsed = item.result;
    }
  }
  return { status: item.status, result: parsed, error: item.error };
}

export async function probeHashType(hash: string): Promise<"tx" | "block" | null> {
  try {
    const data = await gql<{ tx: { hash: string } | null; blk: { hash: string } | null }>(
      `
      query ProbeHash($h: String!) {
        tx: transaction(requestKey: $h) { hash }
        blk: block(hash: $h) { hash }
      }
    `,
      { h: hash },
    );
    if (data.tx) return "tx";
    if (data.blk) return "block";
    return null;
  } catch {
    return null;
  }
}

export interface SchemaFieldSummary {
  readonly name: string;
  readonly description: string | null;
  readonly args: readonly { readonly name: string; readonly type: string }[];
  readonly type: string;
}

export interface IntrospectionSummary {
  readonly queries: readonly SchemaFieldSummary[];
  readonly subscriptions: readonly SchemaFieldSummary[];
  readonly types: readonly { readonly name: string; readonly kind: string; readonly fieldCount: number }[];
}

interface RawTypeRef {
  kind: string;
  name?: string | null;
  ofType?: RawTypeRef | null;
}

function formatTypeRef(ref: RawTypeRef | null | undefined): string {
  if (!ref) return "Unknown";
  if (ref.kind === "NON_NULL") return `${formatTypeRef(ref.ofType)}!`;
  if (ref.kind === "LIST") return `[${formatTypeRef(ref.ofType)}]`;
  return ref.name ?? ref.kind;
}

export async function fetchIntrospectionSchema(): Promise<IntrospectionSummary> {
  interface RawField {
    name: string;
    description: string | null;
    args: { name: string; type: RawTypeRef }[];
    type: RawTypeRef;
  }
  const data = await gql<{
    __schema: {
      queryType: { fields: RawField[] } | null;
      subscriptionType: { fields: RawField[] } | null;
      types: { name: string; kind: string; fields: { name: string }[] | null }[];
    };
  }>(`
    query ExplorerIntrospection {
      __schema {
        queryType {
          fields {
            name
            description
            args { name type { kind name ofType { kind name ofType { kind name } } } }
            type { kind name ofType { kind name ofType { kind name } } }
          }
        }
        subscriptionType {
          fields {
            name
            description
            args { name type { kind name ofType { kind name ofType { kind name } } } }
            type { kind name ofType { kind name ofType { kind name } } }
          }
        }
        types {
          name
          kind
          fields { name }
        }
      }
    }
  `);

  const mapField = (f: RawField): SchemaFieldSummary => ({
    name: f.name,
    description: f.description,
    args: f.args.map((a) => ({ name: a.name, type: formatTypeRef(a.type) })),
    type: formatTypeRef(f.type),
  });

  return {
    queries: (data.__schema.queryType?.fields ?? []).map(mapField),
    subscriptions: (data.__schema.subscriptionType?.fields ?? []).map(mapField),
    types: data.__schema.types
      .filter((t) => !t.name.startsWith("__"))
      .map((t) => ({ name: t.name, kind: t.kind, fieldCount: t.fields?.length ?? 0 }))
      .sort((a, b) => a.name.localeCompare(b.name)),
  };
}

export function parseModuleDetail(chainId: string, name: string, raw: unknown): ModuleDetail | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const code = typeof obj.code === "string" ? obj.code : "";
  const hash = typeof obj.hash === "string" ? obj.hash : "";
  const keyset = typeof obj.keyset === "string" ? obj.keyset : null;
  const interfaces = Array.isArray(obj.interfaces) ? obj.interfaces.map(String) : [];
  const blessed = Array.isArray(obj.blessed) ? obj.blessed.map(String) : [];
  return {
    name: typeof obj.name === "string" ? obj.name : name,
    chainId,
    hash,
    code,
    keyset,
    interfaces,
    blessed,
  };
}
