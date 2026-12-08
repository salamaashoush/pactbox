/**
 * Zero-dependency `graphql-transport-ws` WebSocket client with automatic
 * exponential backoff reconnect and clean fallback signal when WS fails.
 */

import { getApiBase } from "./graphql.ts";

export type WsStatus = "idle" | "connecting" | "connected" | "fallback";

export interface GqlSubscriptionHandlers<T> {
  readonly onNext: (data: T) => void;
  readonly onError?: (err: Error) => void;
  readonly onComplete?: () => void;
}

interface ActiveSub {
  readonly id: string;
  readonly query: string;
  readonly variables?: Record<string, unknown>;
  readonly handlers: GqlSubscriptionHandlers<unknown>;
  sent: boolean;
}

function buildWsUrl(): string {
  const base = getApiBase();
  if (base) {
    return `${base.replace(/^http/i, "ws")}/graphql`;
  }
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${window.location.host}/graphql`;
}

export class GraphqlWsClient {
  private socket: WebSocket | null = null;
  private acked = false;
  private closed = false;
  private nextId = 1;
  private attempts = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private readonly subs = new Map<string, ActiveSub>();
  private readonly onStatus: (status: WsStatus) => void;

  constructor(onStatus: (status: WsStatus) => void) {
    this.onStatus = onStatus;
  }

  subscribe<T>(
    query: string,
    variables: Record<string, unknown> | undefined,
    handlers: GqlSubscriptionHandlers<T>,
  ): () => void {
    const id = String(this.nextId++);
    const sub: ActiveSub = {
      id,
      query,
      variables,
      handlers: handlers as GqlSubscriptionHandlers<unknown>,
      sent: false,
    };
    this.subs.set(id, sub);
    this.closed = false;

    if (!this.socket || this.socket.readyState === WebSocket.CLOSED) {
      this.connect();
    } else if (this.acked && this.socket.readyState === WebSocket.OPEN) {
      this.sendSubscribe(sub);
    }

    return () => {
      const existing = this.subs.get(id);
      if (!existing) return;
      this.subs.delete(id);
      if (existing.sent && this.socket && this.socket.readyState === WebSocket.OPEN) {
        this.socket.send(JSON.stringify({ id, type: "complete" }));
      }
      if (this.subs.size === 0) {
        this.disconnect();
      }
    };
  }

  disconnect(): void {
    this.closed = true;
    this.acked = false;
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.socket) {
      try {
        this.socket.close();
      } catch {
        // Ignore close errors.
      }
      this.socket = null;
    }
    this.onStatus("idle");
  }

  private connect(): void {
    if (this.closed || typeof WebSocket === "undefined") return;
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.onStatus("connecting");

    let ws: WebSocket;
    try {
      ws = new WebSocket(buildWsUrl(), "graphql-transport-ws");
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.socket = ws;
    this.acked = false;

    ws.onopen = () => {
      if (this.socket !== ws) return;
      ws.send(JSON.stringify({ type: "connection_init", payload: {} }));
    };

    ws.onmessage = (ev) => {
      if (this.socket !== ws) return;
      let msg: { id?: string; type?: string; payload?: unknown };
      try {
        msg = JSON.parse(String(ev.data)) as { id?: string; type?: string; payload?: unknown };
      } catch {
        return;
      }

      switch (msg.type) {
        case "connection_ack":
          this.acked = true;
          this.attempts = 0;
          this.onStatus("connected");
          for (const sub of this.subs.values()) {
            this.sendSubscribe(sub);
          }
          break;
        case "ping":
          ws.send(JSON.stringify({ type: "pong" }));
          break;
        case "next": {
          const sub = msg.id ? this.subs.get(msg.id) : undefined;
          const payload = msg.payload as { data?: unknown; errors?: { message: string }[] } | undefined;
          if (!sub || !payload) break;
          if (payload.data !== undefined) {
            sub.handlers.onNext(payload.data);
          } else if (payload.errors?.length) {
            sub.handlers.onError?.(new Error(payload.errors.map((e) => e.message).join("; ")));
          }
          break;
        }
        case "error": {
          const sub = msg.id ? this.subs.get(msg.id) : undefined;
          if (sub) {
            const errs = Array.isArray(msg.payload)
              ? (msg.payload as { message?: string }[]).map((e) => e.message ?? "Subscription error").join("; ")
              : "Subscription error";
            sub.handlers.onError?.(new Error(errs));
          }
          break;
        }
        case "complete": {
          const sub = msg.id ? this.subs.get(msg.id) : undefined;
          if (sub) {
            this.subs.delete(sub.id);
            sub.handlers.onComplete?.();
          }
          break;
        }
      }
    };

    ws.onerror = () => {
      // Handled by onclose.
    };

    ws.onclose = () => {
      if (this.socket !== ws) return;
      this.socket = null;
      this.acked = false;
      for (const sub of this.subs.values()) {
        sub.sent = false;
      }
      if (!this.closed && this.subs.size > 0) {
        this.scheduleReconnect();
      }
    };
  }

  private sendSubscribe(sub: ActiveSub): void {
    if (!this.socket || this.socket.readyState !== WebSocket.OPEN) return;
    sub.sent = true;
    this.socket.send(
      JSON.stringify({
        id: sub.id,
        type: "subscribe",
        payload: { query: sub.query, variables: sub.variables },
      }),
    );
  }

  private scheduleReconnect(): void {
    this.attempts += 1;
    this.onStatus("fallback");
    const delay = Math.min(15000, 1000 * 2 ** Math.min(this.attempts - 1, 4));
    this.reconnectTimer = setTimeout(() => {
      if (!this.closed && this.subs.size > 0) {
        this.connect();
      }
    }, delay);
  }
}
