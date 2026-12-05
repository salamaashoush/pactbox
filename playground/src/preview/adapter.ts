import { PREVIEW_BRIDGE_KEY, type PreviewAdapter, type PreviewSession } from "@barqjs/arc-playground";
import type { DevWalletNetwork, DevWalletProvider } from "@pact-toolbox/wallet-dev";

import type { LocalPactBridge } from "../pact/bridge.ts";

/** What `virtual:pact-toolbox/network` exports, as `pact dev`'s plugin writes it. */
export interface PreviewNetwork {
  id: string;
  /** The node; absent for a public network, whose host the runtime knows. */
  url?: string;
  bindings: Readonly<Record<string, string>>;
  chains: readonly number[];
  namespace: string | null;
  /** The local network's development accounts, public half only. */
  accounts: readonly { name: string; account: string; publicKey: string }[];
}

export interface WalletState {
  network: DevWalletNetwork;
  accounts: string;
  /** Whether an app is connected to the dev wallet: when it ends, the page hears res_disconnect. */
  connected: boolean;
}

export interface DeployedEvent {
  revision: number;
  modules: readonly string[];
}

/** What the preview reaches of the playground. */
export interface PreviewHost {
  /** Reactive: the network the dApp builds commands for and talks to. */
  network(): PreviewNetwork;
  /**
   * Reactive: the network tests run on, the in-browser node whatever the
   * playground has selected, as `pact test` runs a project's tests locally.
   */
  testNetwork(): PreviewNetwork;
  /** Reactive: the wallet's network, and a key that changes when its accounts do. */
  wallet(): WalletState;
  /** The in-browser node, answering `/chainweb/` on the preview origin. */
  node(): LocalPactBridge;
  /** The node's state changed through the preview. */
  onSent(): void;
  /** Calls `listener` after each deploy to the in-browser node; returns the way to stop. */
  onDeployed(listener: (event: DeployedEvent) => void): () => void;
  deployed(): DeployedEvent;
  /** The playground's dev wallet as a provider for one page load, its approvals drawn in the playground. */
  walletProvider(session: PreviewSession): Promise<DevWalletProvider>;
}

const NODE_PATH = /\/chainweb\/0\.0\/[^/]+\/chain\/(\d+)\/pact\/api\/v1\/(local|send|poll|listen)$/;

/**
 * `pact dev` streams deploys, but a route answers with a whole body, so
 * `/dev/events` is a long poll that EventSource reconnects to at once
 * (`retry: 0`); the wait stays under the preview worker's 30 s answer limit.
 */
const DEPLOY_WAIT_MS = 20_000;

async function answerNode(host: PreviewHost, request: Request): Promise<Response> {
  const url = new URL(request.url);
  const match = NODE_PATH.exec(url.pathname);
  if (match === null) return new Response(`No such endpoint: ${url.pathname}`, { status: 404 });
  const chain = Number(match[1]);
  const node = host.node();
  const body = request.method === "POST" ? await request.text() : "";
  try {
    let data: Record<string, unknown>;
    switch (match[2]) {
      case "local":
        data = await node.localRaw(
          chain,
          body,
          url.searchParams.get("preflight") !== "false",
          url.searchParams.get("signatureVerification") === "false",
        );
        break;
      case "send":
        data = await node.sendRaw(chain, body);
        host.onSent();
        break;
      case "poll": {
        const asked = JSON.parse(body || "{}") as { requestKeys?: string[] };
        data = await node.poll(chain, asked.requestKeys ?? []);
        break;
      }
      default: {
        const asked = JSON.parse(body || "{}") as { listen?: string };
        const key = asked.listen ?? "";
        const polled = key === "" ? {} : await node.poll(chain, [key]);
        const found = polled[key] as Record<string, unknown> | undefined;
        if (found === undefined) return new Response("request key not found", { status: 404 });
        data = found;
      }
    }
    if (typeof data.error === "string") return new Response(data.error, { status: 400 });
    return Response.json(data);
  } catch (error) {
    return new Response(error instanceof Error ? error.message : String(error), { status: 500 });
  }
}

function deployEvents(host: PreviewHost, request: Request): Promise<Response> {
  const seen = Number(request.headers.get("last-event-id") ?? Number.NaN);
  const respond = (event: DeployedEvent | undefined): Response => {
    const current = event ?? host.deployed();
    const lines = [`retry: 0`, `id: ${String(current.revision)}`];
    if (event !== undefined) lines.push("event: deployed", `data: ${JSON.stringify(event)}`);
    return new Response(`${lines.join("\n")}\n\n`, {
      headers: { "content-type": "text/event-stream", "cache-control": "no-store" },
    });
  };
  const latest = host.deployed();
  if (Number.isFinite(seen) && latest.revision > seen) return Promise.resolve(respond(latest));
  return new Promise((resolve) => {
    const stop = host.onDeployed((event) => {
      clearTimeout(timer);
      stop();
      resolve(respond(event));
    });
    const timer = setTimeout(() => {
      stop();
      resolve(respond(undefined));
    }, DEPLOY_WAIT_MS);
  });
}

function networkModule(network: PreviewNetwork): string {
  const options = { ...(network.url === undefined ? {} : { url: network.url }), bindings: network.bindings };
  return `import { network as createNetwork, onDeployed as subscribeDeployed } from "@pact-toolbox/wasm";

export const network = createNetwork(${JSON.stringify(network.id)}, ${JSON.stringify(options)});
export const networks = { [network.id]: network, ...(network.local ? { local: network } : {}) };
export const chains: readonly number[] = ${JSON.stringify(network.chains.length > 0 ? network.chains : [0])};
export const namespace: string | null = ${JSON.stringify(network.namespace)};
export const accounts = ${JSON.stringify(network.accounts)};
export const onDeployed = (callback: (event: { revision: number; modules: readonly string[] }) => void) =>
  subscribeDeployed(network, callback);
`;
}

/** The global the page's provider is kept under across hot updates of its module. */
const WALLET_KEY = "pact-toolbox:preview-wallet";

/**
 * The page's wallet: a Kadena provider announced as an extension announces
 * itself, each request a `wallet.request` service the playground answers with
 * its dev wallet and approval dialogs. The module accepts its own updates, so
 * a change of network or accounts in the playground reaches the provider in
 * place as the events an extension would send.
 */
function walletModule(state: WalletState): string {
  const network = {
    id: state.network.networkId,
    networkId: state.network.networkId,
    name: state.network.networkName ?? state.network.networkId,
    url: state.network.urls?.[0] ?? "",
    urls: state.network.urls ?? [],
    ...(state.network.chainId === undefined ? {} : { chainId: String(state.network.chainId) }),
  };
  return `import { announceKadenaProvider } from "@pact-toolbox/wallet";

type Listener = (...args: unknown[]) => void;
interface State { network: { networkId: string }; accounts: string; connected: boolean }
interface Installed { state: State; emit(event: string, ...args: unknown[]): void }
interface Bridge { call(service: string, args?: unknown): Promise<unknown> }

const state: State = ${JSON.stringify({ network, accounts: state.accounts, connected: state.connected })};
const scope = globalThis as unknown as Record<symbol, unknown>;
const key = Symbol.for(${JSON.stringify(WALLET_KEY)});
const installed = scope[key] as Installed | undefined;

if (installed === undefined) {
  const bridge = scope[Symbol.for(${JSON.stringify(PREVIEW_BRIDGE_KEY)})] as Bridge;
  const listeners = new Map<string, Set<Listener>>();
  const provider = {
    isKadena: true,
    isPactDevWallet: true,
    request: <T,>(args: { method: string; networkId?: string; data?: unknown }) =>
      bridge.call("wallet.request", args) as Promise<T>,
    on(event: string, listener: Listener) {
      const set = listeners.get(event) ?? new Set<Listener>();
      set.add(listener);
      listeners.set(event, set);
    },
    off(event: string, listener: Listener) {
      listeners.get(event)?.delete(listener);
    },
  };
  scope[key] = {
    state,
    emit(event, ...args) {
      for (const listener of [...(listeners.get(event) ?? [])]) listener(...args);
    },
  } satisfies Installed;
  announceKadenaProvider({
    info: {
      uuid: globalThis.crypto.randomUUID(),
      id: "playground",
      name: "Playground Dev Wallet",
      rdns: "io.kadena.playground",
      kind: "embedded",
    },
    provider,
  });
} else {
  const before = installed.state;
  installed.state = state;
  if (JSON.stringify(before.network) !== JSON.stringify(state.network)) {
    installed.emit("res_networkChange", state.network);
  }
  if (before.connected && !state.connected) installed.emit("res_disconnect");
  else if (before.accounts !== state.accounts) installed.emit("res_accountChange");
}

import.meta.hot?.accept();
`;
}

/**
 * `@pact-toolbox/vitest` and `@pact-toolbox/rstest` as a test in the preview
 * imports them: the preview's runner with `pactToolbox`'s fixtures, `network`
 * the playground's local network, `client` a client of it, `accounts` its
 * development accounts signing with their keys, and Pact's matchers. Each
 * test starts on the network as the last deploy left it and the network
 * returns to where it was afterwards, as `pact test` isolates tests.
 */
export const TEST_ACCOUNTS = "pact.testAccounts";
export const TEST_BEGIN = "pact.testBegin";
export const TEST_END = "pact.testEnd";

const TEST_MODULE = `import { pactMatchers } from "@pact-toolbox/test";
import { createClient, signWithKey } from "@pact-toolbox/wasm";
import { network } from "virtual:pact-toolbox/test-network";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as base } from "vitest";

interface Account { name: string; account: string; publicKey: string; secretKey: string }
interface Bridge { call(service: string, args?: unknown): Promise<unknown> }

expect.extend(pactMatchers);

const bridge = (globalThis as unknown as Record<symbol, Bridge>)[Symbol.for(${JSON.stringify(PREVIEW_BRIDGE_KEY)})];

async function accounts() {
  const held = (await bridge.call(${JSON.stringify(TEST_ACCOUNTS)})) as Account[];
  return Object.fromEntries(
    held.map((one) => [one.name, { ...one, sign: <C,>(command: C): C => signWithKey(command as never, one.secretKey) as C }]),
  );
}

let isolated: unknown;
beforeEach(async () => {
  isolated = await bridge.call(${JSON.stringify(TEST_BEGIN)});
});
afterEach(async () => {
  await bridge.call(${JSON.stringify(TEST_END)}, isolated);
});

export const test = base.extend({
  network: [async (_context: unknown, use: (value: unknown) => Promise<void>) => use(network), { scope: "file" }],
  accounts: [async (_context: unknown, use: (value: unknown) => Promise<void>) => use(await accounts()), { scope: "file" }],
  client: async (_context: unknown, use: (value: unknown) => Promise<void>) => use(createClient(network)),
});
export const it = test;
export { afterAll, afterEach, beforeAll, beforeEach, describe, expect, pactMatchers };
`;

/**
 * The Pact playground's bridges into its dApp preview. The dApp runs the
 * real `@pact-toolbox/*` packages (host packages); its local network is the
 * preview's own origin, whose `/chainweb/` the playground answers from its
 * in-browser node and whose `/dev/events` streams the playground's deploys as
 * `pact dev` does; `virtual:pact-toolbox/network` is the network the
 * playground has selected; and the dev wallet is a provider on the page whose
 * requests the playground answers.
 */
export function pactPreviewAdapter(host: PreviewHost): PreviewAdapter {
  return {
    providers: ["virtual:pact-toolbox/wallet"],
    env: () => ({
      "virtual:pact-toolbox/network": networkModule(host.network()),
      "virtual:pact-toolbox/test-network": networkModule(host.testNetwork()),
      "virtual:pact-toolbox/wallet": walletModule(host.wallet()),
      "@pact-toolbox/vitest": TEST_MODULE,
      "@pact-toolbox/rstest": TEST_MODULE,
    }),
    routes: [
      { prefix: "/chainweb/", handle: (request) => answerNode(host, request) },
      { prefix: "/dev/events", handle: (request) => deployEvents(host, request) },
    ],
    services: {
      "wallet.request": async (args, caller) => {
        const provider = await host.walletProvider(caller.session);
        return provider.request(args as { method: string; networkId?: string; data?: unknown });
      },
    },
  };
}
