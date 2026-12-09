import {
  type DependencyList,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type {
  Account,
  DetectedWallet,
  NetworkInfo,
  SigningScheme,
  Wallet,
} from "@pactbox/wallet";
import {
  type AccountRef,
  type ChainAccount,
  type Command,
  type Continuation,
  type CrossChainResult,
  type CrossChainState,
  type Guard,
  type LocalOptions,
  type MetaSpec,
  type PactDecimal,
  type PactEvent,
  type Result,
  Transaction,
  type UnsignedCommand,
  capability,
  decimal,
  decodePayload,
  isSigned,
} from "@pactbox/wasm";

import { usePact } from "./context.js";

export interface UseAccountResult {
  readonly account: Account | null;
  readonly accounts: readonly Account[];
  readonly wallet: Wallet | null;
  readonly network: NetworkInfo | null;
  /** Active account's address (`account.accountName`), or `null` when disconnected. */
  readonly address: string | null;
  /**
   * The active account's primary signing key as a keyset holds it (`q` and hex for an SLH-DSA key), which
   * `Transaction#signer` takes as it is; `null` when disconnected.
   */
  readonly publicKey: string | null;
  /** The primary signing key's scheme, where the wallet names it. */
  readonly scheme: SigningScheme | null;
  readonly isConnected: boolean;
  readonly status: "connected" | "disconnected";
  readonly selectAccount: (account: Account) => void;
  readonly disconnect: () => Promise<void>;
}

interface RegistrySnapshot {
  readonly account: Account | null;
  readonly accounts: readonly Account[];
  readonly wallet: Wallet | null;
  readonly network: NetworkInfo | null;
}

/**
 * Subscribes reactively to the active wallet & account in `WalletRegistry`
 * using `useSyncExternalStore`. Ideal for building completely custom wallet UI.
 */
export function useAccount(): UseAccountResult {
  const { registry } = usePact();
  const snapRef = useRef<RegistrySnapshot | null>(null);

  const getSnapshot = useCallback((): RegistrySnapshot => {
    const prev = snapRef.current;
    if (
      prev !== null &&
      prev.account === registry.account &&
      prev.accounts === registry.accounts &&
      prev.wallet === registry.active &&
      prev.network === registry.network
    ) {
      return prev;
    }
    const next: RegistrySnapshot = {
      account: registry.account,
      accounts: registry.accounts,
      wallet: registry.active,
      network: registry.network,
    };
    snapRef.current = next;
    return next;
  }, [registry]);

  const subscribe = useCallback(
    (onStoreChange: () => void) => registry.onChange(onStoreChange),
    [registry],
  );

  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  const selectAccount = useCallback(
    (account: Account) => {
      registry.selectAccount(account);
    },
    [registry],
  );

  const disconnect = useCallback(() => registry.disconnect(), [registry]);

  return {
    account: snap.account,
    accounts: snap.accounts,
    wallet: snap.wallet,
    network: snap.network,
    address: snap.account?.accountName ?? null,
    publicKey: snap.account?.keys?.[0]?.keysetKey ?? snap.account?.publicKeys[0] ?? null,
    scheme: snap.account?.keys?.[0]?.scheme ?? null,
    isConnected: snap.wallet !== null,
    status: snap.wallet !== null ? "connected" : "disconnected",
    selectAccount,
    disconnect,
  };
}

export interface UseWalletsResult {
  /** All registered + discovered wallet adapters. */
  readonly wallets: readonly Wallet[];
  /** Probe results (`{ wallet, available }`) for each adapter. */
  readonly detected: readonly DetectedWallet[];
  readonly isDetecting: boolean;
  readonly refresh: () => Promise<readonly DetectedWallet[]>;
}

/**
 * Lists and probes all registered + EIP-6963-discovered Kadena wallet adapters
 * so custom connect dialogs can render installed vs installable wallets.
 */
export function useWallets(): UseWalletsResult {
  const { registry } = usePact();
  const [wallets, setWallets] = useState<readonly Wallet[]>(() => registry.wallets);
  const [detected, setDetected] = useState<readonly DetectedWallet[]>([]);
  const [isDetecting, setIsDetecting] = useState(true);
  const walletIdsRef = useRef<string>(registry.wallets.map((w) => w.id).join("\0"));

  const refresh = useCallback(async (): Promise<readonly DetectedWallet[]> => {
    setIsDetecting(true);
    try {
      const list = await registry.detect();
      const current = registry.wallets;
      walletIdsRef.current = current.map((w) => w.id).join("\0");
      setWallets(current);
      setDetected(list);
      return list;
    } finally {
      setIsDetecting(false);
    }
  }, [registry]);

  useEffect(() => {
    void refresh();
    return registry.onChange(() => {
      const nextIds = registry.wallets.map((w) => w.id).join("\0");
      if (nextIds !== walletIdsRef.current) {
        walletIdsRef.current = nextIds;
        void refresh();
      }
    });
  }, [registry, refresh]);

  return { wallets, detected, isDetecting, refresh };
}

export interface UseConnectResult {
  readonly connect: (walletId: string, networkId?: string) => Promise<readonly Account[]>;
  readonly disconnect: () => Promise<void>;
  readonly isPending: boolean;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Connects or disconnects a wallet adapter in the active `WalletRegistry`.
 */
export function useConnect(): UseConnectResult {
  const { registry, network } = usePact();
  const [isPending, setIsPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const connect = useCallback(
    async (walletId: string, networkId?: string): Promise<readonly Account[]> => {
      setIsPending(true);
      setError(null);
      try {
        return await registry.connect(walletId, networkId ?? network.id);
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        throw nextErr;
      } finally {
        setIsPending(false);
      }
    },
    [registry, network.id],
  );

  const disconnect = useCallback(async () => {
    setError(null);
    await registry.disconnect();
  }, [registry]);

  const reset = useCallback(() => setError(null), []);

  return { connect, disconnect, isPending, error, reset };
}

export interface UseSignResult {
  readonly sign: (commands: readonly UnsignedCommand[]) => Promise<readonly UnsignedCommand[]>;
  readonly isPending: boolean;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Signs one or more unsigned Pact commands through the connected wallet.
 */
export function useSign(): UseSignResult {
  const { registry } = usePact();
  const [isPending, setIsPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const sign = useCallback(
    async (commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> => {
      setIsPending(true);
      setError(null);
      try {
        return await registry.sign(commands);
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        throw nextErr;
      } finally {
        setIsPending(false);
      }
    },
    [registry],
  );

  const reset = useCallback(() => setError(null), []);

  return { sign, isPending, error, reset };
}

export interface UseBalanceOptions {
  /** Account name to query; defaults to the connected wallet's active account. */
  readonly account?: string | null;
  /** Chain ID to query; defaults to `<PactProvider chainId>`. */
  readonly chainId?: string | number;
  /** Set `false` to pause automatic querying. */
  readonly enabled?: boolean;
}

export interface UseBalanceResult {
  /** Raw Pact decimal balance string (e.g. `"1000.0"`), or `null` if unfunded / disconnected. */
  readonly balance: string | null;
  /** Formatted balance string (e.g. `"1,000.00 KDA"`), or `null` when unavailable. */
  readonly formatted: string | null;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<void>;
}

function formatKdaBalance(raw: string | null): string | null {
  if (raw === null) return null;
  const trimmed = raw.trim();
  const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(trimmed);
  if (!match) return `${trimmed} KDA`;
  const sign = match[1] ?? "";
  const wholeRaw = (match[2] ?? "0").replace(/^0+(?=\d)/, "");
  const whole = wholeRaw.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const fracRaw = (match[3] ?? "").replace(/0+$/, "");
  const frac = fracRaw.length < 2 ? fracRaw.padEnd(2, "0") : fracRaw.slice(0, 4);
  return `${sign}${whole}.${frac} KDA`;
}

/**
 * Reads an account's coin balance on `chainId` through the runtime's
 * `accounts`, and refreshes when the active account changes, a transaction succeeds, or
 * contracts redeploy.
 */
export function useBalance(options: UseBalanceOptions = {}): UseBalanceResult {
  const { accounts, chainId: defaultChainId, chainRevision } = usePact();
  const { address } = useAccount();

  const targetAccount = options.account !== undefined ? options.account : address;
  const chainId = options.chainId !== undefined ? String(options.chainId) : defaultChainId;
  const enabled = options.enabled ?? true;

  const [balance, setBalance] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const seqRef = useRef(0);

  const refetch = useCallback(async () => {
    const seq = ++seqRef.current;
    if (!enabled || !targetAccount) {
      setBalance(null);
      setError(null);
      setIsLoading(false);
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      const [row] = await accounts.details(targetAccount, [chainId]);
      if (seq !== seqRef.current) return;
      setBalance(row?.details?.balance ?? null);
    } catch (err) {
      if (seq !== seqRef.current) return;
      setError(err instanceof Error ? err : new Error(String(err)));
      setBalance(null);
    } finally {
      if (seq === seqRef.current) setIsLoading(false);
    }
  }, [enabled, targetAccount, chainId, accounts]);

  useEffect(() => {
    void refetch();
  }, [refetch, chainRevision]);

  return {
    balance,
    formatted: formatKdaBalance(balance),
    isLoading,
    error,
    refetch,
  };
}

export interface UseLocalReadOptions {
  readonly enabled?: boolean;
  readonly preflight?: boolean;
  readonly signatureVerification?: boolean;
  /** Chain ID applied when `buildCommand` returns a `Transaction` without an explicit chainId; defaults to `<PactProvider chainId>`. */
  readonly chainId?: string | number;
  /** Automatically re-run the query every `refetchInterval` milliseconds while enabled. */
  readonly refetchInterval?: number;
  /** Keep previous `data` and `result` visible while refetching. */
  readonly keepPreviousData?: boolean;
}

export interface UseLocalReadResult<R> {
  /** Decoded Pact return value when `status === "success"`, otherwise `null`. */
  readonly data: R | null;
  /** Full Chainweb `/local` `Result<R>` envelope. */
  readonly result: Result<R> | null;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<void>;
}

const DEFAULT_LOCAL_READ_GAS_LIMIT = 150_000;
const RUNTIME_DEFAULT_GAS_LIMIT = 2_500;

/**
 * Declarative read-only `/local` contract query hook. Accepts a builder
 * function returning a typed `Command<R>` or `Transaction<R>` (or `null` to
 * skip) and re-runs whenever `deps` change, a transaction lands, or contracts
 * redeploy.
 */
export function useLocalRead<R = unknown>(
  buildCommand: () => Command<R> | Transaction<R> | null | undefined,
  deps: DependencyList = [],
  options: UseLocalReadOptions = {},
): UseLocalReadResult<R> {
  const { client, network, chainId: ctxChainId, chainRevision } = usePact();
  const { address } = useAccount();
  const enabled = options.enabled ?? true;
  const preflight = options.preflight ?? false;
  const signatureVerification = options.signatureVerification ?? false;
  const targetChainId = options.chainId !== undefined ? String(options.chainId) : ctxChainId;
  const refetchInterval = options.refetchInterval;
  const keepPreviousData = options.keepPreviousData ?? false;

  const [data, setData] = useState<R | null>(null);
  const [result, setResult] = useState<Result<R> | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const builderRef = useRef(buildCommand);
  builderRef.current = buildCommand;
  const seqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);

  const refetch = useCallback(async () => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const seq = ++seqRef.current;

    if (!enabled) {
      setIsLoading(false);
      return;
    }

    const builtOrTx = builderRef.current();
    if (builtOrTx === null || builtOrTx === undefined) {
      setData(null);
      setResult(null);
      setError(null);
      setIsLoading(false);
      return;
    }

    let cmd: Command<R>;
    if (builtOrTx instanceof Transaction) {
      const defaultSender = address ?? "sender00";
      let probe: Command<R> | null = null;
      try {
        probe = builtOrTx.build(network);
      } catch {
        probe = null;
      }
      if (probe === null) {
        cmd = builtOrTx
          .meta({ chainId: targetChainId, sender: defaultSender, gasLimit: DEFAULT_LOCAL_READ_GAS_LIMIT })
          .build(network);
      } else {
        const decoded = decodePayload(probe.cmd);
        const patch: Partial<MetaSpec> = {
          ...(decoded.sender === "" ? { sender: defaultSender } : {}),
          ...(decoded.gasLimit === RUNTIME_DEFAULT_GAS_LIMIT ? { gasLimit: DEFAULT_LOCAL_READ_GAS_LIMIT } : {}),
        };
        cmd = Object.keys(patch).length > 0 ? builtOrTx.meta(patch).build(network) : probe;
      }
    } else {
      cmd = builtOrTx;
    }

    setIsLoading(true);
    setError(null);
    try {
      const localOpts: LocalOptions & { readonly signal: AbortSignal } = {
        preflight,
        signatureVerification,
        signal: controller.signal,
      };
      const res = await client.local<R>(cmd, localOpts);
      if (controller.signal.aborted || seq !== seqRef.current) return;
      setResult(res);
      if (res.result.status === "success") {
        setData(res.result.data);
      } else {
        if (!keepPreviousData) setData(null);
        setError(new Error(res.result.error.message));
      }
    } catch (err) {
      if (controller.signal.aborted || seq !== seqRef.current) return;
      if (!keepPreviousData) {
        setData(null);
        setResult(null);
      }
      setError(err instanceof Error ? err : new Error(String(err)));
    } finally {
      if (!controller.signal.aborted && seq === seqRef.current) {
        setIsLoading(false);
      }
    }
  }, [
    client,
    network,
    targetChainId,
    address,
    enabled,
    preflight,
    signatureVerification,
    keepPreviousData,
    ...deps,
  ]);

  const prevRefetchRef = useRef(refetch);

  useEffect(() => {
    if (prevRefetchRef.current !== refetch) {
      prevRefetchRef.current = refetch;
      if (!keepPreviousData) {
        setData(null);
        setResult(null);
      }
    }
    void refetch();
    return () => {
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, [refetch, chainRevision, keepPreviousData]);

  useEffect(() => {
    if (!enabled || refetchInterval === undefined || refetchInterval <= 0) return;
    const timer = setInterval(() => {
      void refetch();
    }, refetchInterval);
    return () => {
      clearInterval(timer);
    };
  }, [enabled, refetchInterval, refetch]);

  return { data, result, isLoading, error, refetch };
}

export type TransactionStatus = "idle" | "signing" | "sending" | "polling" | "success" | "error";

export interface SendOptions {
  /** Target chain ID when `input` is a `Transaction` without an explicit chainId; defaults to `<PactProvider chainId>`. */
  readonly chainId?: string | number;
  /** Run `client.estimateGas` before signing and apply the estimated gasLimit when `input` is a `Transaction`. */
  readonly estimateGas?: boolean;
  /** Safety multiplier forwarded to `client.estimateGas` when `estimateGas` is `true` (defaults to `1.25`). */
  readonly gasMargin?: number;
  /** Optional AbortSignal to cancel in-flight send/poll requests. */
  readonly signal?: AbortSignal;
}

export interface SendTransactionOutcome<R = unknown> {
  readonly requestKey: string;
  readonly result: Result<R>;
  readonly data: R;
  readonly gas: number;
  readonly events: readonly PactEvent[];
  readonly continuation: Continuation | null;
}

export interface UseSendTransactionResult<DefaultR = unknown> {
  readonly send: <R = DefaultR>(
    input: Command<R> | Transaction<R> | UnsignedCommand,
    options?: SendOptions,
  ) => Promise<SendTransactionOutcome<R>>;
  readonly status: TransactionStatus;
  readonly isPending: boolean;
  readonly data: DefaultR | null;
  readonly result: Result<DefaultR> | null;
  readonly requestKey: string | null;
  readonly gas: number | null;
  readonly events: readonly PactEvent[];
  readonly continuation: Continuation | null;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Declarative write-transaction hook: accepts a built `Command<R>` or a
 * `Transaction<R>` (auto-applying `chainId`, `sender`, `coin.GAS`, and
 * optional gas estimation), signs through the connected wallet unless already
 * signed, submits to `/send`, polls `/poll` until mined, and refreshes all
 * read hooks under `<PactProvider>`.
 */
export function useSendTransaction<DefaultR = unknown>(): UseSendTransactionResult<DefaultR> {
  const { client, network, chainId: ctxChainId, registry, notifyChainMutated } = usePact();
  const [status, setStatus] = useState<TransactionStatus>("idle");
  const [data, setData] = useState<DefaultR | null>(null);
  const [result, setResult] = useState<Result<DefaultR> | null>(null);
  const [requestKey, setRequestKey] = useState<string | null>(null);
  const [gas, setGas] = useState<number | null>(null);
  const [events, setEvents] = useState<readonly PactEvent[]>([]);
  const [continuation, setContinuation] = useState<Continuation | null>(null);
  const [error, setError] = useState<Error | null>(null);

  const abortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, []);

  const send = useCallback(
    async <R = DefaultR>(
      input: Command<R> | Transaction<R> | UnsignedCommand,
      options: SendOptions = {},
    ): Promise<SendTransactionOutcome<R>> => {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;

      const onExternalAbort = () => controller.abort(options.signal?.reason);
      if (options.signal !== undefined) {
        if (options.signal.aborted) {
          controller.abort(options.signal.reason);
        } else {
          options.signal.addEventListener("abort", onExternalAbort, { once: true });
        }
      }

      setError(null);
      try {
        let command: Command<R> | UnsignedCommand;
        if (input instanceof Transaction) {
          const targetChainId = options.chainId !== undefined ? String(options.chainId) : ctxChainId;
          const activeAccount = registry.account;
          const senderAccount = activeAccount?.accountName ?? null;
          const signerKey = (() => {
            const k = activeAccount?.keys?.[0];
            if (k) return k.scheme.startsWith("SLH-DSA") ? k.keysetKey : k.publicKey;
            return activeAccount?.publicKeys[0] ?? null;
          })();

          let tx: Transaction<R> = input;
          let probe: Command<R> | null = null;
          let hasExplicitChain = true;
          try {
            probe = tx.build(network);
          } catch {
            hasExplicitChain = false;
            probe = tx.meta({ chainId: targetChainId }).build(network);
          }

          const decoded = decodePayload(probe.cmd);
          const metaPatch: Partial<MetaSpec> = {
            ...(!hasExplicitChain ? { chainId: targetChainId } : {}),
            ...(decoded.sender === "" && senderAccount !== null ? { sender: senderAccount } : {}),
          };
          if (Object.keys(metaPatch).length > 0) {
            tx = tx.meta(metaPatch);
          }

          const hasGasCap = decoded.signers.some(
            (s) => s.caps.length === 0 || s.caps.some((c) => c.name === "coin.GAS"),
          );
          if (!hasGasCap && signerKey !== null) {
            tx = tx.signer(signerKey, [capability("coin.GAS")]);
          }

          if (options.estimateGas === true) {
            const probeTx =
              decoded.gasLimit === RUNTIME_DEFAULT_GAS_LIMIT
                ? tx.meta({ gasLimit: DEFAULT_LOCAL_READ_GAS_LIMIT })
                : tx;
            const estimated = await client.estimateGas(probeTx.build(network), {
              ...(options.gasMargin !== undefined ? { margin: options.gasMargin } : {}),
              signal: controller.signal,
            });
            tx = tx.meta({ gasLimit: estimated });
          }

          command = tx.build(network);
        } else {
          command = input;
        }

        let signed: UnsignedCommand;
        if (isSigned(command)) {
          signed = command;
        } else {
          if (mountedRef.current) setStatus("signing");
          const [signedCmd] = await registry.sign([command]);
          if (!signedCmd) throw new Error("Wallet did not return a signed command");
          if (!isSigned(signedCmd)) {
            throw new Error("Command is missing one or more required signatures");
          }
          signed = signedCmd;
        }

        if (mountedRef.current) setStatus("sending");
        const [descriptor] = await client.send(signed, { signal: controller.signal });
        if (!descriptor) throw new Error("Node did not return a request key");
        if (mountedRef.current) setRequestKey(descriptor.requestKey);

        if (mountedRef.current) setStatus("polling");
        const polled = await client.poll([descriptor], { signal: controller.signal });
        const outcome = polled[descriptor.requestKey] as Result<R> | undefined;
        if (!outcome) {
          throw new Error(`No transaction result returned for ${descriptor.requestKey}`);
        }
        if (mountedRef.current) {
          setResult(outcome as unknown as Result<DefaultR>);
          setGas(outcome.gas);
          setEvents(outcome.events);
          setContinuation(outcome.continuation);
        }
        if (outcome.result.status !== "success") {
          throw new Error(outcome.result.error.message);
        }

        if (mountedRef.current) {
          setData(outcome.result.data as unknown as DefaultR);
          setStatus("success");
        }
        notifyChainMutated();
        return {
          requestKey: descriptor.requestKey,
          result: outcome,
          data: outcome.result.data,
          gas: outcome.gas,
          events: outcome.events,
          continuation: outcome.continuation,
        };
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        if (mountedRef.current) {
          setError(nextErr);
          setStatus("error");
        }
        throw nextErr;
      } finally {
        options.signal?.removeEventListener("abort", onExternalAbort);
        if (abortRef.current === controller) {
          abortRef.current = null;
        }
      }
    },
    [client, network, ctxChainId, registry, notifyChainMutated],
  );

  const reset = useCallback(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    setStatus("idle");
    setData(null);
    setResult(null);
    setRequestKey(null);
    setGas(null);
    setEvents([]);
    setContinuation(null);
    setError(null);
  }, []);

  return {
    send,
    status,
    isPending: status === "signing" || status === "sending" || status === "polling",
    data,
    result,
    requestKey,
    gas,
    events,
    continuation,
    error,
    reset,
  };
}

function sumDecimalsExact(values: readonly string[]): string {
  if (values.length === 0) return "0";
  let maxScale = 0;
  const parsed: { readonly neg: boolean; readonly int: string; readonly frac: string }[] = [];
  for (const raw of values) {
    const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(raw.trim());
    if (!match) continue;
    const frac = (match[3] ?? "").replace(/0+$/, "");
    if (frac.length > maxScale) maxScale = frac.length;
    parsed.push({ neg: match[1] === "-", int: match[2] ?? "0", frac });
  }
  if (parsed.length === 0) return "0";
  let total = 0n;
  for (const item of parsed) {
    const mag = BigInt(item.int + item.frac.padEnd(maxScale, "0"));
    total += item.neg ? -mag : mag;
  }
  if (total === 0n) return "0";
  const neg = total < 0n;
  const digits = (neg ? -total : total).toString().padStart(maxScale + 1, "0");
  if (maxScale === 0) return `${neg ? "-" : ""}${digits}`;
  const intPart = digits.slice(0, digits.length - maxScale);
  const fracPart = digits.slice(digits.length - maxScale).replace(/0+$/, "");
  return `${neg ? "-" : ""}${intPart}${fracPart.length > 0 ? `.${fracPart}` : ""}`;
}

export interface UseBalancesResult {
  /** Per-chain KDA balances (`null` where the account does not exist on that chain). */
  readonly balances: Readonly<Record<string, string | null>>;
  /** Raw `ChainAccount` rows returned by `accounts.details`. */
  readonly details: readonly ChainAccount[];
  /** Exact decimal sum of balances across all queried chains (zero floating point). */
  readonly total: string;
  /** Formatted total KDA string (e.g. `"1,250.00 KDA"`). */
  readonly formattedTotal: string;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<void>;
}

/**
 * Reads an account's KDA balance across multiple Chainweb chains via
 * `accounts.details` and refreshes automatically on account changes,
 * transactions, and hot redeploys.
 */
export function useBalances(
  account?: string | null,
  chains?: readonly (string | number)[],
): UseBalancesResult {
  const { accounts, chains: ctxChains, chainRevision } = usePact();
  const { address } = useAccount();

  const targetAccount = account !== undefined ? account : address;
  const chainsKey = chains !== undefined ? chains.map((c) => String(c)).join("\0") : ctxChains.join("\0");

  const [details, setDetails] = useState<readonly ChainAccount[]>([]);
  const [balances, setBalances] = useState<Readonly<Record<string, string | null>>>({});
  const [total, setTotal] = useState<string>("0");
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const seqRef = useRef(0);

  const refetch = useCallback(async () => {
    const seq = ++seqRef.current;
    const targetChains = chainsKey.length > 0 ? chainsKey.split("\0") : [];
    if (!targetAccount || targetChains.length === 0) {
      setDetails([]);
      setBalances({});
      setTotal("0");
      setError(null);
      setIsLoading(false);
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      const rows = await accounts.details(targetAccount, targetChains);
      if (seq !== seqRef.current) return;
      const map: Record<string, string | null> = {};
      const present: string[] = [];
      for (const row of rows) {
        const bal = row.details?.balance ?? null;
        map[row.chain] = bal;
        if (bal !== null) present.push(bal);
      }
      setDetails(rows);
      setBalances(map);
      setTotal(sumDecimalsExact(present));
    } catch (err) {
      if (seq !== seqRef.current) return;
      setError(err instanceof Error ? err : new Error(String(err)));
      setDetails([]);
      setBalances({});
      setTotal("0");
    } finally {
      if (seq === seqRef.current) setIsLoading(false);
    }
  }, [accounts, targetAccount, chainsKey]);

  useEffect(() => {
    void refetch();
  }, [refetch, chainRevision]);

  return {
    balances,
    details,
    total,
    formattedTotal: formatKdaBalance(total) ?? "0.00 KDA",
    isLoading,
    error,
    refetch,
  };
}

export type CrossChainStep = "idle" | "starting" | "spv" | "finishing" | "complete" | "error";

export interface CrossChainTransferParams {
  /** Source account; defaults to the connected wallet's active account. */
  readonly from?: string;
  /** Signing key for `from`; defaults to the connected wallet's primary key. */
  readonly publicKey?: string;
  readonly to: string;
  readonly toGuard?: Guard;
  readonly amount: PactDecimal | string;
  /** Source chain ID; defaults to `<PactProvider chainId>`. */
  readonly fromChain?: string | number;
  /** Target chain ID. */
  readonly toChain: string | number;
  readonly payer?: AccountRef;
  readonly onState?: (state: CrossChainState) => void;
}

export interface UseCrossChainTransferResult {
  readonly transfer: (params: CrossChainTransferParams) => Promise<CrossChainResult>;
  readonly resume: (
    savedState?: CrossChainState,
    options?: { readonly payer?: AccountRef; readonly onState?: (state: CrossChainState) => void },
  ) => Promise<CrossChainResult>;
  readonly step: CrossChainStep;
  readonly state: CrossChainState | null;
  readonly result: CrossChainResult | null;
  readonly isPending: boolean;
  readonly error: Error | null;
  readonly reset: () => void;
}

function stepFromCrossChainState(state: CrossChainState): CrossChainStep {
  if (state.finish !== null || state.proof !== null) return "finishing";
  if (state.start !== null || state.pactId !== null) return "spv";
  return "starting";
}

/**
 * Declarative cross-chain KDA transfer hook wrapping `accounts.transfer({ toChain, onState })`
 * and `accounts.resume(state)` with step-by-step progress tracking.
 */
export function useCrossChainTransfer(): UseCrossChainTransferResult {
  const { accounts, chainId: defaultChainId, registry, notifyChainMutated } = usePact();
  const [step, setStep] = useState<CrossChainStep>("idle");
  const [state, setState] = useState<CrossChainState | null>(null);
  const [result, setResult] = useState<CrossChainResult | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const stateRef = useRef<CrossChainState | null>(null);

  const transfer = useCallback(
    async (params: CrossChainTransferParams): Promise<CrossChainResult> => {
      const activeAccount = registry.account;
      const from = params.from ?? activeAccount?.accountName;
      if (!from) {
        const err = new Error("No source account provided and no wallet account is connected");
        setError(err);
        setStep("error");
        throw err;
      }
      const publicKey =
        params.publicKey ??
        (() => {
          const k = activeAccount?.keys?.[0];
          if (k) return k.scheme.startsWith("SLH-DSA") ? k.keysetKey : k.publicKey;
          return activeAccount?.publicKeys[0];
        })();
      if (!publicKey) {
        const err = new Error("No signing public key available for cross-chain transfer");
        setError(err);
        setStep("error");
        throw err;
      }

      const chain = params.fromChain !== undefined ? String(params.fromChain) : defaultChainId;
      const toChain = String(params.toChain);
      const amount = typeof params.amount === "string" ? decimal(params.amount) : params.amount;

      setError(null);
      setResult(null);
      setState(null);
      stateRef.current = null;
      setStep("starting");

      try {
        const res = await accounts.transfer({
          from,
          publicKey,
          to: params.to,
          amount,
          chain,
          toChain,
          ...(params.toGuard !== undefined ? { toGuard: params.toGuard } : {}),
          ...(params.payer !== undefined ? { payer: params.payer } : {}),
          onState: (next) => {
            stateRef.current = next;
            setState(next);
            setStep(stepFromCrossChainState(next));
            params.onState?.(next);
          },
        });
        setResult(res);
        setStep("complete");
        notifyChainMutated();
        return res;
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        setStep("error");
        throw nextErr;
      }
    },
    [accounts, defaultChainId, registry, notifyChainMutated],
  );

  const resume = useCallback(
    async (
      savedState?: CrossChainState,
      options: { readonly payer?: AccountRef; readonly onState?: (state: CrossChainState) => void } = {},
    ): Promise<CrossChainResult> => {
      const target = savedState ?? stateRef.current;
      if (target === null) {
        const err = new Error("No cross-chain transfer state available to resume");
        setError(err);
        setStep("error");
        throw err;
      }

      setError(null);
      stateRef.current = target;
      setState(target);
      setStep(stepFromCrossChainState(target));

      try {
        const res = await accounts.resume(target, {
          ...(options.payer !== undefined ? { payer: options.payer } : {}),
          onState: (next) => {
            stateRef.current = next;
            setState(next);
            setStep(stepFromCrossChainState(next));
            options.onState?.(next);
          },
        });
        setResult(res);
        setStep("complete");
        notifyChainMutated();
        return res;
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        setStep("error");
        throw nextErr;
      }
    },
    [accounts, notifyChainMutated],
  );

  const reset = useCallback(() => {
    stateRef.current = null;
    setStep("idle");
    setState(null);
    setResult(null);
    setError(null);
  }, []);

  return {
    transfer,
    resume,
    step,
    state,
    result,
    isPending: step === "starting" || step === "spv" || step === "finishing",
    error,
    reset,
  };
}
