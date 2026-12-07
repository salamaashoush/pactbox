import { PREVIEW_BRIDGE_KEY, type PreviewAdapter, type PreviewSession } from "@barqjs/arc-playground";
import { renderTestVirtualNetwork } from "@pact-toolbox/test";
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
  /** Reactive: the runner the workspace's tests use, as `pact test` finds it in `package.json`. */
  testRunner(): "vitest" | "rstest";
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

const NODE_PATH = /\/chainweb\/0\.0\/[^/]+\/chain\/(\d+)\/pact\/(?:api\/v1\/(local|send|poll|listen)|(spv))$/;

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
  const op = match[2] ?? match[3];
  const node = host.node();
  const body = request.method === "POST" ? await request.text() : "";
  try {
    if (op === "spv") {
      const proof = await node.spvRaw(chain, body);
      if (typeof proof !== "string") return new Response(proof.error, { status: 400 });
      host.onSent();
      return Response.json(proof);
    }
    let data: Record<string, unknown>;
    switch (op) {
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

/** Where the preview answers the test host: `/lease`, and each worker's network below `/w/<worker>`. */
const TEST_HOST = "/test-host";

/** Where a test worker finds the test host's handle, as Rstest's global setup leaves it. */
const TEST_HOST_ENV = "PACT_TOOLBOX_HOST";

/** The network a test worker's code gets, as the runner plugins resolve `virtual:pact-toolbox/network` in tests. */
const TEST_NETWORK = "virtual:pact-toolbox/test-network";

const json = (status: number, body: string): Response =>
  new Response(body, { status, headers: { "content-type": "application/json" } });

/**
 * The test host `pact test` starts, answered from the playground: a lease
 * gives each test worker a fork of the project deployed apart from the
 * node, whose Chainweb API and `/dev/*` routes are below the worker's URL.
 */
async function answerTestHost(host: PreviewHost, request: Request): Promise<Response> {
  const url = new URL(request.url);
  const rest = url.pathname.slice(TEST_HOST.length);
  const node = host.node();
  if (rest === "/lease") {
    const asked = JSON.parse((await request.text()) || "{}") as { worker?: string };
    const worker = asked.worker ?? "1";
    const lease = await node.testLease(worker);
    if ("error" in lease) return json(500, JSON.stringify({ error: lease.error }));
    return Response.json({ ...lease, url: `${url.origin}${TEST_HOST}/w/${encodeURIComponent(worker)}` });
  }
  const at = /^\/w\/([^/]+)(\/.*)$/.exec(rest);
  if (at === null) return json(404, JSON.stringify({ error: `no test host route ${rest}` }));
  const answer = await node.testRequest(
    decodeURIComponent(at[1] ?? ""),
    request.method,
    `${at[2] ?? "/"}${url.search}`,
    request.method === "POST" ? await request.text() : null,
  );
  if ("error" in answer) return json(500, JSON.stringify({ error: answer.error }));
  return json(answer.status, answer.body);
}

/**
 * What `@pact-toolbox/vitest`'s global setup provides its workers, and
 * `@pact-toolbox/rstest`'s puts in their environment: the test host's
 * handle, here the playground's, on the preview origin.
 */
function testHostHandle(origin: string) {
  return {
    handle: {
      control: `${origin}${TEST_HOST}`,
      networkId: "development",
      chains: [],
      homeNamespace: null,
      namespace: null,
      bindings: {},
      accounts: [],
      capabilities: { snapshot: true, time: true, mine: true },
    },
    isolation: "test",
  };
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

/**
 * `virtual:pact-toolbox/network`. Pages and test workers load one build of
 * the preview, so the module tells a test worker by the test host's handle
 * in its environment and gives it the worker's leased network, which
 * `@pact-toolbox/vitest` and `@pact-toolbox/rstest` resolve the module to in
 * a test run; the page gets the network the playground has selected.
 */
function networkModule(network: PreviewNetwork): string {
  const options = { ...(network.url === undefined ? {} : { url: network.url }), bindings: network.bindings };
  return `import { network as createNetwork, onDeployed as subscribeDeployed } from "@pact-toolbox/wasm";

type Network = ReturnType<typeof createNetwork>;
interface Deployed { revision: number; modules: readonly string[] }
interface Account { name: string; account: string; publicKey: string }
interface TestNetwork {
  network: Network;
  networks: Readonly<Record<string, Network>>;
  chains: readonly number[];
  namespace: string | null;
  accounts: readonly Account[];
  onDeployed(callback: (event: Deployed) => void): () => void;
}

const scope = globalThis as { process?: { env?: Record<string, string | undefined> } };
const tested: TestNetwork | undefined =
  scope.process?.env?.[${JSON.stringify(TEST_HOST_ENV)}] === undefined ? undefined : await import(${JSON.stringify(TEST_NETWORK)});
const selected = tested === undefined ? createNetwork(${JSON.stringify(network.id)}, ${JSON.stringify(options)}) : undefined;

export const network: Network = tested?.network ?? (selected as Network);
export const networks: Readonly<Record<string, Network>> = tested?.networks ?? { [network.id]: network, ...(network.local ? { local: network } : {}) };
export const chains: readonly number[] = tested?.chains ?? ${JSON.stringify(network.chains.length > 0 ? network.chains : [0])};
export let namespace: string | null = tested === undefined ? ${JSON.stringify(network.namespace)} : tested.namespace;
export const accounts: readonly Account[] = tested?.accounts ?? ${JSON.stringify(network.accounts)};
export const onDeployed = (callback: (event: Deployed) => void): (() => void) =>
  tested === undefined ? subscribeDeployed(network, callback) : tested.onDeployed(callback);

if (tested !== undefined) {
  // The lease arrives after this module loads; follow the test network's own binding.
  const { subscribeWorkerSession } = await import("@pact-toolbox/test");
  subscribeWorkerSession(() => {
    namespace = tested.namespace;
  });
}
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
 * The Pact playground's bridges into its dApp preview. The dApp runs the
 * real `@pact-toolbox/*` packages (host packages); its local network is the
 * preview's own origin, whose `/chainweb/` the playground answers from its
 * in-browser node and whose `/dev/events` streams the playground's deploys as
 * `pact dev` does; `virtual:pact-toolbox/network` is the network the
 * playground has selected; and the dev wallet is a provider on the page whose
 * requests the playground answers. Its tests run the real
 * `@pact-toolbox/vitest` or `@pact-toolbox/rstest`, whose setup file leases
 * each test file a network of its own from the test host at `origin`.
 */
export function pactPreviewAdapter(host: PreviewHost, origin: string): PreviewAdapter {
  return {
    providers: ["virtual:pact-toolbox/wallet"],
    env: () => ({
      "virtual:pact-toolbox/network": networkModule(host.network()),
      [TEST_NETWORK]: renderTestVirtualNetwork(),
      "virtual:pact-toolbox/wallet": walletModule(host.wallet()),
      "virtual:pact-toolbox/dev-wallet": "export {};\n",
    }),
    routes: [
      { prefix: "/chainweb/", handle: (request) => answerNode(host, request) },
      { prefix: "/dev/events", handle: (request) => deployEvents(host, request) },
      { prefix: `${TEST_HOST}/`, handle: (request) => answerTestHost(host, request) },
    ],
    tests: {
      setupFiles: () => [`@pact-toolbox/${host.testRunner()}/setup`],
      provide: () => ({ pactToolbox: testHostHandle(origin) }),
      env: () => ({ [TEST_HOST_ENV]: JSON.stringify(testHostHandle(origin)) }),
    },
    services: {
      "wallet.request": async (args, caller) => {
        const provider = await host.walletProvider(caller.session);
        return provider.request(args as { method: string; networkId?: string; data?: unknown });
      },
    },
  };
}
