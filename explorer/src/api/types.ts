/**
 * Shared domain types across GraphQL, WebSocket subscriptions, REST-only
 * fallback, and Devnet control endpoints.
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

export interface BlockNeighbor {
  readonly chainId: string;
  readonly hash: string;
}

export interface BlockSummary {
  readonly hash: string;
  readonly chainId: number;
  readonly height: number;
  readonly creationTime: string;
  readonly payloadHash: string;
  readonly totalGasUsedInKda: string;
  readonly txCount: number;
  readonly parentHash?: string | null;
  readonly neighbors?: readonly BlockNeighbor[];
  readonly hasContinuation?: boolean;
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
  readonly kind: "keyset" | "user" | "module" | "raw";
  readonly raw: string;
  readonly keys?: readonly string[];
  readonly predicate?: string;
  readonly fun?: string;
  readonly args?: readonly string[];
  readonly moduleName?: string;
  readonly guardName?: string;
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

export interface AccountSummary {
  readonly accountName: string;
  readonly totalBalance: string;
  readonly chainCount: number;
}

export interface ModuleDetail {
  readonly name: string;
  readonly chainId: string;
  readonly hash: string;
  readonly code: string;
  readonly keyset: string | null;
  readonly interfaces: readonly string[];
  readonly blessed: readonly string[];
}

export interface OverviewData {
  readonly networkInfo: NetworkInfo;
  readonly lastBlockHeight: number;
  readonly blocks: readonly BlockSummary[];
  readonly transactions: readonly TxSummary[];
}

export interface PageResult<T> {
  readonly items: readonly T[];
  readonly totalCount: number;
  readonly hasNextPage: boolean;
  readonly endCursor: string | null;
}

export interface DevNodeInfo {
  readonly instanceId: string;
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly mining: string;
  readonly indexer: boolean;
  readonly ready: boolean;
}

export interface ToastItem {
  readonly id: number;
  readonly tone: "success" | "info" | "error";
  readonly message: string;
}
