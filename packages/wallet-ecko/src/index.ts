import {
  type Account,
  type NetworkInfo,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  WalletEvents,
  type WalletRuntime,
  applyQuicksignResponse,
  makeWalletError,
  resolveRuntime,
} from "@pact-toolbox/wallet";

/** Shape of the injected `window.kadena` provider exposed by eckoWALLET. */
export interface EckoProvider {
  readonly isKadena?: boolean;
  readonly isXWallet?: boolean;
  readonly isPactDevWallet?: boolean;
  request(args: Readonly<Record<string, unknown>>): Promise<unknown>;
  on?(event: string, listener: (...args: unknown[]) => void): void;
  off?(event: string, listener: (...args: unknown[]) => void): void;
}

export interface EckoWalletOptions {
  /** Override `window.kadena`, for tests or custom hosts. */
  readonly provider?: () => EckoProvider | undefined;
  /** Milliseconds to wait for `kadena#initialized` when `window.kadena` is absent. Defaults to 100. */
  readonly detectTimeoutMs?: number;
  readonly runtime?: WalletRuntime;
}

interface EckoAccountResponse {
  readonly status?: string;
  readonly message?: string;
  readonly wallet?: {
    readonly account?: string;
    readonly publicKey?: string;
  };
}

interface EckoNetworkResponse {
  readonly name?: string;
  readonly networkId?: string;
  readonly url?: string;
}

interface EckoStatusResponse {
  readonly status?: string;
  readonly message?: string;
  readonly error?: string;
}

function isEckoProvider(provider: EckoProvider | undefined): provider is EckoProvider {
  if (provider === undefined || provider === null) return false;
  if (provider.isPactDevWallet === true) return false;
  return (
    (provider.isKadena === true || provider.isXWallet === true) &&
    typeof provider.request === "function"
  );
}

function windowKadena(): EckoProvider | undefined {
  if (typeof window === "undefined") return undefined;
  const own = (window as unknown as { kadena?: EckoProvider }).kadena;
  if (isEckoProvider(own)) return own;
  // In same-origin preview iframes (e.g. Playground srcdoc), browser extensions
  // inject `window.kadena` on the top-level window rather than inside srcdoc.
  try {
    if (window.parent && window.parent !== window) {
      const parent = (window.parent as unknown as { kadena?: EckoProvider }).kadena;
      if (isEckoProvider(parent)) return parent;
    }
  } catch {
    // Cross-origin parent — ignore cleanly.
  }
  return undefined;
}

function checkStatus(response: unknown, fallback: string, runtime?: WalletRuntime): void {
  if (response !== null && typeof response === "object") {
    const status = (response as EckoStatusResponse).status;
    if (status === "fail") {
      const msg = (response as EckoStatusResponse).message ?? (response as EckoStatusResponse).error ?? fallback;
      throw makeWalletError(msg, runtime);
    }
  }
}

function toAccount(response: unknown, networkId: string, runtime?: WalletRuntime): Account {
  checkStatus(response, "eckoWALLET refused the account request", runtime);
  const wallet = (response as EckoAccountResponse | undefined)?.wallet;
  if (wallet?.account === undefined || wallet.publicKey === undefined) {
    throw makeWalletError("eckoWALLET returned no account information", runtime);
  }
  return {
    accountName: wallet.account,
    networkId,
    contract: "coin",
    keyset: { keys: [wallet.publicKey], pred: "keys-all" },
    existsOnChains: [],
    publicKeys: [wallet.publicKey],
  };
}

function toNetworkInfo(response: unknown, fallbackId: string): NetworkInfo {
  const data = (response ?? {}) as EckoNetworkResponse;
  const networkId = data.networkId ?? fallbackId;
  return {
    networkName: data.name ?? networkId,
    networkId,
    urls: data.url !== undefined && data.url !== "" ? [data.url] : [],
  };
}

/**
 * eckoWALLET adapter over `window.kadena` using KIP-15 quicksign
 * (`kda_requestQuickSign` with `commandSigDatas`). Every returned signature is
 * verified in Rust before leaving `sign`.
 */
export function eckoWallet(options: EckoWalletOptions = {}): Wallet {
  const getProvider = options.provider ?? windowKadena;
  const detectTimeoutMs = options.detectTimeoutMs ?? 100;
  const events = new WalletEvents();
  let connectedNetwork: string | undefined;
  let subscribedProvider: EckoProvider | undefined;

  const onAccountChange = () => events.emit("accounts");
  const onNetworkChange = (payload?: unknown) => {
    if (payload !== null && typeof payload === "object") {
      const record = payload as { networkId?: unknown; networkInfo?: { networkId?: unknown } };
      const nextId =
        typeof record.networkId === "string" && record.networkId !== ""
          ? record.networkId
          : typeof record.networkInfo?.networkId === "string" && record.networkInfo.networkId !== ""
            ? record.networkInfo.networkId
            : undefined;
      if (nextId !== undefined) {
        connectedNetwork = nextId;
      }
    }
    events.emit("network");
  };
  const onDisconnect = () => {
    connectedNetwork = undefined;
    events.emit("disconnect");
  };

  function bindEvents(provider: EckoProvider): void {
    if (subscribedProvider === provider) return;
    unbindEvents();
    provider.on?.("res_accountChange", onAccountChange);
    provider.on?.("res_networkChange", onNetworkChange);
    provider.on?.("res_disconnect", onDisconnect);
    subscribedProvider = provider;
  }

  function unbindEvents(): void {
    if (subscribedProvider === undefined) return;
    subscribedProvider.off?.("res_accountChange", onAccountChange);
    subscribedProvider.off?.("res_networkChange", onNetworkChange);
    subscribedProvider.off?.("res_disconnect", onDisconnect);
    subscribedProvider = undefined;
  }

  function requireProvider(runtime?: WalletRuntime): EckoProvider {
    const provider = getProvider();
    if (!isEckoProvider(provider)) {
      throw makeWalletError("eckoWALLET is not installed", runtime);
    }
    return provider;
  }

  return {
    id: "ecko",
    name: "eckoWALLET",
    kind: "injected",
    detect(): Promise<boolean> {
      const current = getProvider();
      if (isEckoProvider(current)) return Promise.resolve(true);
      if (detectTimeoutMs <= 0 || typeof window === "undefined") return Promise.resolve(false);
      return new Promise((resolve) => {
        const timer = setTimeout(() => {
          window.removeEventListener("kadena#initialized", onInit);
          resolve(isEckoProvider(getProvider()));
        }, detectTimeoutMs);
        const onInit = () => {
          clearTimeout(timer);
          resolve(isEckoProvider(getProvider()));
        };
        window.addEventListener("kadena#initialized", onInit, { once: true });
      });
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      const rt = await resolveRuntime(options.runtime);
      const provider = requireProvider(rt);
      const makeNetworkMismatchError = async () => {
        let activeLabel: string | undefined;
        try {
          const netRes = await provider.request({ method: "kda_getNetwork" });
          const info = toNetworkInfo(netRes, "");
          if (info.networkId) {
            activeLabel =
              info.networkName && info.networkName !== info.networkId
                ? `${info.networkName} (${info.networkId})`
                : info.networkId;
          }
        } catch {
          // Ignore if eckoWALLET is locked or refuses kda_getNetwork.
        }
        const detail =
          activeLabel !== undefined
            ? `eckoWALLET is on ${activeLabel}, but this app uses "${networkId}". Switch networks in the eckoWALLET extension and try again.`
            : `eckoWALLET does not match network "${networkId}". Open eckoWALLET, switch to (or add) "${networkId}", and try again.`;
        return makeWalletError(detail, rt);
      };
      try {
        const res = await provider.request({ method: "kda_connect", networkId });
        if (
          res !== null &&
          typeof res === "object" &&
          (res as EckoStatusResponse).status === "fail"
        ) {
          const rawMsg =
            (res as EckoStatusResponse).message ??
            (res as EckoStatusResponse).error ??
            "eckoWALLET connection was rejected";
          if (/network/i.test(rawMsg)) {
            throw await makeNetworkMismatchError();
          }
          throw makeWalletError(rawMsg, rt);
        }
        const accountRes = await provider.request({ method: "kda_requestAccount", networkId });
        const account = toAccount(accountRes, networkId, rt);
        connectedNetwork = networkId;
        bindEvents(provider);
        return [account];
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        const raw = error instanceof Error ? error.message : String(error);
        if (/network/i.test(raw)) {
          throw await makeNetworkMismatchError();
        }
        throw makeWalletError(raw, rt);
      }
    },
    async disconnect(): Promise<void> {
      const provider = getProvider();
      const networkId = connectedNetwork;
      connectedNetwork = undefined;
      unbindEvents();
      try {
        if (isEckoProvider(provider)) {
          await provider.request({
            method: "kda_disconnect",
            ...(networkId !== undefined ? { networkId } : {}),
          });
        }
      } catch {
        // Ignore disconnect errors if the extension session is already gone.
      } finally {
        events.emit("disconnect");
      }
    },
    async accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return [];
      const rt = await resolveRuntime(options.runtime);
      const provider = requireProvider(rt);
      try {
        const res = await provider.request({ method: "kda_requestAccount", networkId: connectedNetwork });
        return [toAccount(res, connectedNetwork, rt)];
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
    },
    async network(): Promise<NetworkInfo> {
      const rt = await resolveRuntime(options.runtime);
      const provider = requireProvider(rt);
      try {
        const res = await provider.request({ method: "kda_getNetwork" });
        const info = toNetworkInfo(res, connectedNetwork ?? "");
        if (connectedNetwork !== undefined && info.networkId !== "") {
          connectedNetwork = info.networkId;
        }
        return info;
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      if (connectedNetwork === undefined) {
        throw makeWalletError("eckoWALLET is not connected", rt);
      }
      const provider = requireProvider(rt);
      let networkId: string | undefined;
      for (const cmd of commands) {
        const payload = rt.decodePayload(cmd.cmd) as { networkId?: string };
        const cmdNet: string = payload.networkId ?? connectedNetwork;
        if (cmdNet !== connectedNetwork) {
          throw makeWalletError(
            `eckoWALLET is connected to "${connectedNetwork}", not "${cmdNet}". Switch networks before signing.`,
            rt,
          );
        }
        if (networkId === undefined) networkId = cmdNet;
        else if (cmdNet !== networkId) {
          throw makeWalletError(
            `eckoWALLET cannot sign commands for different networks in one batch (${networkId} vs ${cmdNet})`,
            rt,
          );
        }
      }
      const req = rt.quicksignRequest(commands, "kip15");
      let response: unknown;
      try {
        response = await provider.request({
          method: "kda_requestQuickSign",
          data: {
            ...(networkId !== undefined && networkId !== null ? { networkId } : {}),
            ...req,
          },
        });
      } catch (error) {
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
      checkStatus(response, "eckoWALLET refused to sign", rt);
      return applyQuicksignResponse(rt, commands, response as string | object);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
