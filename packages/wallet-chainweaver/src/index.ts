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

export type FetchLike = (url: string, init: RequestInit) => Promise<Response>;

export interface ChainweaverWalletOptions {
  /** Desktop Chainweaver quicksign endpoint; defaults to `http://127.0.0.1:9467/v1/quicksign`. */
  readonly url?: string;
  /** Timeout in milliseconds for `detect()` probes; defaults to 1500. */
  readonly detectTimeoutMs?: number;
  /** Known accounts, since Chainweaver desktop has no account-query HTTP route. */
  readonly accounts?: readonly Account[];
  readonly networkName?: string;
  readonly urls?: readonly string[];
  readonly fetch?: FetchLike;
  readonly runtime?: WalletRuntime;
}

const DEFAULT_URL = "http://127.0.0.1:9467/v1/quicksign";

/**
 * Chainweaver desktop adapter over its local signing server
 * (`http://127.0.0.1:9467/v1/quicksign` with `cmdSigDatas`).
 *
 * Detection posts an empty list and checks for `{ error: { type: "emptyList" } }`,
 * which prompts nothing in Chainweaver. Signing requests are serialised one at
 * a time as Chainweaver's server requires, HTTP 409/non-2xx bodies become
 * `WalletError`, and every returned signature is verified in Rust.
 */
export function chainweaverWallet(options: ChainweaverWalletOptions = {}): Wallet {
  const url = options.url ?? DEFAULT_URL;
  const send: FetchLike = options.fetch ?? ((u, init) => fetch(u, init));
  const events = new WalletEvents();
  let connectedNetwork: string | undefined;
  let queue: Promise<unknown> = Promise.resolve();

  function enqueue<T>(task: () => Promise<T>): Promise<T> {
    const next = queue.then(task, task);
    queue = next.then(
      () => undefined,
      () => undefined,
    );
    return next;
  }

  async function probe(): Promise<boolean> {
    const timeoutMs = options.detectTimeoutMs ?? 1500;
    try {
      const signal =
        typeof AbortSignal !== "undefined" && typeof AbortSignal.timeout === "function"
          ? AbortSignal.timeout(timeoutMs)
          : undefined;
      const response = await send(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ cmdSigDatas: [] }),
        ...(signal !== undefined ? { signal } : {}),
      });
      const text = await response.text();
      const parsed = JSON.parse(text) as { error?: { type?: string } };
      return parsed.error?.type === "emptyList";
    } catch {
      return false;
    }
  }

  return {
    id: "chainweaver",
    name: "Chainweaver",
    kind: "local",
    detect(): Promise<boolean> {
      return probe();
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      const rt = await resolveRuntime(options.runtime);
      if (!(await probe())) {
        throw makeWalletError(`Chainweaver is not reachable at ${url}`, rt);
      }
      connectedNetwork = networkId;
      return options.accounts ?? [];
    },
    disconnect(): Promise<void> {
      connectedNetwork = undefined;
      events.emit("disconnect");
      return Promise.resolve();
    },
    accounts(): Promise<readonly Account[]> {
      return Promise.resolve(connectedNetwork === undefined ? [] : (options.accounts ?? []));
    },
    network(): Promise<NetworkInfo> {
      const networkId = connectedNetwork ?? "";
      return Promise.resolve({
        networkName: options.networkName ?? networkId,
        networkId,
        urls: options.urls ?? [],
      });
    },
    sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return Promise.resolve([]);
      return enqueue(async () => {
        const rt = await resolveRuntime(options.runtime);
        if (connectedNetwork === undefined) {
          throw makeWalletError("Chainweaver is not connected", rt);
        }
        for (const cmd of commands) {
          const cmdNet = rt.decodePayload(cmd.cmd).networkId;
          if (cmdNet !== null && cmdNet !== undefined && cmdNet !== "" && cmdNet !== connectedNetwork) {
            throw makeWalletError(
              `Chainweaver is connected to "${connectedNetwork}", not "${cmdNet}".`,
              rt,
            );
          }
        }
        const body = JSON.stringify(rt.quicksignRequest(commands, "chainweaver"));
        let response: Response;
        let text: string;
        try {
          response = await send(url, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body,
          });
          text = await response.text();
        } catch (error) {
          throw makeWalletError(
            `Chainweaver request failed: ${error instanceof Error ? error.message : String(error)}`,
            rt,
          );
        }
        if (!response.ok) {
          throw makeWalletError(text.trim() !== "" ? text.trim() : `Chainweaver returned HTTP ${response.status}`, rt);
        }
        return applyQuicksignResponse(rt, commands, text);
      });
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
