/**
 * Typed client for the embedded Kadena Chainweb Indexer GraphQL API (`/graphql`)
 * and Chainweb Service API (`/info`, `/chainweb/0.0/<net>/cut`).
 */

export interface ChainCounter {
  readonly chainId: string;
  readonly blocksCount: number;
  readonly transactionCount: number;
  readonly totalGasUsedInKda: string;
}

export interface NetworkInfo {
  readonly networkId: string;
  readonly apiVersion: string;
  readonly coinsInCirculation: number;
  readonly transactionCount: number;
  readonly numberOfChains: number;
  readonly nodeChains: readonly string[];
  readonly countersOfEachChain: readonly ChainCounter[];
}

export interface BlockSummary {
  readonly hash: string;
  readonly chainId: number;
  readonly height: number;
  readonly creationTime: string;
  readonly payloadHash: string;
  readonly totalGasUsedInKda: string;
  readonly txCount: number;
}

export interface BlockNeighbor {
  readonly chainId: string;
  readonly hash: string;
}

export interface TxSummary {
  readonly hash: string;
  readonly chainId: number;
  readonly sender: string;
  readonly creationTime: string;
  readonly gasLimit: number;
  readonly gasPrice: string;
  readonly gas: number;
  readonly status: "success" | "failure" | "pending";
  readonly codePreview: string;
  readonly kind: "exec" | "cont";
  readonly blockHash: string | null;
  readonly blockHeight: number | null;
  readonly eventCount: number;
}

export interface TxCapability {
  readonly name: string;
  readonly args: string;
}

export interface TxSigner {
  readonly pubkey: string;
  readonly scheme: string | null;
  readonly address: string | null;
  readonly clist: readonly TxCapability[];
}

export interface EventItem {
  readonly qualifiedName: string;
  readonly moduleName: string;
  readonly name: string;
  readonly parameterText: string;
  readonly chainId: number;
  readonly height: number;
  readonly requestKey: string;
  readonly orderIndex: number;
  readonly blockHash?: string;
  readonly creationTime?: string;
}

export interface TransferItem {
  readonly amount: string;
  readonly senderAccount: string;
  readonly receiverAccount: string;
  readonly moduleName: string;
  readonly chainId: number;
  readonly height: number;
  readonly requestKey: string;
  readonly creationTime: string;
  readonly crossChain?: {
    readonly chainId: number;
    readonly requestKey: string;
  } | null;
}

export interface TxDetail {
  readonly hash: string;
  readonly networkId: string;
  readonly nonce: string;
  readonly chainId: number;
  readonly sender: string;
  readonly creationTime: string;
  readonly gasLimit: number;
  readonly gasPrice: string;
  readonly ttl: number;
  readonly kind: "exec" | "cont";
  readonly code: string | null;
  readonly data: string;
  readonly pactId: string | null;
  readonly step: number | null;
  readonly rollback: boolean | null;
  readonly proof: string | null;
  readonly signers: readonly TxSigner[];
  readonly sigs: readonly string[];
  readonly status: "success" | "failure" | "pending";
  readonly goodResult: string | null;
  readonly badResult: string | null;
  readonly gas: number;
  readonly continuation: string | null;
  readonly logs: string | null;
  readonly transactionId: string | null;
  readonly block: {
    readonly hash: string;
    readonly height: number;
    readonly chainId: number;
    readonly creationTime: string;
  } | null;
  readonly events: readonly EventItem[];
  readonly transfers: readonly TransferItem[];
}

export interface BlockDetail {
  readonly hash: string;
  readonly chainId: number;
  readonly height: number;
  readonly creationTime: string;
  readonly payloadHash: string;
  readonly powHash: string;
  readonly difficulty: string;
  readonly nonce: string;
  readonly coinbase: string;
  readonly totalGasUsedInKda: string;
  readonly parent: { readonly hash: string; readonly height: number } | null;
  readonly neighbors: readonly BlockNeighbor[];
  readonly transactions: readonly TxSummary[];
  readonly txTotal: number;
  readonly events: readonly EventItem[];
  readonly eventTotal: number;
}

export interface GuardInfo {
  readonly kind: "keyset" | "user" | "raw";
  readonly raw: string;
  readonly keys?: readonly string[];
  readonly predicate?: string;
  readonly fun?: string;
  readonly args?: readonly string[];
}

export interface ChainAccountHolding {
  readonly chainId: string;
  readonly balance: number;
  readonly guard: GuardInfo;
}

export interface AccountDetail {
  readonly accountName: string;
  readonly fungibleName: string;
  readonly totalBalance: string;
  readonly chainAccounts: readonly ChainAccountHolding[];
  readonly transactions: readonly TxSummary[];
  readonly txTotal: number;
  readonly transfers: readonly TransferItem[];
  readonly transferTotal: number;
}

export interface PageResult<T> {
  readonly items: readonly T[];
  readonly totalCount: number;
  readonly hasNextPage: boolean;
  readonly endCursor: string | null;
}

export interface NodeFallbackInfo {
  readonly networkId: string;
  readonly chains: readonly string[];
  readonly height: number | null;
}

export class IndexerUnavailableError extends Error {
  constructor(message = "GraphQL indexer is not enabled on this node") {
    super(message);
    this.name = "IndexerUnavailableError";
  }
}

function getBaseUrl(): string {
  const params = new URLSearchParams(window.location.search);
  const override = params.get("node");
  if (override && /^https?:\/\//i.test(override)) {
    return override.replace(/\/+$/, "");
  }
  return "";
}

export function getApiBase(): string {
  return getBaseUrl();
}

export async function gql<T>(query: string, variables?: Record<string, unknown>): Promise<T> {
  const res = await fetch(`${getBaseUrl()}/graphql`, {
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

export async function fetchNodeFallback(): Promise<NodeFallbackInfo | null> {
  try {
    const infoRes = await fetch(`${getBaseUrl()}/info`);
    if (!infoRes.ok) return null;
    const info = (await infoRes.json()) as {
      nodeVersion?: string;
      nodeChains?: string[];
    };
    const networkId = info.nodeVersion ?? "development";
    const chains = info.nodeChains ?? [];
    let height: number | null = null;
    try {
      const cutRes = await fetch(`${getBaseUrl()}/chainweb/0.0/${encodeURIComponent(networkId)}/cut`);
      if (cutRes.ok) {
        const cut = (await cutRes.json()) as { height?: number };
        if (typeof cut.height === "number") height = cut.height;
      }
    } catch {
      // Ignore cut errors when node is booting.
    }
    return { networkId, chains, height };
  } catch {
    return null;
  }
}

export function unwrapPactCode(raw: string | null | undefined): string {
  if (!raw) return "";
  const trimmed = raw.trim();
  if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (typeof parsed === "string") return parsed;
    } catch {
      // Return raw string below.
    }
  }
  return raw;
}

export function prettyJson(raw: string | null | undefined): string {
  if (!raw) return "";
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

interface RawTxNode {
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

function mapTxSummary(n: RawTxNode): TxSummary {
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

const TX_SUMMARY_FIELDS = `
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

export interface OverviewData {
  readonly networkInfo: NetworkInfo;
  readonly lastBlockHeight: number;
  readonly blocks: readonly BlockSummary[];
  readonly transactions: readonly TxSummary[];
}

export async function fetchOverview(): Promise<OverviewData> {
  const data = await gql<{
    networkInfo: NetworkInfo;
    lastBlockHeight: number | string | null;
    blocksFromDepth: {
      edges: {
        node: {
          hash: string;
          chainId: number | string;
          height: number | string;
          creationTime: string;
          payloadHash: string;
          totalGasUsedInKda: string;
          transactions: { totalCount: number };
        };
      }[];
    } | null;
    transactions: {
      edges: { node: RawTxNode }[];
    };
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
      blocksFromDepth(minimumDepth: 0, first: 12) {
        edges {
          node {
            hash
            chainId
            height
            creationTime
            payloadHash
            totalGasUsedInKda
            transactions(first: 1) { totalCount }
          }
        }
      }
      transactions(first: 12) {
        edges { node { ${TX_SUMMARY_FIELDS} } }
      }
    }
  `);

  const blocks: BlockSummary[] = (data.blocksFromDepth?.edges ?? []).map(({ node }) => ({
    hash: node.hash,
    chainId: Number(node.chainId),
    height: Number(node.height),
    creationTime: node.creationTime,
    payloadHash: node.payloadHash,
    totalGasUsedInKda: node.totalGasUsedInKda,
    txCount: node.transactions.totalCount,
  }));

  return {
    networkInfo: data.networkInfo,
    lastBlockHeight: Number(data.lastBlockHeight ?? 0),
    blocks,
    transactions: data.transactions.edges.map(({ node }) => mapTxSummary(node)),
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
        edges: {
          node: {
            hash: string;
            chainId: number | string;
            height: number | string;
            creationTime: string;
            payloadHash: string;
            totalGasUsedInKda: string;
            transactions: { totalCount: number };
          };
        }[];
      };
    }>(
      `
      query BlocksAtHeight($h: Int!, $chainIds: [String!], $first: Int, $after: String) {
        blocksFromHeight(startHeight: $h, endHeight: $h, chainIds: $chainIds, first: $first, after: $after) {
          totalCount
          pageInfo { hasNextPage endCursor }
          edges {
            node {
              hash
              chainId
              height
              creationTime
              payloadHash
              totalGasUsedInKda
              transactions(first: 1) { totalCount }
            }
          }
        }
      }
    `,
      { h: opts.height, chainIds, first, after: opts.after ?? null },
    );
    const conn = data.blocksFromHeight;
    return {
      items: conn.edges.map(({ node }) => ({
        hash: node.hash,
        chainId: Number(node.chainId),
        height: Number(node.height),
        creationTime: node.creationTime,
        payloadHash: node.payloadHash,
        totalGasUsedInKda: node.totalGasUsedInKda,
        txCount: node.transactions.totalCount,
      })),
      totalCount: conn.totalCount,
      hasNextPage: conn.pageInfo.hasNextPage,
      endCursor: conn.pageInfo.endCursor,
    };
  }

  const data = await gql<{
    blocksFromDepth: {
      totalCount: number;
      pageInfo: { hasNextPage: boolean; endCursor: string | null };
      edges: {
        node: {
          hash: string;
          chainId: number | string;
          height: number | string;
          creationTime: string;
          payloadHash: string;
          totalGasUsedInKda: string;
          transactions: { totalCount: number };
        };
      }[];
    } | null;
  }>(
    `
    query BlocksList($chainIds: [String!], $first: Int, $after: String) {
      blocksFromDepth(minimumDepth: 0, chainIds: $chainIds, first: $first, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges {
          node {
            hash
            chainId
            height
            creationTime
            payloadHash
            totalGasUsedInKda
            transactions(first: 1) { totalCount }
          }
        }
      }
    }
  `,
    { chainIds, first, after: opts.after ?? null },
  );

  const conn = data.blocksFromDepth;
  if (!conn) return { items: [], totalCount: 0, hasNextPage: false, endCursor: null };
  return {
    items: conn.edges.map(({ node }) => ({
      hash: node.hash,
      chainId: Number(node.chainId),
      height: Number(node.height),
      creationTime: node.creationTime,
      payloadHash: node.payloadHash,
      totalGasUsedInKda: node.totalGasUsedInKda,
      txCount: node.transactions.totalCount,
    })),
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
            canonical: boolean;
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

export async function fetchTxDetail(requestKey: string): Promise<TxDetail | null> {
  const data = await gql<{
    transaction: {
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
    } | null;
  }>(
    `
    query TxDetail($rk: String!) {
      transaction(requestKey: $rk) {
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
      }
    }
  `,
    { rk: requestKey },
  );

  const tx = data.transaction;
  if (!tx) return null;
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
      transactions: {
        totalCount: number;
        edges: { node: RawTxNode }[];
      };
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
      const guard: GuardInfo =
        c.guard.__typename === "KeysetGuard"
          ? {
              kind: "keyset",
              raw: c.guard.raw,
              keys: c.guard.keys ?? [],
              predicate: c.guard.predicate ?? "",
            }
          : c.guard.__typename === "UserGuard"
            ? {
                kind: "user",
                raw: c.guard.raw,
                fun: c.guard.fun ?? "",
                args: c.guard.args ?? [],
              }
            : { kind: "raw", raw: c.guard.raw };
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

export async function fetchEvents(opts: {
  qualifiedEventName?: string | null;
  moduleName?: string | null;
  chainId?: string | null;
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
    query EventsList($qualified: String, $module: String, $chainId: String, $first: Int, $after: String) {
      events(
        qualifiedEventName: $qualified
        moduleName: $module
        chainId: $chainId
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

export async function probeHashType(hash: string): Promise<"tx" | "block" | null> {
  try {
    const data = await gql<{
      tx: { hash: string } | null;
      blk: { hash: string } | null;
    }>(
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

export function shortHash(value: string, head = 10, tail = 8): string {
  if (value.length <= head + tail + 3) return value;
  return `${value.slice(0, head)}…${value.slice(-tail)}`;
}

export function formatNumber(n: number | string): string {
  const num = typeof n === "number" ? n : Number(n);
  if (!Number.isFinite(num)) return String(n);
  return num.toLocaleString("en-US");
}

export function formatKda(value: number | string, maxFraction = 6): string {
  const raw = typeof value === "number" ? String(value) : value.trim();
  const num = Number(raw);
  if (!Number.isFinite(num)) return raw;
  return num.toLocaleString("en-US", {
    minimumFractionDigits: 0,
    maximumFractionDigits: maxFraction,
  });
}

/** Gas times its price, exactly: a fee is a decimal, and a float misprints one. */
export function txFeeKda(gas: number, gasPrice: string): string {
  const price = /^(\d+)(?:\.(\d+))?(?:e([+-]?\d+))?$/i.exec(gasPrice.trim());
  if (price === null || !Number.isSafeInteger(gas) || gas < 0) return "0";
  const fraction = price[2] ?? "";
  const scale = fraction.length - Number(price[3] ?? 0);
  const digits = `${price[1]}${fraction}${scale < 0 ? "0".repeat(-scale) : ""}`;
  const places = Math.max(scale, 0);
  const units = (BigInt(gas) * BigInt(digits)).toString().padStart(places + 1, "0");
  const whole = units.slice(0, units.length - places);
  const rest = units.slice(units.length - places).replace(/0+$/, "");
  return rest === "" ? whole : `${whole}.${rest}`;
}

export function formatTimestamp(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("en-US", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function relativeTime(iso: string): string {
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return iso;
  const diffSec = Math.round((Date.now() - ms) / 1000);
  if (diffSec < 0) return "just now";
  if (diffSec < 5) return "just now";
  if (diffSec < 60) return `${diffSec}s ago`;
  const min = Math.floor(diffSec / 60);
  if (min < 60) return `${min}m ago`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return `${hr}h ago`;
  const days = Math.floor(hr / 24);
  return `${days}d ago`;
}
