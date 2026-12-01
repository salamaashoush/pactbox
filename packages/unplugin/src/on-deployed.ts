/** Payload emitted by `pact dev` on `GET /dev/events` after each deploy. */
export interface DeployedEvent {
  readonly revision: number;
  readonly modules: readonly string[];
}

interface EventSourceLike {
  addEventListener(type: string, listener: (event: { readonly data: string }) => void): void;
  close(): void;
}

/**
 * Subscribes to `pact dev`'s `deployed` SSE stream so an app can refetch
 * on-chain state after a contract edit. No-op for non-local networks or
 * environments without `EventSource`.
 */
export function onDeployed(
  net: { readonly url: string; readonly local: boolean },
  callback: (event: DeployedEvent) => void,
): () => void {
  if (!net.local) return () => {};
  const Ctor = (globalThis as { EventSource?: new (url: string) => EventSourceLike }).EventSource;
  if (Ctor === undefined) return () => {};
  const base = net.url.replace(/\/+$/, "");
  const source = new Ctor(`${base}/dev/events`);
  source.addEventListener("deployed", (ev) => {
    let parsed: DeployedEvent;
    try {
      parsed = JSON.parse(ev.data) as DeployedEvent;
    } catch {
      // ignore malformed keepalive payloads
      return;
    }
    callback(parsed);
  });
  return () => {
    source.close();
  };
}
