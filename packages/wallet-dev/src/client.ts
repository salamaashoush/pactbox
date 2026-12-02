export const PLAYGROUND_WALLET_CHANNEL = "pact-toolbox:dev-wallet-bridge:v1";

export type BridgeMethod = "ping" | "connect" | "disconnect" | "accounts" | "network" | "sign";

export interface BridgeNetworkState {
  readonly networkId: string;
  readonly networkName?: string;
  readonly urls?: readonly string[];
  readonly chainId?: number;
}

export interface BridgeRequest {
  readonly channel: string;
  readonly kind: "request";
  readonly id: string;
  readonly method: BridgeMethod;
  readonly params?: unknown;
}

export interface BridgeReply {
  readonly channel: string;
  readonly kind: "reply";
  readonly id: string;
  readonly result?: unknown;
  readonly error?: string;
}

export interface BridgeNotification {
  readonly channel: string;
  readonly kind: "event";
  readonly event: "accounts" | "network" | "disconnect";
  readonly network?: BridgeNetworkState;
}

export interface BridgeTransport {
  postMessage(message: unknown): void;
  onMessage(listener: (message: unknown) => void): () => void;
  close?(): void;
}

export function isBridgeRequest(msg: unknown, channel: string): msg is BridgeRequest {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return (
    rec.channel === channel &&
    rec.kind === "request" &&
    typeof rec.id === "string" &&
    typeof rec.method === "string"
  );
}

export function isBridgeReply(msg: unknown, channel: string): msg is BridgeReply {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return rec.channel === channel && rec.kind === "reply" && typeof rec.id === "string";
}

export function isBridgeEvent(msg: unknown, channel: string): msg is BridgeNotification {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return rec.channel === channel && rec.kind === "event" && typeof rec.event === "string";
}

export function randomBridgeId(prefix: string): string {
  if (typeof globalThis.crypto !== "undefined" && typeof globalThis.crypto.randomUUID === "function") {
    return `${prefix}-${globalThis.crypto.randomUUID()}`;
  }
  const bytes = new Uint8Array(16);
  if (typeof globalThis.crypto !== "undefined" && typeof globalThis.crypto.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  }
  return `${prefix}-${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

export interface BridgeClientOptions {
  readonly channel?: string;
  readonly sourceWindow?: Window;
  readonly target?: Window;
  readonly targetOrigin?: string;
  readonly broadcast?: boolean;
  readonly transport?: BridgeTransport;
  readonly requestTimeoutMs?: number;
}

export type BridgeEventListener = (
  event: "accounts" | "network" | "disconnect",
  payload?: { readonly network?: BridgeNetworkState },
) => void;

/**
 * Shared RPC + event client for talking to `attachDevWalletBridge` over an
 * explicit `BridgeTransport`, validated `window.postMessage`, or same-origin
 * `BroadcastChannel`. Cleans up listeners and closes `BroadcastChannel` on dispose.
 */
export class BridgeClient {
  readonly #channel: string;
  readonly #options: BridgeClientOptions;
  readonly #requestTimeoutMs: number;
  readonly #pending = new Map<
    string,
    { resolve: (value: unknown) => void; reject: (err: Error) => void; timer: ReturnType<typeof setTimeout> }
  >();
  readonly #subscribers = new Set<BridgeEventListener>();
  #transport: BridgeTransport | undefined;
  #detachListener: (() => void) | undefined;

  constructor(options: BridgeClientOptions = {}) {
    this.#options = options;
    this.#channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
    this.#requestTimeoutMs = options.requestTimeoutMs ?? 120_000;
  }

  #ensureTransport(): BridgeTransport | null {
    if (this.#transport !== undefined) return this.#transport;
    if (this.#options.transport !== undefined) {
      this.#transport = this.#options.transport;
    } else {
      const win =
        this.#options.sourceWindow ??
        (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
      if (win === undefined) return null;
      const target =
        this.#options.target ??
        (win.parent && win.parent !== win
          ? win.parent
          : win.opener && win.opener !== win
            ? (win.opener as Window)
            : undefined);
      const defaultOrigin =
        win.location?.origin && win.location.origin !== "null" ? win.location.origin : "*";
      const targetOrigin = this.#options.targetOrigin ?? defaultOrigin;

      if (target !== undefined) {
        this.#transport = {
          postMessage(message: unknown) {
            target.postMessage(message, targetOrigin);
          },
          onMessage(listener: (message: unknown) => void) {
            const handler = (event: MessageEvent): void => {
              if (event.source !== target) return;
              if (targetOrigin !== "*" && event.origin !== targetOrigin) return;
              listener(event.data);
            };
            win.addEventListener("message", handler);
            return () => win.removeEventListener("message", handler);
          },
        };
      } else if ((this.#options.broadcast ?? true) && typeof BroadcastChannel !== "undefined") {
        try {
          const bc = new BroadcastChannel(this.#channel);
          this.#transport = {
            postMessage(message: unknown) {
              bc.postMessage(message);
            },
            onMessage(listener: (message: unknown) => void) {
              const handler = (event: MessageEvent): void => listener(event.data);
              bc.addEventListener("message", handler);
              return () => bc.removeEventListener("message", handler);
            },
            close() {
              bc.close();
            },
          };
        } catch {
          return null;
        }
      } else {
        return null;
      }
    }

    this.#detachListener = this.#transport.onMessage((msg) => {
      if (isBridgeReply(msg, this.#channel)) {
        const entry = this.#pending.get(msg.id);
        if (entry === undefined) return;
        this.#pending.delete(msg.id);
        clearTimeout(entry.timer);
        if (msg.error !== undefined) entry.reject(new Error(msg.error));
        else entry.resolve(msg.result);
      } else if (isBridgeEvent(msg, this.#channel)) {
        const payload = msg.network !== undefined ? { network: msg.network } : undefined;
        for (const fn of [...this.#subscribers]) fn(msg.event, payload);
      }
    });
    return this.#transport;
  }

  call<T>(method: BridgeMethod, params: unknown, timeoutMs = this.#requestTimeoutMs): Promise<T> {
    const active = this.#ensureTransport();
    if (active === null) {
      return Promise.reject(new Error("Playground dev wallet bridge is not available"));
    }
    const id = randomBridgeId("pw");
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new Error(`Playground wallet request '${method}' timed out`));
      }, timeoutMs);
      this.#pending.set(id, {
        resolve: resolve as (value: unknown) => void,
        reject,
        timer,
      });
      const req: BridgeRequest = { channel: this.#channel, kind: "request", id, method, params };
      active.postMessage(req);
    });
  }

  subscribe(listener: BridgeEventListener): () => void {
    this.#ensureTransport();
    this.#subscribers.add(listener);
    return () => {
      this.#subscribers.delete(listener);
    };
  }

  dispose(reason = "Disconnected"): void {
    this.#detachListener?.();
    this.#detachListener = undefined;
    this.#transport?.close?.();
    this.#transport = undefined;
    for (const [, entry] of this.#pending) {
      clearTimeout(entry.timer);
      entry.reject(new Error(reason));
    }
    this.#pending.clear();
  }
}

/** Creates an in-memory paired `BridgeTransport` for trusted host <-> preview channels. */
export function createTransportPair(): { readonly host: BridgeTransport; readonly client: BridgeTransport } {
  const hostListeners = new Set<(msg: unknown) => void>();
  const clientListeners = new Set<(msg: unknown) => void>();
  let closed = false;
  return {
    host: {
      postMessage(msg: unknown) {
        if (closed) return;
        for (const fn of [...clientListeners]) queueMicrotask(() => fn(msg));
      },
      onMessage(fn: (msg: unknown) => void) {
        hostListeners.add(fn);
        return () => hostListeners.delete(fn);
      },
      close() {
        closed = true;
        hostListeners.clear();
        clientListeners.clear();
      },
    },
    client: {
      postMessage(msg: unknown) {
        if (closed) return;
        for (const fn of [...hostListeners]) queueMicrotask(() => fn(msg));
      },
      onMessage(fn: (msg: unknown) => void) {
        clientListeners.add(fn);
        return () => clientListeners.delete(fn);
      },
      close() {
        closed = true;
        hostListeners.clear();
        clientListeners.clear();
      },
    },
  };
}
