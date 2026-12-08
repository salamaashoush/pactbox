import { type Settings, type SourceLocation, confirm, quickPick, toast, useCommands } from "@barqjs/arc";
import {
  type CoverageNode,
  type OpenOptions,
  type Problem,
  type ReplCommand,
  type ReplCompletion,
  runLogStore,
  type ReplOutput,
  type ReplSuggestion,
  type TestNode,
  ansiStyle,
  languageCompletion,
  plainDoc,
} from "@barqjs/arc-workbench";
import { type EditorCoverage, type MonacoInlineAnnotation, type MonacoLanguageClient } from "@barqjs/arc-monaco";
import {
  type Playground,
  type PlaygroundOpened,
  type PreviewSession,
  type TestProvider,
} from "@barqjs/arc-playground";
import * as monaco from "monaco-editor";
import {
  type Signal,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  untrack,
} from "@barqjs/core";
import { persisted, persistedSession } from "@barqjs/primitives/storage";
import { SessionStopped } from "@barqjs/primitives/worker";

import { EXAMPLES } from "../examples/index.ts";
import { createLocalPactBridge } from "./bridge.ts";
import { located, outcomeLook } from "./deploy.ts";
import { registerPact } from "./language.ts";
import { activeNetworkScope, resolveDeployTarget } from "../state/deploy.ts";
import type {
  DeploySetup,
  ProjectMeta,
  PublicNetwork,
  StepProgress,
  CallAnswer,
  CallRequest,
  ChainResult,
  DeployOutcome,
  DeployReport,
  DevAccount,
  DevNetwork,
  FileCoverage,
  RunResult,
  SourceSpan,
  TestUnit,
} from "./protocol.ts";
import { startSession } from "./session.ts";
import {
  appEntryOf,
  filesOf,
  isPact,
  type ChainDoc,
  chainTab,
  pathOf,
  chainUri,
  uriOf,
} from "./workspace.ts";
import { type WorkspaceCopy } from "../views/ModulePage.tsx";
import {
  type CustomNodeEntry,
  type NetworkChoices,
  type NetworkTarget,
  chainGroup,
  networkGroups,
  shortTargetName,
  targetId,
  targetOf,
} from "../views/NetworkPicker.tsx";
import { CONSOLE_URI } from "./console.ts";
import { DevWallet, type HeldKey } from "@pactbox/dev-wallet";
import {
  type DevWalletConnection,
  type DevWalletProvider,
  type DevWalletSignRequest,
  createDevWalletProvider,
  devWalletAdapter,
} from "@pactbox/wallet-dev";
import type { Wallet } from "@pactbox/wallet";
import * as wasmRuntime from "@pactbox/wasm";
import {
  FUND_AMOUNT,
  type WalletFundRequest,
  type WalletTransferRequest,
  approveExternalSigning,
  approveSigning,
  requestConnection,
  requestUnlock,
} from "@pactbox/wallet-ui/dev";
import {
  type ExternalWalletId,
  type ExternalWalletSession,
  connectExternalWallet,
} from "./external-wallet.ts";
import {
  type FundOutcome,
  type IndexerInfo,
  type RemoteTarget,
  clearRemoteCache,
  clearRemoteJournal,
  discoverNode,
  explorerUrlFor,
  explorerTxUrl,
  fetchIndexedTransactions,
  probeIndexer,
  remoteCall,
  remoteDeploy,
  remoteDescribe,
  remoteFund,
  signWithHeld,
  remoteModules,
  remoteRead,
  remoteSurface,
} from "./remote.ts";
import { deployWith, sendCall } from "./signing.ts";
import {
  type Transaction,
  fromCall,
  fromDeploy,
  asRun,
  type TransactionData,
} from "./transactions.ts";
import { type Described } from "../views/ModulesView.tsx";
import type { CompileTarget } from "./target.ts";
import { gasAnnotations as gasNotes, pactAnalysis } from "./analysis.ts";
import { LazyZkClient } from "./zk-client.ts";
import { SETTINGS, serverSettings } from "./settings.ts";
import type { DeployedEvent, PreviewHost } from "../preview/adapter.ts";

/** Where the dApp preview runs, on an origin of its own; empty when this build runs single-origin srcdoc mode. */
export const PREVIEW_ORIGIN = import.meta.env.VITE_PREVIEW_ORIGIN ?? "";

/** Origin used by in-preview fetches and wallet metadata (falls back to the srcdoc virtual origin). */
const EFFECTIVE_PREVIEW_ORIGIN = PREVIEW_ORIGIN || "https://preview.barq.invalid";

/** Where the playground reads and calls: the in-browser network, or a real one. */
type Target = NetworkTarget;

function isPosition(
  value: unknown,
): value is { line: number; character: number } {
  if (typeof value !== "object" || value === null) return false;
  const at = value as { line?: unknown; character?: unknown };
  return typeof at.line === "number" && typeof at.character === "number";
}

function locationOf(span: SourceSpan): SourceLocation {
  return {
    uri: uriOf(span.source),
    line: span.start.line + 1,
    column: span.start.col + 1,
    endLine: span.end.line + 1,
    endColumn: span.end.col + 1,
  };
}

/** What a run printed, then its error, as the console shows them. */
function outputsOf(run: RunResult): ReplOutput[] {
  const outputs: ReplOutput[] = run.output.map((line) => ({
    kind: line.channel === "print" ? "stdout" : "info",
    text: line.text,
  }));
  if (run.error !== null) outputs.push({ kind: "error", text: run.error });
  return outputs;
}

function sameSpan(a: SourceSpan, b: SourceSpan): boolean {
  return (
    a.source === b.source &&
    a.start.line === b.start.line &&
    a.start.col === b.start.col &&
    a.end.line === b.end.line &&
    a.end.col === b.end.col
  );
}

/**
 * A script run as the REPL shows it: what it printed, less each
 * expectation's own line, which the Tests view lists, and one line counting
 * them at the end.
 */
function scriptOutputsOf(run: RunResult): ReplOutput[] {
  const outputs: ReplOutput[] = run.output
    .filter((line) => !run.tests.some((test) => sameSpan(test.span, line.span)))
    .map((line) => ({ kind: line.channel === "print" ? "stdout" : "info", text: line.text }));
  if (run.error !== null) outputs.push({ kind: "error", text: run.error });
  const failed = run.tests.filter((test) => !test.passed);
  for (const test of failed) outputs.push({ kind: "error", text: test.message ?? `${test.name} failed` });
  if (run.tests.length > 0) {
    const passed = run.tests.length - failed.length;
    const word = (count: number) => (count === 1 ? "expectation" : "expectations");
    outputs.push(
      failed.length === 0
        ? { kind: "info", text: `${String(passed)} ${word(passed)} passed. The Tests view lists them.` }
        : {
            kind: "error",
            text: `${String(failed.length)} of ${String(run.tests.length)} ${word(run.tests.length)} failed. The Tests view lists them.`,
          },
    );
  }
  return outputs;
}

/** A script's tests as the session lists them, with a run's results put on the ones it ran. */
function scriptTests(path: string, units: readonly TestUnit[], ran?: RunResult): TestNode {
  const children: TestNode[] = units
    .filter((unit) => unit.kind !== "Transaction")
    .map((unit, at): TestNode => {
      const name = unit.path ?? unit.kind;
      // A result is the unit's when its source sits inside the unit's span.
      const result = ran?.tests.find(
        (test) =>
          test.span.source === unit.span.source &&
          test.span.start.line >= unit.span.start.line &&
          test.span.end.line <= unit.span.end.line,
      );
      return {
        id: `${path}#${String(at)}`,
        name,
        status: ran === undefined ? "queued" : result === undefined ? "skipped" : result.passed ? "passed" : "failed",
        location: locationOf(unit.span),
        ...(result === undefined || result.passed || result.message === null
          ? {}
          : { failure: { message: result.message, location: locationOf(result.span) } }),
      };
    });
  if (ran !== undefined && ran.error !== null) {
    children.push({
      id: `${path}#error`,
      name: "the script stopped",
      status: "failed",
      failure: {
        message: ran.error,
        ...(ran.errorSpan === null ? {} : { location: locationOf(ran.errorSpan) }),
      },
      ...(ran.errorSpan === null ? {} : { location: locationOf(ran.errorSpan) }),
    });
  }
  return { id: path, name: path, location: { uri: uriOf(path), line: 1 }, children };
}


/**
 * The Pact playground's domain: the session worker and its network, the
 * wallets, deploys, module pages and the REPL's commands, over the
 * workspace, documents and language client `playground` holds.
 */
export function pactDomain(
  playground: Playground,
  settings: Settings<typeof SETTINGS>,
  [compileTarget, setCompileTarget]: Signal<CompileTarget>,
) {
  const { fs, documents: docs } = playground;
  const client = playground.client as MonacoLanguageClient;

  /** What the last run that loaded each file reached of it. */
  const [covered, setCovered] = createSignal<ReadonlyMap<string, FileCoverage>>(new Map());
  const [coverageShown, setCoverageShown] = createSignal(false);
  function keepCoverage(ran: RunResult): void {
    if (ran.coverage.length === 0) return;
    setCovered((before) => {
      const next = new Map(before);
      for (const file of ran.coverage) next.set(file.path, file);
      return next;
    });
  }
  const coverage = createMemo((): CoverageNode[] =>
    [...covered().values()].map((file) => ({
      id: file.path,
      label: file.path,
      location: { uri: uriOf(file.path), line: 1 },
      measures: [
        { id: "lines", label: "Lines", ...file.lines },
        { id: "functions", label: "Functions", ...file.functions },
        { id: "branches", label: "Branches", ...file.branches },
      ],
    })),
  );
  /** The gutter's marks for `path`, while coverage is shown. */
  function editorCoverage(path: string): EditorCoverage | undefined {
    const file = coverageShown() ? covered().get(path) : undefined;
    return file === undefined
      ? undefined
      : { lines: new Map(file.lineStates.map((one) => [one.line + 1, one.state] as const)) };
  }
  function showCoverage(path?: string): void {
    if (path !== undefined) playground.show(path);
    setCoverageShown(true);
  }

  const [projectMeta, setProjectMeta] = createSignal<ProjectMeta | null>(null);
  const deployListeners = new Set<(event: DeployedEvent) => void>();
  /** The project's home namespace and active bindings, driven by `pact.toml` and the latest deploy. */
  const previewBindings = () => {
    const meta = projectMeta();
    const home = meta?.namespace || meta?.name || playground.project().name;
    const rep = report();
    const namespace = rep !== undefined && "namespace" in rep && rep.namespace ? rep.namespace : home;
    const bindings: Record<string, string> = { [home]: namespace };
    if (meta?.hasDependencies) {
      bindings["kip"] = "kip";
      bindings["marmalade-v2"] = "marmalade-v2";
    }
    return { bindings, namespace };
  };
  /** The in-browser node as the preview reaches it, with its development accounts. */
  const localPreviewNetwork = () => {
    const current = network();
    return {
      ...previewBindings(),
      chains: current !== undefined && "chains" in current ? current.chains : [],
      id: "development",
      url: EFFECTIVE_PREVIEW_ORIGIN,
      accounts: accounts().map((one) => ({
        name: one.name,
        account: one.account,
        publicKey: one.public,
        ...(one.scheme === undefined ? {} : { scheme: one.scheme }),
        ...(one.keysetKey === undefined ? {} : { keysetKey: one.keysetKey }),
      })),
    };
  };
  const previewHost: PreviewHost = {
    network: () => {
      const remote = remoteTargetOf(target());
      if (remote === undefined) return localPreviewNetwork();
      return {
        ...previewBindings(),
        chains: chains(),
        id: remote.id,
        ...(remote.url === undefined ? {} : { url: remote.url }),
        accounts: [],
      };
    },
    testRunner: () => {
      let named: Record<string, string> = {};
      try {
        const manifest = JSON.parse(fs.read("package.json") ?? "{}") as {
          dependencies?: Record<string, string>;
          devDependencies?: Record<string, string>;
        };
        named = { ...manifest.dependencies, ...manifest.devDependencies };
      } catch {
        // A package.json mid-edit names no runner; the build reports it.
      }
      return "@pactbox/rstest" in named && !("@pactbox/vitest" in named) ? "rstest" : "vitest";
    },
    wallet: () => ({
      network: walletNetworkOf(target(), chain()),
      accounts: [account() ?? "", ...walletKeys().map((key) => key.public)].join(","),
      connected: connectedApps().length > 0,
    }),
    node: () =>
      createLocalPactBridge(session, {
        networkId: activeNetworkScope(untrack(target)),
        onRecord: record,
        onSent: () => scheduleSaveChainState(),
      }),
    onSent: () => setLedger((n) => n + 1),
    onDeployed: (listener) => {
      deployListeners.add(listener);
      return () => deployListeners.delete(listener);
    },
    deployed: () => untrack(deployedEvent),
    walletProvider: previewWallet,
  };
  /** `.repl` scripts' tests, listed and run by the session. */
  const replTests: TestProvider = {
    matches: (path) => path.endsWith(".repl"),
    discover: async (path, source) =>
      scriptTests(path, await session.call("listTests", [path, source])),
    async run(path, run) {
      const stop = (): void => session.stop();
      run.signal.addEventListener("abort", stop, { once: true });
      try {
        await session.call("setFiles", [filesOf(fs)]);
        const units = await session.call("listTests", [path, fs.read(path) ?? ""]);
        const listed = scriptTests(path, units);
        const one = run.only?.length === 1 ? run.only[0] : undefined;
        const line = listed.children?.find((test) => test.id === one)?.location?.line;
        const ran =
          line === undefined
            ? await session.call("runScript", [path])
            : await session.call("runUnit", [path, line - 1]);
        keepCoverage(ran);
        const node = scriptTests(path, units, ran);
        const counts = (node.children ?? []).reduce(
          (sum, test) => ({
            passed: sum.passed + (test.status === "passed" ? 1 : 0),
            failed: sum.failed + (test.status === "failed" ? 1 : 0),
          }),
          { passed: 0, failed: 0 },
        );
        playground.log(
          "tests",
          counts.failed > 0 ? "error" : "info",
          `${path}: ${String(counts.passed)} passed, ${String(counts.failed)} failed`,
        );
        return node;
      } finally {
        run.signal.removeEventListener("abort", stop);
      }
    },
  };

  const session = startSession(() => filesOf(fs));
  const zkClient = new LazyZkClient();
  const wallet = new DevWallet();
  wallet.onApproval(approveSigning);
  wallet.onUnlockRequest((names) => requestUnlock(wallet, names));
  const devSigner = devWalletAdapter(wallet, { runtime: wasmRuntime });
  const [connectedApps, setConnectedApps] = createSignal<readonly DevWalletConnection[]>([]);
  const walletProviders = new Set<DevWalletProvider>();
  const refreshConnectedApps = (): void => {
    setConnectedApps(
      [...walletProviders].flatMap((p) => {
        const connection = p.connection();
        return connection === undefined ? [] : [connection];
      }),
    );
  };
  const [autoApproveDevTxs, setAutoApproveDevTxs] = persistedSession(
    "pact-playground:auto-approve",
    false,
  );
  let walletHeld: () => void = () => {};
  const walletLoaded = new Promise<void>((resolve) => {
    walletHeld = resolve;
  });
  const previewWallets = new Map<Window, { session: number; provider: DevWalletProvider }>();
  /**
   * The wallet a preview page load talks to. A page asks for its accounts as
   * soon as it loads, so it waits until the wallet holds the network's dev
   * accounts: asked earlier, the wallet would offer none.
   */
  async function previewWallet(page: PreviewSession): Promise<DevWalletProvider> {
    await walletLoaded;
    for (const [one, held] of previewWallets) {
      if (one.closed || (one === page.page && held.session !== page.id)) {
        held.provider.dispose();
        walletProviders.delete(held.provider);
        previewWallets.delete(one);
      }
    }
    const current = previewWallets.get(page.page);
    if (current !== undefined) return current.provider;
    const appName = playground.project().name;
    const provider = createDevWalletProvider(wallet, {
      origin: EFFECTIVE_PREVIEW_ORIGIN,
      appName,
      persistKey: `pact-playground:wallet-session:${appName}`,
      network: walletNetworkOf(target(), chain()),
      activeAccount: account(),
      onConnectRequest: async (req) => {
        const chosen = await requestConnection({ ...req, preferredAccount: account() });
        if (chosen !== null && chosen.length > 0) {
          toast.success(`Connected ${appName} to Playground Dev Wallet`);
        }
        return chosen;
      },
      onSignRequest: approvePreviewSigning,
      onConnectionChange: refreshConnectedApps,
    });
    walletProviders.add(provider);
    previewWallets.set(page.page, { session: page.id, provider });
    return provider;
  }

  async function approvePreviewSigning(req: DevWalletSignRequest): Promise<boolean> {
    if (autoApproveDevTxs() && req.reviews.every((r) => r.verdict === "silent")) {
      return true;
    }
    const first = req.reviews[0];
    let senderLabel: string | undefined;
    let senderBalance: string | null | undefined;
    let onFundSender: (() => Promise<string | null>) | undefined;
    if (first !== undefined) {
      const matched = signers().find(
        (s) => s.account === first.sender || s.name === first.sender,
      );
      senderLabel =
        matched?.name ??
        first.signers.find((s: { readonly held: string | null }) => s.held !== null)?.held ??
        undefined;
      const chainNum = Number.parseInt(first.chain, 10);
      if (Number.isFinite(chainNum)) {
        try {
          const read = await readOn(
            chainNum,
            '(try "" (format "{}" [(coin.get-balance (read-string "a"))]))',
            { a: first.sender },
          );
          const raw =
            "result" in read &&
            (read.result as { status?: string }).status === "success"
              ? (read.result as { data?: unknown }).data
              : "";
          senderBalance = typeof raw === "string" && raw.length > 0 ? raw : null;
        } catch {
          senderBalance = undefined;
        }
        // A k: or q: sender with no key known is guarded by its own.
        const fundPubKey =
          matched?.keysetKey ??
          matched?.public ??
          (/^[kq]:/.test(first.sender) ? "" : undefined);
        if (fundPubKey !== undefined && faucetFn() !== undefined) {
          onFundSender = async () => {
            await fundAny({
              account: first.sender,
              keys: fundPubKey === "" ? [] : [fundPubKey],
              chain: chainNum,
              amount: FUND_AMOUNT,
            });
            const after = await readOn(
              chainNum,
              '(try "" (format "{}" [(coin.get-balance (read-string "a"))]))',
              { a: first.sender },
            );
            const val =
              "result" in after &&
              (after.result as { status?: string }).status === "success"
                ? (after.result as { data?: unknown }).data
                : "20.0";
            return typeof val === "string" && val.length > 0 ? val : "20.0";
          };
        }
      }
    }
    const res = await approveExternalSigning({
      origin: req.origin,
      appName: req.appName ?? playground.project().name,
      reviews: req.reviews,
      senderLabel,
      senderBalance,
      onFundSender,
    });
    if (res.autoApprove) setAutoApproveDevTxs(true);
    return res.approved;
  }

  /** The wallet's own keys it holds open, which sign beside the development accounts. */
  const [walletKeys, setWalletKeys] = createSignal<readonly HeldKey[]>([]);
  /** Optional connected external wallet (eckoWALLET / Chainweaver) for real-network signing. */
  const [externalWallet, setExternalWallet] = createSignal<ExternalWalletSession | null>(null);
  /** Recent transactions fetched from the active node's GraphQL indexer, when available. */
  const [indexedTxs, setIndexedTxs] = createSignal<readonly TransactionData[]>([]);
  const [indexerLoading, setIndexerLoading] = createSignal(false);
  /** Custom nodes remembered across network switches & reloads. */
  const [customNodes, setCustomNodes] = persisted<readonly CustomNodeEntry[]>(
    "pact-playground-custom-nodes",
    [],
  );
  function rememberCustomNode(node: CustomNodeEntry): void {
    setCustomNodes([node, ...untrack(customNodes).filter((n) => n.url !== node.url)].slice(0, 6));
  }

  function syncSignerKeys(held: readonly HeldKey[], ext: ExternalWalletSession | null): void {
    const map: Record<string, string> = {};
    for (const k of held) map[k.name] = k.keysetKey;
    if (ext !== null) {
      for (const acc of ext.accounts) {
        const pub = acc.keys?.[0]?.keysetKey ?? acc.publicKeys[0];
        if (pub) {
          const label = acc.label ?? acc.accountName;
          map[label] = pub;
          map[acc.accountName] = pub;
        }
      }
    }
    void session
      .call("setSignerKeys", [map])
      .then(() => session.call("deploySetup", []))
      .then((nextSetup) => setSetup(nextSetup))
      .catch(() => {});
  }

  onCleanup(
    wallet.onChange(() => {
      const held = wallet.held.filter((k) => !k.dev);
      setWalletKeys(held);
      syncSignerKeys(held, untrack(externalWallet));
    }),
  );
  const [builtinPages, setBuiltinPages] = createSignal<readonly (readonly [string, string])[]>([]);
  const [replModules, setReplModules] = createSignal<readonly string[]>([]);
  registerPact(monaco, async () => {
    const pages = await session.call("builtinPages", []);
    setBuiltinPages(pages);
    return pages.map(([name]) => name);
  });

  const [deployVersion, setDeployVersion] = createSignal(0);
  const [report, setReport] = createSignal<DeployReport | undefined>();
  const [network, setNetwork] = createSignal<DevNetwork | undefined>();
  const [deploying, setDeploying] = createSignal(false);
  /** The manifest network deploys go to; `""` is its first local one. */
  const [deployNetwork, setDeployNetwork] = createSignal("");
  const [setup, setSetup] = createSignal<DeploySetup | undefined>();
  /** The project's modules the last deploy holds, by name. */
  const [deployed, setDeployed] = createSignal<readonly string[]>([]);
  const [chain, setChain] = persisted("pact-playground:active-chain", 0);
  const [account, setAccount] = persisted<string | undefined>(
    "pact-playground:active-account",
    undefined,
  );
  /** Whether the signer is one the user chose, which stays while it exists on chain. */
  const [chosenSigner, setChosenSigner] = persisted("pact-playground:signer-chosen", false);
  const [target, setTarget] = createSignal<Target>({ kind: "local" });
  const [publicNetworks, setPublicNetworks] = createSignal<
    readonly PublicNetwork[]
  >([]);
  const [chainDocs, setChainDocs] = createSignal<ReadonlyMap<string, ChainDoc>>(
    new Map(),
  );
  /** Module pages open in the editor area. */
  const [pages, setPages] = createSignal<
    ReadonlyMap<
      string,
      {
        chain: number;
        name: string;
        focus?: string;
        focusAt: number;
        rerun?: { request: CallRequest; at: number };
      }
    >
  >(new Map());
  const runs = runLogStore<Transaction>({ key: () => `pact-playground/${playground.project().key}` });
  const [transaction, setTransaction] = createSignal<string | undefined>();
  /** Moves whenever the chains' state may have changed: a send, a deploy, a reset. */
  const [ledger, setLedger] = createSignal(0);
  /** Moves whenever the network's modules may have changed. */
  const [networkVersion, setNetworkVersion] = createSignal(0);
  const surfaces = new Map<string, Described>();
  /** Moves whenever a workspace file changes, for what compares against the workspace. */
  const [revision, setRevision] = createSignal(0);
  const [gasAnnotations, setGasAnnotations] = createSignal<
    ReadonlyMap<string, readonly MonacoInlineAnnotation[]>
  >(new Map());
  /** The chain documents the language server holds, shown or not. */
  const served = new Set<string>();
  const deployedEvent = (): DeployedEvent => ({ revision: deployVersion(), modules: deployed() });
  createEffect(deployVersion, (revision) => {
    if (revision === 0) return;
    const event = untrack(deployedEvent);
    for (const listener of [...deployListeners]) listener(event);
  });
  createEffect(
    () => serverSettings(settings.values(), compileTarget()),
    (pact, before) => {
      if (before === undefined) return;
      client.notify("workspace/didChangeConfiguration", { settings: { pact } });
      if (pact.target === "kadena") zkClient.dispose();
    },
  );

  /**
   * The server's lenses name commands its editor runs: Run goes to this
   * page's session so its output reaches the console and tests, Verify
   * opens static analysis, and a reference/implementation count opens
   * Monaco's Peek widget via `editor.trigger` (in Monaco 0.58 those actions
   * are registered with `registerAction2` in `CommandsRegistry`, so
   * `editor.getAction(...)` returns null).
   */
  function triggerPeekOnEditor(
    uri: string,
    at: { line: number; character: number },
    actionId: string,
    attempt = 0,
  ): void {
    const targetUri = monaco.Uri.parse(uri).toString();
    const editor = monaco.editor
      .getEditors()
      .find((ed) => ed.getModel()?.uri.toString() === targetUri);
    if (editor === undefined) {
      if (attempt < 10) {
        setTimeout(() => triggerPeekOnEditor(uri, at, actionId, attempt + 1), 30);
      }
      return;
    }
    const pos = { lineNumber: at.line + 1, column: at.character + 1 };
    editor.setPosition(pos);
    editor.revealPositionInCenterIfOutsideViewport(pos);
    editor.focus();
    // Run after Monaco's CodeLens `mousedown` handler finishes so mouseup
    // cannot steal focus or dismiss the Peek widget as it opens.
    setTimeout(() => {
      editor.setPosition(pos);
      editor.focus();
      editor.trigger("pact.codeLens", actionId, null);
    }, 0);
  }

  function lensCommand(command: {
    title?: string;
    command: string;
    arguments?: unknown[];
  }): boolean {
    const [uri, at] = command.arguments ?? [];
    if (typeof uri !== "string") return false;
    if (command.command === "pact.run") {
      runScript(pathOf(uri), typeof at === "number" ? at : undefined);
      return true;
    }
    if (command.command === "pact.verify") {
      void analysis.analyse();
      playground.layout()?.showPanel("analysis");
      toast("Static analysis refreshed", {
        description: "Full SMT formal verification (@model with Z3/cvc5) runs locally via `pact verify`.",
      });
      return true;
    }
    if (command.command === "pact.showReferences" && isPosition(at)) {
      playground.show(uri);
      const isImpl = /implementation/i.test(command.title ?? "");
      triggerPeekOnEditor(
        uri,
        at,
        isImpl ? "editor.action.peekImplementation" : "editor.action.referenceSearch.trigger",
      );
      return true;
    }
    return false;
  }

  /** A manifest edit changes the networks and signers: read them again once typing pauses. */
  let manifestTimer: ReturnType<typeof setTimeout> | undefined;
  let codegenTimer: ReturnType<typeof setTimeout> | undefined;
  let chainSaveTimer: ReturnType<typeof setTimeout> | undefined;
  let chainLoadEpoch = 0;
  const stopWatching = fs.onChange((change) => {
    setRevision((count) => count + 1);
    if (change.path === "pact.toml") {
      clearTimeout(manifestTimer);
      manifestTimer = setTimeout(() => {
        void refreshNetwork();
        void syncCodegen();
      }, 400);
    }
    if (change.path.endsWith(".pact")) {
      clearTimeout(codegenTimer);
      codegenTimer = setTimeout(() => void syncCodegen(), 600);
    }
    if (change.kind === "write" && gasAnnotations().has(change.path)) {
      setGasAnnotations((prev) => {
        const next = new Map(prev);
        next.delete(change.path);
        return next;
      });
    }
  });

  onSettled(() => {
    void session
      .call("networks", [])
      .then(setPublicNetworks)
      .catch(() => {});
  });
  // Always tear down workers, WASM instances, and Monaco models even
  // if disposal happens before `onSettled` runs (e.g. rapid Vite HMR reloads).
  onCleanup(() => {
    stopWatching();
    clearTimeout(manifestTimer);
    clearTimeout(codegenTimer);
    clearTimeout(chainSaveTimer);
    surfaces.clear();
    zkClient.dispose();
    wallet.destroy();
    for (const held of previewWallets.values()) held.provider.dispose();
    for (const model of monaco.editor.getModels()) {
      model.dispose();
    }
  });

  /** Refreshes parsed `pact.toml` metadata from the session worker. */
  async function refreshProjectMeta(): Promise<ProjectMeta | null> {
    if (!fs.exists("pact.toml")) {
      setProjectMeta(null);
      return null;
    }
    const meta = await session.call("projectMeta", []);
    if (meta !== null && "error" in meta) {
      setProjectMeta(null);
      return null;
    }
    setProjectMeta(meta);
    return meta;
  }

  /** The app's TypeScript client, as `pact new` and `pact codegen` write it; a contracts-only project has none. */
  async function syncCodegen(): Promise<void> {
    if (!fs.exists("pact.toml") || appEntryOf(fs.files()) === undefined) return;
    await session.call("setFiles", [filesOf(fs)]);
    const meta = await refreshProjectMeta();
    const generated = await session.call("codegen", [{ runtime: "wasm" }]);
    if ("error" in generated) return;
    const outPrefix = (meta?.codegenOut ?? "src/pact").replace(/^\/+|\/+$/g, "");
    const nextPaths = new Set<string>();
    for (const [path, contents] of Object.entries(generated.files)) {
      const target = `${outPrefix}/${path}`;
      nextPaths.add(target);
      if (fs.read(target) !== contents) {
        fs.write(target, contents);
      }
    }
    // Prune stale generated TypeScript files removed by a contract rename or manifest edit.
    const prefix = `${outPrefix}/`;
    for (const existing of fs.files()) {
      if (existing.startsWith(prefix) && existing.endsWith(".ts") && !nextPaths.has(existing)) {
        fs.remove(existing);
      }
    }
  }

  /** The local network's mined blocks and deploy journal, kept with the project. */
  const CHAIN_STATE = "chain";
  /** Whether the project's in-browser network has the post-quantum fork. */
  const POST_QUANTUM = "post-quantum";

  /** Persists the local Chainweb devnet's state with the project in front. */
  function scheduleSaveChainState(immediate = false): void {
    const kept = playground.projects.data(playground.project().key);
    clearTimeout(chainSaveTimer);
    const save = (): void => {
      void (async () => {
        try {
          const exported = await session.call("exportChainState", []);
          if (typeof exported === "string" && exported.length > 0) {
            await kept.set(CHAIN_STATE, exported);
          }
        } catch {
          // Ignore export failures if worker is restarting or disposed.
        }
      })();
    };
    if (immediate) save();
    else chainSaveTimer = setTimeout(save, 150);
  }

  /**
   * Restores the project's local chain state, or deploys an app project once
   * when it has none yet.
   */
  async function restoreChainState(autoDeployIfApp: boolean): Promise<void> {
    const kept = playground.projects.data(playground.project().key);
    const myEpoch = ++chainLoadEpoch;
    try {
      await session.call("setFiles", [filesOf(fs)]);
      if (myEpoch !== chainLoadEpoch) return;
      const postQuantum = (await kept.get<boolean>(POST_QUANTUM)) === true;
      if (myEpoch !== chainLoadEpoch) return;
      await session.call("setPostQuantum", [postQuantum]);
      if (untrack(target).kind === "local") setTarget({ kind: "local", postQuantum });
      await session.call("resetNetwork", []);
      if (myEpoch !== chainLoadEpoch) return;
      const saved = await kept.get<string>(CHAIN_STATE);
      if (myEpoch !== chainLoadEpoch) return;

      let restored = false;
      if (saved !== undefined) {
        const res = await session.call("importChainState", [saved]);
        if (myEpoch !== chainLoadEpoch) return;
        if ("error" in res) {
          playground.log("network", "warn", `Cleared stale saved chain state: ${res.error}`);
          await kept.delete(CHAIN_STATE);
        } else {
          restored = true;
          playground.log(
            "network",
            "info",
            `Restored ${String(res.restoredTransactions)} transaction${res.restoredTransactions === 1 ? "" : "s"} across ${String(res.restoredBlocks)} block${res.restoredBlocks === 1 ? "" : "s"} from IndexedDB.`,
          );
          surfaces.clear();
          setNetworkVersion((n) => n + 1);
          setLedger((n) => n + 1);
          setDeployVersion((n) => n + 1);
        }
      }

      await refreshNetwork();
      if (myEpoch !== chainLoadEpoch) return;

      if (!restored && autoDeployIfApp && fs.exists("pact.toml")) {
        deploy();
      }
    } catch (error) {
      playground.log("network", "error", error instanceof Error ? error.message : String(error));
    }
  }

  /** A new project's network starts from genesis, its client is generated, and an app deploys. */
  async function startOver(deployApp: boolean): Promise<void> {
    const myEpoch = ++chainLoadEpoch;
    try {
      await session.call("resetNetwork", []);
      if (myEpoch !== chainLoadEpoch) return;
      await refreshNetwork();
      await syncCodegen();
      if (deployApp) deploy();
    } catch (error) {
      playground.log("network", "error", error instanceof Error ? error.message : String(error));
    }
  }

  /** A project came in front: what the last one left on the network goes, and its own comes back. */
  function opened(project: PlaygroundOpened): void {
    surfaces.clear();
    for (const uri of served) {
      client.notify("textDocument/didClose", { textDocument: { uri } });
    }
    served.clear();
    clearTimeout(chainSaveTimer);
    setReport(undefined);
    setDeployed([]);
    setProjectMeta(null);
    analysis.forget();
    if (project.how === "example") {
      const target = EXAMPLES.find((one) => one.id === project.template)?.target ?? "kadena";
      setCompileTarget(target);
      if (target !== "kadena") playground.layout()?.showPanel("analysis");
    }
    void analysis.analyse();
    if (project.how === "created") {
      void startOver(project.previewed);
      return;
    }
    void restoreChainState(project.previewed);
    if (project.previewed) void syncCodegen();
    else void session.call("setFiles", [filesOf(fs)]).then(() => refreshProjectMeta());
  }
  async function transferKda(req: WalletTransferRequest): Promise<void> {
    const callReq: CallRequest = {
      chain: req.chain,
      module: "coin",
      function: "transfer",
      args: [req.from, req.to, req.amount],
      mode: "send",
      sender: req.from,
      signers: [
        {
          public: req.fromKey,
          caps: [
            { name: "coin.GAS", args: [] },
            { name: "coin.TRANSFER", args: [req.from, req.to, req.amount] },
          ],
        },
      ],
    };
    const rt = remoteTargetOf(untrack(target));
    const answer: CallAnswer =
      rt !== undefined
        ? await remoteCall(session, activeWallet(), rt, callReq)
        : await sendCall(session, devSigner, callReq);
    if ("error" in answer) throw new Error(answer.error);
    if (answer.shown.error) throw new Error(answer.shown.error);
    record(fromCall(callReq, answer));
    setLedger((n) => n + 1);
    if (rt === undefined) scheduleSaveChainState();
  }
  /** The script Run starts from: the open `.repl` file, or the first one. */
  function entry(): string | undefined {
    const current = docs.active();
    if (current?.endsWith(".repl") === true) return current;
    return fs.files().find((path) => path.endsWith(".repl"));
  }

  async function guarded<T>(task: () => Promise<T>): Promise<T | undefined> {
    try {
      return await task();
    } catch (error) {
      const text =
        error instanceof SessionStopped
          ? `Stopped: ${error.message}. The session started over.`
          : String(error);
      playground.repl()?.print({ kind: "error", text });
      return undefined;
    }
  }

  function run(): void {
    const path = entry();
    if (path === undefined) {
      toast("Nothing to run", {
        description: "Add a .repl script to the workspace.",
      });
      return;
    }
    runScript(path);
  }

  /** Runs a script, or with a zero-based `line` the transaction or test there after its setup. */
  function runScript(path: string, line?: number): void {
    playground.layout()?.showPanel("repl");
    void guarded(async () => {
      await session.call("setFiles", [filesOf(fs)]);
      const result =
        line === undefined
          ? await session.call("runScript", [path])
          : await session.call("runUnit", [path, line]);
      const what = line === undefined ? path : `${path}:${String(line + 1)}`;
      keepCoverage(result);
      playground.repl()?.print({ kind: "info", text: `Ran ${what}` }, ...scriptOutputsOf(result));
    });
  }
  /** Runs `task` in the session, which Stop starts over. */
  function inSession(signal: AbortSignal, task: () => Promise<ReplOutput[]>): Promise<ReplOutput[]> {
    const stop = (): void => session.stop();
    signal.addEventListener("abort", stop, { once: true });
    return guarded(task).then((outputs) => {
      signal.removeEventListener("abort", stop);
      return outputs ?? [];
    });
  }

  const info = (text: string): ReplOutput => ({ kind: "info", text });
  const failure = (text: string): ReplOutput => ({ kind: "error", text });

  function scriptSuggestions(scriptsOnly: boolean): ReplSuggestion[] {
    return fs
      .files()
      .filter((path) => path.endsWith(".repl") || (!scriptsOnly && path.endsWith(".pact")))
      .toSorted((a, b) => Number(b.endsWith(".repl")) - Number(a.endsWith(".repl")) || a.localeCompare(b))
      .map((path) => ({
        label: path,
        kind: "file",
        detail: path.endsWith(".repl") ? "REPL script" : "Pact module",
      }));
  }

  function builtinSuggestions(): ReplSuggestion[] {
    return builtinPages().map(([name, category]) => ({
      label: name,
      kind: "function",
      detail: category,
      doc: () => session.call("builtinDoc", [name]).then((doc) => (doc ? plainDoc(doc) : undefined)),
    }));
  }

  function moduleSuggestions(): ReplSuggestion[] {
    return replModules().map((name) => ({ label: name, kind: "module", detail: "Deployed module" }));
  }

  async function testScripts(files: readonly string[]): Promise<ReplOutput[]> {
    if (files.length === 0) return [info("No .repl test scripts in the workspace.")];
    await session.call("setFiles", [filesOf(fs)]);
    const out: ReplOutput[] = [];
    let totalPassed = 0;
    let totalFailed = 0;
    for (const file of files) {
      if (!fs.exists(file)) {
        out.push(failure(`No file ${file} in the workspace.`));
        continue;
      }
      const res = await session.call("runScript", [file]);
      const passed = res.tests.filter((t) => t.passed);
      const failed = res.tests.filter((t) => !t.passed);
      totalPassed += passed.length;
      totalFailed += failed.length;
      const lines: string[] = [
        `${failed.length === 0 && !res.error ? ansiStyle.green("PASS") : ansiStyle.red("FAIL")} ${ansiStyle.bold(file)} ${ansiStyle.dim(`(${String(passed.length)}/${String(res.tests.length)} tests)`)}`,
      ];
      for (const t of passed) lines.push(`  ${ansiStyle.green("✓")} ${t.name}`);
      for (const t of failed) lines.push(`  ${ansiStyle.red("✗")} ${t.name}${t.message ? `: ${t.message}` : ""}`);
      if (res.error) lines.push(`  ${ansiStyle.red(res.error)}`);
      out.push({ kind: failed.length > 0 || res.error ? "error" : "info", text: lines.join("\n") });
    }
    if (files.length > 1) {
      out.push({
        kind: totalFailed > 0 ? "error" : "info",
        text: `${String(totalPassed)} passed, ${String(totalFailed)} failed in ${String(files.length)} files.`,
      });
    }
    return out;
  }

  /** The REPL's own commands; `:help` and `:clear` are the REPL's. */
  const replCommands: readonly ReplCommand[] = [
    {
      name: ":doc",
      usage: ":doc <builtin>",
      summary: "Show a builtin's documentation",
      doc: "The signature, description and examples of a Pact builtin or REPL function: :doc with-read",
      args: builtinSuggestions,
      run: (name, signal) =>
        inSession(signal, async () => {
          if (name === "") return [failure("Name a builtin: :doc with-read")];
          const doc = await session.call("builtinDoc", [name]);
          if (doc) return [info(plainDoc(doc))];
          const like = builtinPages()
            .map(([one]) => one)
            .filter((one) => one.includes(name.toLowerCase()))
            .slice(0, 8);
          return [
            failure(
              like.length > 0
                ? `No builtin ${name}. Did you mean ${like.join(", ")}?`
                : `No builtin ${name}. :builtins <filter> lists them.`,
            ),
          ];
        }),
    },
    {
      name: ":builtins",
      usage: ":builtins [filter]",
      summary: "List the builtins, or those holding the filter",
      run: (filter) => {
        const names = builtinPages()
          .map(([name]) => name)
          .filter((name) => filter === "" || name.includes(filter.toLowerCase()))
          .toSorted();
        if (names.length === 0) return info(`No builtin holds "${filter}".`);
        const width = Math.min(26, Math.max(...names.map((name) => name.length)) + 2);
        const rows = [
          `${ansiStyle.bold("Builtins")} ${ansiStyle.dim(`(${String(names.length)}${filter ? ` holding "${filter}"` : ""})`)}`,
        ];
        for (let at = 0; at < names.length; at += 4) {
          rows.push(`  ${names.slice(at, at + 4).map((name) => name.padEnd(width)).join("").trimEnd()}`);
        }
        return info(rows.join("\n"));
      },
    },
    {
      name: ":load",
      usage: ":load [file]",
      summary: "Run a .repl or .pact file of the workspace in this session",
      doc: "Without a file, the workspace's entry script.",
      args: () => scriptSuggestions(false),
      run: (file, signal) =>
        inSession(signal, async () => {
          const requested = file || entry();
          if (!requested) return [failure("Name a file: :load token.repl")];
          if (!fs.exists(requested)) return [failure(`No file ${requested} in the workspace.`)];
          await session.call("setFiles", [filesOf(fs)]);
          const res = await session.call("runScript", [requested]);
          const failed = res.tests.filter((t) => !t.passed);
          const passed = res.tests.filter((t) => t.passed);
          const lines: ReplOutput[] = [
            ...outputsOf(res).map((o): ReplOutput => (o.kind === "info" ? { ...o, kind: "result" } : o)),
            ...failed.map((t) => failure(`FAIL ${t.name}: ${t.message ?? ""}`)),
          ];
          if (!res.error) {
            lines.push(
              info(
                res.tests.length > 0
                  ? `Loaded ${requested} (${String(passed.length)}/${String(res.tests.length)} tests passed)`
                  : `Loaded ${requested}`,
              ),
            );
          }
          return lines;
        }),
    },
    {
      name: ":test",
      usage: ":test [file]",
      summary: "Run .repl test scripts and sum up their tests",
      doc: "Without a file, every .repl script in the workspace.",
      args: () => scriptSuggestions(true),
      run: (file, signal) =>
        inSession(signal, () =>
          testScripts(file ? [file] : fs.files().filter((path) => path.endsWith(".repl"))),
        ),
    },
    {
      name: ":modules",
      summary: "List the modules on the chosen chain",
      run: (_, signal) =>
        inSession(signal, async () => {
          const res = await listModulesOn(chain());
          if ("error" in res) return [failure(res.error)];
          setReplModules(res.modules);
          if (res.modules.length === 0) return [info(`No modules on chain ${String(chain())}.`)];
          return [
            info(
              [
                `${ansiStyle.bold(`Modules on chain ${String(chain())}`)} ${ansiStyle.dim(`(${String(res.modules.length)})`)}`,
                ...res.modules.map((name) => `  ${ansiStyle.green(name)}`),
              ].join("\n"),
            ),
          ];
        }),
    },
    {
      name: ":describe",
      usage: ":describe <module>",
      summary: "Show a module's definitions",
      args: moduleSuggestions,
      run: (name, signal) =>
        inSession(signal, async () => {
          if (name === "") return [failure("Name a module: :describe coin")];
          const surf = await surfaceOf(chain(), name);
          if (!surf) return [failure(`No module ${name} on chain ${String(chain())}. :modules lists them.`)];
          const out = [
            `${ansiStyle.bold(surf.name)} ${ansiStyle.dim(`${surf.interface ? "interface" : "module"}, ${String(surf.defs.length)} definitions`)}`,
          ];
          if (surf.docs) out.push(`  ${surf.docs.split("\n")[0] ?? ""}`);
          for (const def of surf.defs) out.push(`  ${ansiStyle.yellow(def.kind.padEnd(10))} ${def.head}`);
          return [info(out.join("\n"))];
        }),
    },
    {
      name: ":accounts",
      summary: "List the development accounts, the signer marked",
      run: () => {
        const list = signers();
        const current = account();
        if (list.length === 0) return info("No development accounts on this network.");
        return info(
          [
            ansiStyle.bold("Accounts"),
            ...list.map((a) => {
              const mark = a.name === current ? ansiStyle.green("●") : ansiStyle.dim("○");
              return `  ${mark} ${ansiStyle.bold(a.name.padEnd(12))} ${ansiStyle.dim(a.account)}`;
            }),
          ].join("\n"),
        );
      },
    },
    {
      name: ":keygen",
      summary: "Make an Ed25519 key pair and its k: account",
      run: (_, signal) =>
        inSession(signal, async () => {
          const pair = await session.call("keygen", []);
          if ("error" in pair) return [failure(pair.error)];
          return [
            info(
              [
                `${ansiStyle.dim("account")} ${ansiStyle.green(`k:${pair.public}`)}`,
                `${ansiStyle.dim("public ")} ${pair.public}`,
                `${ansiStyle.dim("secret ")} ${ansiStyle.yellow(pair.secret)}`,
              ].join("\n"),
            ),
          ];
        }),
    },
    {
      name: ":format",
      usage: ":format <code>",
      summary: "Format Pact code as the formatter writes it",
      run: (code, signal) =>
        inSession(signal, async () => {
          if (code === "") return [failure("Give code to format: :format (+ 1 2)")];
          const formatted = await session.call("format", [code, true, 80]);
          if ("error" in formatted) return [failure(formatted.error)];
          return [{ kind: "result", text: formatted.text.trim() }];
        }),
    },
    {
      name: ":plan",
      usage: ":plan [network]",
      summary: "Show what a deploy would do, step by step",
      doc: "Without a network, the one chosen in Deploy and run.",
      run: (named, signal) =>
        inSession(signal, async () => {
          const netName = named || deployNetwork() || "local";
          await session.call("setFiles", [filesOf(fs)]);
          const rt = remoteTargetOf(untrack(target));
          const rep =
            rt !== undefined
              ? await remoteDeploy(session, activeWallet(), netName, rt, playground.project().name, true, () => {})
              : await session.call("plan", [netName]);
          if ("error" in rep) return [failure(rep.error)];
          if (rep.outcomes.length === 0) return [info(`Nothing to deploy to ${netName}.`)];
          return [
            info(
              [
                `${ansiStyle.bold(`Deploy plan for ${netName}`)} ${ansiStyle.dim(`(${String(rep.outcomes.length)} steps)`)}`,
                ...rep.outcomes.map((o) => {
                  const tone = o.status === "failed" || o.status === "refused" ? ansiStyle.red : ansiStyle.green;
                  return `  chain ${String(o.chain)} ${tone(o.status.padEnd(9))} ${o.step}${o.detail ? ` ${ansiStyle.dim(o.detail)}` : ""}`;
                }),
              ].join("\n"),
            ),
          ];
        }),
    },
    {
      name: ":env",
      summary: "Show the network, chain, signer and files",
      run: () => {
        const curTarget = target();
        const ext = activeExternalSession();
        const rows: [string, string][] = [
          ["network", targetText()],
          ...(curTarget.kind === "custom" ? ([["node", curTarget.url]] as [string, string][]) : []),
          ...(curTarget.kind === "custom" && curTarget.indexer
            ? ([["indexer", curTarget.indexer.graphqlUrl]] as [string, string][])
            : []),
          ["chain", String(chain())],
          ["wallet", ext ? `${ext.name} (${ext.networkId})` : "Dev Wallet"],
          ["signer", account() ?? "none"],
          ["modules", `${String(replModules().length)} on chain ${String(chain())}`],
          ["files", fs.files().join(", ") || "none"],
        ];
        return info(rows.map(([name, value]) => `${ansiStyle.dim(name.padEnd(8))} ${value}`).join("\n"));
      },
    },
    {
      name: ":reset",
      summary: "Start the REPL session over",
      run: (_, signal) =>
        inSession(signal, async () => {
          await session.call("reset", []);
          return [info("The REPL session started over.")];
        }),
    },
  ];

  /** What the REPL's input runs: an expression, on the chosen network. */
  function evaluate(code: string, signal: AbortSignal): Promise<ReplOutput[]> {
    const trimmed = code.trim();
    return inSession(signal, async (): Promise<ReplOutput[]> => {
      const rt = remoteTargetOf(untrack(target));
      const isReplOnlyForm = /^\(\s*(?:begin-tx|commit-tx|rollback-tx|env-[a-z-]+|expect(?:-[a-z-]+)?|load|typecheck|verify|test-capability|continue-pact|bench|print)\b/.test(
        trimmed,
      );
      if (rt !== undefined && !isReplOnlyForm) {
        const at = untrack(chain);
        const res = await remoteRead(rt, at, code);
        if (typeof res.error === "string") {
          return [{ kind: "error", text: res.error }];
        }
        const inner = (res as Record<string, unknown>).result as
          | { status?: string; data?: unknown; error?: { message?: string } }
          | undefined;
        const gas = typeof (res as Record<string, unknown>).gas === "number"
          ? ((res as Record<string, unknown>).gas as number)
          : null;
        if (inner?.status === "success") {
          const formatPactVal = (v: unknown): string => {
            if (typeof v === "bigint") return v.toString();
            if (typeof v === "string") return JSON.stringify(v);
            if (v !== null && typeof v === "object" && !Array.isArray(v)) {
              const rec = v as Record<string, unknown>;
              const keys = Object.keys(rec);
              if (keys.length === 1 && keys[0] === "decimal" && typeof rec.decimal === "string") {
                return rec.decimal;
              }
              if (keys.length === 1 && keys[0] === "int" && (typeof rec.int === "string" || typeof rec.int === "number" || typeof rec.int === "bigint")) {
                return String(rec.int);
              }
            }
            return JSON.stringify(
              v,
              (_k, val: unknown) => (typeof val === "bigint" ? val.toString() : val),
              2,
            );
          };
          const rendered = formatPactVal(inner.data);
          const meta = gas !== null ? ansiStyle.dim(`  [${rt.id} ch ${String(at)} · ${String(gas)} gas]`) : "";
          return [{ kind: "result", text: `${rendered}${meta}` }];
        }
        const errMsg = inner?.error?.message ?? JSON.stringify(res);
        return [{ kind: "error", text: errMsg }];
      }

      await session.call("setFiles", [filesOf(fs)]);
      const result = await session.call("eval", [code]);
      const failed = result.tests.filter((t) => !t.passed);
      return [
        ...outputsOf(result).map((o): ReplOutput =>
          o.kind === "info" ? { ...o, kind: "result" } : o,
        ),
        ...failed.map((t): ReplOutput => ({
          kind: "error",
          text: `FAIL ${t.name}: ${t.message ?? ""}`,
        })),
      ];
    });
  }

  const languageCompletions = languageCompletion(client, { uri: CONSOLE_URI, languageId: "pact" });

  /**
   * The language server's suggestions, and a deployed module's members after
   * its name and a dot, which the server knows only for the workspace's own.
   */
  async function consoleCompletion(
    text: string,
    caret: number,
    explicit: boolean,
  ): Promise<ReplCompletion | undefined> {
    const answer = await languageCompletions(text, caret, explicit);
    const member = /([A-Za-z_][\w.-]*)\.([\w-]*)$/.exec(text.slice(0, caret));
    if (member === null || (answer !== undefined && answer.items.length > 0)) return answer;
    const surf = await surfaceOf(chain(), member[1] ?? "");
    if (surf === undefined) return answer;
    return {
      from: caret - (member[2] ?? "").length,
      items: surf.defs.map((def) => ({
        label: def.name,
        kind: def.kind === "defcap" ? "constant" : def.kind === "defschema" || def.kind === "deftable" ? "type" : "function",
        detail: def.kind,
        doc: def.docs ? `${def.head}\n\n${def.docs}` : def.head,
      })),
      signature: answer?.signature,
    };
  }

  let replModReq = 0;
  createEffect(
    () => [chain(), networkVersion(), deployVersion()] as const,
    ([at]) => {
      const reqId = ++replModReq;
      void listModulesOn(at)
        .then((res) => {
          if (reqId !== replModReq) return;
          if ("modules" in res) setReplModules(res.modules);
        })
        .catch(() => {});
    },
  );

  /**
   * The account to sign with: `current` while it exists on a chain, else
   * the first that does, a named one (alice) before the genesis senders. An
   * account that is only a key has nothing to pay gas with, so it is
   * chosen only when no account exists at all.
   */
  async function signerOnChain(
    current: string | undefined,
    names: ReadonlySet<string>,
    accounts: readonly { readonly name: string; readonly account: string }[],
    own: readonly { readonly name: string; readonly account: string }[],
  ): Promise<string | undefined> {
    const named = accounts.filter((a) => !a.name.startsWith("sender"));
    const senders = accounts.filter((a) => a.name.startsWith("sender"));
    const kept =
      current === undefined || !names.has(current) ? [] : [...accounts, ...own].filter((a) => a.name === current);
    const order = [...kept, ...named, ...senders];
    const found = await balancesOf(order.map((a) => a.account)).catch(() => new Map<string, (string | null)[]>());
    const exists = order.find((a) => (found.get(a.account) ?? []).some((value) => value !== null));
    return exists?.name ?? kept[0]?.name ?? named[0]?.name ?? accounts[0]?.name;
  }

  async function refreshNetwork(): Promise<void> {
    await session.call("setFiles", [filesOf(fs)]);
    const next = await session.call("devAccounts", []);
    setNetwork(next);
    try {
      if ("accounts" in next) await wallet.holdDevAccounts(next.accounts);
    } finally {
      walletHeld();
    }
    setSetup(await session.call("deploySetup", []));
    if ("accounts" in next) {
      const names = new Set([
        ...next.accounts.map((a) => a.name),
        ...wallet.held.map((k) => k.name),
      ]);
      const own = wallet.held
        .filter((k) => !next.accounts.some((a) => a.name === k.name))
        .map((k) => ({ name: k.name, account: k.account }));
      // A signer the playground picked is picked again, so the named
      // account a deploy plan funds takes over from a genesis sender.
      const picked = await signerOnChain(untrack(chosenSigner) ? untrack(account) : undefined, names, next.accounts, own);
      if (picked !== account()) {
        // The chosen signer is gone from the chain; the next one is the playground's pick.
        setChosenSigner(false);
        setAccount(picked);
      }
      if (!next.chains.includes(chain())) setChain(next.chains[0] ?? 0);
    }
  }

  /** Resolves the currently selected deploy network entry from `setup()`. */
  function selectedDeployNetwork() {
    const s = setup();
    if (s === undefined || !("networks" in s)) return undefined;
    const chosen = deployNetwork();
    if (chosen === "") return s.networks.find((n) => n.kind === "local") ?? s.networks[0];
    return s.networks.find((n) => n.name === chosen);
  }

  function activeProjectName(): string {
    const dev = network();
    return dev !== undefined && "project" in dev ? (dev.project ?? "") : "";
  }

  function currentDeployTarget() {
    return resolveDeployTarget(target(), selectedDeployNetwork(), deployNetwork(), publicNetworks());
  }

  async function clearActiveJournal(): Promise<void> {
    const resolved = currentDeployTarget();
    if (resolved.kind !== "remote") return;
    const yes = await confirm({
      title: "Clear deploy journal?",
      description: `Removes the saved remote deploy journal for ${resolved.target.id}. Future deploys will re-probe the chain from scratch.`,
      confirmLabel: "Clear journal",
      cancelLabel: "Cancel",
      tone: "danger",
    });
    if (!yes) return;
    try {
      await clearRemoteJournal(resolved.target, activeProjectName());
      setReport(undefined);
      toast.success(`Cleared deploy journal for ${resolved.target.id}`);
    } catch (error) {
      toast.error("Could not clear deploy journal", {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  }

  /**
   * Deploys the workspace's project to the chosen local or remote network.
   * Local deploys run in the session worker; remote deploys run the sans-I/O
   * Rust engine with IndexedDB journal persistence and browser wallet signing.
   */
  function deploy(): void {
    if (!fs.exists("pact.toml")) {
      void offerProject();
      return;
    }
    playground.layout()?.showView("deploy");
    setDeploying(true);
    void (async () => {
      try {
        await session.call("setFiles", [filesOf(fs)]);
        const resolved = currentDeployTarget();
        let next: DeployReport;
        if (resolved.kind === "remote") {
          const pName = activeProjectName();
          const planned = await remoteDeploy(
            session,
            activeWallet(),
            resolved.networkName,
            resolved.target,
            pName,
            true,
            () => {},
          );
          setReport(planned);
          if ("error" in planned) {
            playground.log("deploy", "error", planned.error);
            return;
          }
          next = await remoteDeploy(
            session,
            activeWallet(),
            resolved.networkName,
            resolved.target,
            pName,
            false,
            land,
          );
        } else {
          // The plan first, so every step has its row before any lands.
          const planned = await session.call("plan", [resolved.networkName]);
          setReport(planned);
          if ("error" in planned) {
            playground.log("deploy", "error", planned.error);
            return;
          }
          next = await deployWith(session, devSigner, resolved.networkName, land);
        }
        setReport(next);
        void collectDeployed(next);
        if ("outcomes" in next) {
          for (const o of next.outcomes) {
            const sent = fromDeploy(o);
            if (sent !== undefined) record(sent);
            const level =
              o.status === "failed"
                ? "error"
                : o.status === "refused"
                  ? "warn"
                  : "info";
            playground.log(
              "deploy",
              level,
              `${o.step}, chain ${String(o.chain)}: ${outcomeLook(o).label}. ${o.detail}`,
            );
          }
        } else {
          playground.log("deploy", "error", next.error);
        }
        clearRemoteCache();
        surfaces.clear();
        setNetworkVersion(networkVersion() + 1);
        setLedger(ledger() + 1);
        if (resolved.kind === "local") {
          scheduleSaveChainState(true);
        }
        await syncCodegen();
        setDeployVersion((n) => n + 1);
        await refreshNetwork();
      } catch (error) {
        const why =
          error instanceof SessionStopped ? error.message : String(error);
        const text = `Stopped: ${why}.`;
        setReport({ error: text });
        playground.log("deploy", "error", text);
      } finally {
        setDeploying(false);
      }
    })();
  }

  /** A step's progress on a chain, written into its row as it lands. */
  function land(progress: StepProgress): void {
    setReport((current) => {
      if (current === undefined || !("outcomes" in current)) return current;
      const outcomes = [...current.outcomes];
      const i = outcomes.findIndex(
        (o) => o.step === progress.step && o.chain === progress.chain,
      );
      const before = outcomes[i];
      const next: DeployOutcome = {
        step: progress.step,
        chain: progress.chain,
        status: progress.status,
        action: before?.action ?? "",
        detail: progress.detail ?? before?.detail ?? "",
        gas: before?.gas ?? null,
        "request-key":
          progress["request-key"] ?? before?.["request-key"] ?? null,
      };
      if (i === -1) outcomes.push(next);
      else outcomes[i] = next;
      return { ...current, outcomes };
    });
  }

  /** The modules the report's file steps hold, read from the workspace's files. */
  async function collectDeployed(next: DeployReport): Promise<void> {
    if (!("outcomes" in next)) return;
    const files = new Set(
      next.outcomes
        .filter((o) => o.status === "done" || o.status === "skipped")
        .map((o) => o.step)
        .filter((step) => fs.exists(step) && isPact(step)),
    );
    const names: string[] = [];
    for (const path of files) {
      for (const m of await session.call("outline", [fs.read(path) ?? ""]))
        names.push(m.name);
    }
    setDeployed(names);
  }

  /** Without a pact.toml there is nothing to deploy: offer `pact new`'s files. */
  async function offerProject(): Promise<void> {
    let made: string | undefined;
    const answer = await confirm({
      title: "Create a project?",
      description:
        "Deploy reads pact.toml, which this workspace does not have. The files pact new writes add one, with a module and its test.",
      confirmLabel: "Create",
      field: { kind: "text", label: "Project name", defaultValue: "app" },
      action: async (name) => {
        const files = await session.call("scaffold", [name.trim()]);
        if ("error" in files) throw new Error(files.error);
        for (const file of files)
          if (!fs.exists(file.path)) fs.write(file.path, file.contents);
        made = files.find((file) => file.path.endsWith(".pact"))?.path;
      },
    });
    if (answer === null) return;
    if (made !== undefined) playground.show(made);
    deploy();
  }

  /** Profiles gas on the active `.repl` script via `pact/gasReport` and annotates lines inline. */
  function profileGas(): void {
    const path = entry();
    if (path === undefined) {
      toast("Nothing to profile", { description: "Open or add a .repl script first." });
      return;
    }
    playground.show(path);
    void analysis
      .measureGas(path)
      .then((res) => {
        setGasAnnotations((prev) => new Map(prev).set(path, gasNotes(res)));
        const summary = res.error
          ? `Gas report (${path}): ${res.error}`
          : `Gas report (${path}): ${res.totalGas.toLocaleString("en-US")} gas across ${String(res.forms.length)} forms (${String(res.passed)} passed, ${String(res.failed)} failed)`;
        playground.log("gas", res.ok ? "info" : "warn", summary);
        toast(summary);
      })
      .catch((err: unknown) => {
        const msg = err instanceof Error ? err.message : String(err);
        playground.log("gas", "error", msg);
        toast("Gas report failed", { description: msg });
      });
  }

  function showServerStatus(): void {
    void client
      .request<{
        version: string;
        files: number;
        openFiles: number;
        cachedAnalyses: number;
        analysisRuns: number;
      }>("pact/serverStatus", {})
      .then((info) => {
        const summary = `Pact LSP ${info.version}: ${String(info.files)} files (${String(info.openFiles)} open), ${String(info.cachedAnalyses)} cached analyses (${String(info.analysisRuns)} runs)`;
        playground.log("language server", "info", summary);
        toast(summary);
      })
      .catch(() => {});
  }

  /** The deploy's own failure, as the planner places it, beside the language server's. */
  const deployProblem = createMemo<Problem[]>(() => {
    const current = report();
    if (current === undefined || !("error" in current)) return [];
    const at = located(current.error, new Set(fs.files()));
    return [
      {
        id: "deploy",
        severity: "error",
        message: at?.message ?? current.error,
        source: "deploy",
        location:
          at === undefined
            ? { uri: uriOf("pact.toml"), line: 1 }
            : { uri: uriOf(at.path), line: at.line, column: at.column },
      },
    ];
  });

  const activePactFile = createMemo<string | undefined>(() => {
    void revision();
    const current = docs.active();
    if (
      current !== undefined &&
      current.endsWith(".pact") &&
      !chainDocs().has(current) &&
      !pages().has(current)
    ) {
      return current;
    }
    return fs.files().find((path) => path.endsWith(".pact"));
  });

  const activePactSource = createMemo<string>(() => {
    void revision();
    const path = activePactFile();
    return path === undefined ? "" : (fs.read(path) ?? "");
  });

  const analysis = pactAnalysis({
    client,
    zk: zkClient,
    target: compileTarget,
    file: activePactFile,
    source: activePactSource,
    script: entry,
    problems: playground.problems,
    outline: (text) => session.call("outline", [text]),
    read: (path) => fs.read(path),
  });

  const accounts = () => {
    const current = network();
    return current !== undefined && "accounts" in current
      ? current.accounts
      : [];
  };
  /** Where the network comes from, for the status bar's words to a screen reader. */
  const networkSource = () => {
    const current = network();
    return current !== undefined &&
      "project" in current &&
      current.project !== null
      ? `the local network of ${current.project}`
      : "the playground's own network";
  };
  const remoteTargetOf = (t: Target): RemoteTarget | undefined => {
    if (t.kind === "local") return undefined;
    if (t.kind === "public") {
      return { id: t.id, chains: Array.from({ length: t.count }, (_, i) => i) };
    }
    return { id: t.id, url: t.url, chains: t.chains };
  };

  const chains = () => {
    const t = target();
    if (t.kind === "public") return Array.from({ length: t.count }, (_, i) => i);
    if (t.kind === "custom") return [...t.chains];
    const current = network();
    return current !== undefined && "chains" in current ? current.chains : [];
  };

  function walletNetworkOf(t: Target, ch: number) {
    if (t.kind === "local") {
      return {
        networkId: "development",
        networkName: "development",
        urls: [EFFECTIVE_PREVIEW_ORIGIN],
        chainId: ch,
      };
    }
    if (t.kind === "public") {
      const pub = publicNetworks().find((n) => n.id === t.id);
      return {
        networkId: t.id,
        networkName: pub?.signable || t.id.includes("test") ? `Testnet (${t.id})` : `Mainnet (${t.id})`,
        urls: [],
        chainId: ch,
      };
    }
    return {
      networkId: t.id || "development",
      networkName: shortTargetName(t),
      urls: [t.url],
      chainId: ch,
    };
  }

  function selectChain(nextChain: number): void {
    setChain(nextChain);
    for (const p of walletProviders) p.setNetwork(walletNetworkOf(target(), nextChain));
  }

  function selectAccount(nextAccount: string): void {
    setChosenSigner(true);
    setAccount(nextAccount);
    for (const p of walletProviders) p.setActiveAccount(nextAccount);
  }

  const activeNetworkId = (): string => {
    const t = target();
    return t.kind === "local" ? "development" : t.id;
  };

  const activeExternalSession = (): ExternalWalletSession | null => {
    const ext = externalWallet();
    if (ext === null) return null;
    return ext.networkId === activeNetworkId() ? ext : null;
  };

  const activeWallet = (): Wallet => activeExternalSession()?.wallet ?? devSigner;

  async function connectExternal(id: ExternalWalletId): Promise<void> {
    const netId = activeNetworkId();
    const prev = untrack(externalWallet);
    if (prev !== null) {
      await prev.wallet.disconnect().catch(() => {});
    }
    const ext = await connectExternalWallet(id, netId);
    setExternalWallet(ext);
    syncSignerKeys(untrack(walletKeys), ext);
    const firstAcc = ext.accounts[0];
    if (firstAcc !== undefined) {
      selectAccount(firstAcc.label ?? firstAcc.accountName);
    }
    setLedger((n) => n + 1);
    toast.success(`Connected ${ext.name} on ${netId}`);
  }

  async function disconnectExternal(): Promise<void> {
    const prev = untrack(externalWallet);
    if (prev !== null) {
      await prev.wallet.disconnect().catch(() => {});
    }
    setExternalWallet(null);
    syncSignerKeys(untrack(walletKeys), null);
    setLedger((n) => n + 1);
    toast("Disconnected external wallet");
  }

  function selectTarget(next: Target, opts?: { syncDeploy?: boolean }): void {
    const before = untrack(target);
    setTarget(next);
    if (
      next.kind === "local" &&
      (before.kind !== "local" || (before.postQuantum === true) !== (next.postQuantum === true))
    ) {
      void switchPostQuantum(next.postQuantum === true);
    }
    if (next.kind === "custom") {
      rememberCustomNode(next);
    }
    clearRemoteCache();
    surfaces.clear();
    const nextNetId = next.kind === "local" ? "development" : next.id;
    // Clear external wallet session if it belonged to a different network.
    const prevExt = untrack(externalWallet);
    if (prevExt !== null && prevExt.networkId !== nextNetId) {
      void prevExt.wallet.disconnect().catch(() => {});
      setExternalWallet(null);
      syncSignerKeys(untrack(walletKeys), null);
    }
    if (next.kind !== "custom" || next.indexer === undefined) {
      setIndexedTxs([]);
    }
    // Clear previous network's deploy report, deployed modules, and REPL module list.
    setReport(undefined);
    setDeployed([]);
    setReplModules([]);
    docs.close([...chainDocs().keys(), ...pages().keys()]);
    for (const uri of served) {
      client.notify("textDocument/didClose", { textDocument: { uri } });
    }
    served.clear();
    const nextChains =
      next.kind === "public"
        ? Array.from({ length: next.count }, (_, i) => i)
        : next.kind === "custom"
          ? [...next.chains]
          : (() => {
              const current = network();
              return current !== undefined && "chains" in current ? current.chains : [0];
            })();
    const nextChain = nextChains.includes(chain()) ? chain() : (nextChains[0] ?? 0);
    if (nextChain !== chain()) setChain(nextChain);
    if (opts?.syncDeploy !== false) {
      const s = setup();
      if (s !== undefined && "networks" in s) {
        if (next.kind === "local") {
          const localNet = s.networks.find((n) => n.kind === "local");
          if (localNet) setDeployNetwork(localNet.name);
        } else {
          const matched = s.networks.find(
            (n) =>
              n.kind === "remote" &&
              (n.networkId === next.id || n.name === next.id),
          );
          if (matched) setDeployNetwork(matched.name);
        }
      }
    }
    setNetworkVersion(networkVersion() + 1);
    setLedger(ledger() + 1);
    for (const p of walletProviders) p.setNetwork(walletNetworkOf(next, nextChain));
  }

  function selectDeployNetwork(name: string): void {
    setDeployNetwork(name);
    const s = setup();
    if (s === undefined || !("networks" in s)) return;
    const entryNet = s.networks.find((n) => n.name === name);
    if (!entryNet) return;
    if (entryNet.kind === "local") {
      if (target().kind !== "local") selectTarget({ kind: "local" }, { syncDeploy: false });
      return;
    }
    const pub = publicNetworks().find((p) => p.id === entryNet.networkId);
    if (pub) {
      const cur = target();
      if (cur.kind !== "public" || cur.id !== pub.id) {
        selectTarget({ kind: "public", id: pub.id, count: pub.count }, { syncDeploy: false });
      }
    } else if (entryNet.url) {
      const cur = target();
      if (cur.kind !== "custom" || cur.url !== entryNet.url) {
        selectTarget(
          { kind: "custom", url: entryNet.url, id: entryNet.networkId, chains: entryNet.chains },
          { syncDeploy: false },
        );
      }
    }
  }

  useCommands(() => [
    {
      heading: "File",
      actions: [{ label: "Open module", keys: "mod+alt+o", onSelect: chooseModule }],
    },
    {
      heading: "Run",
      actions: [
        { label: "Run script", keys: "mod+enter", onSelect: run },
        { label: "Profile gas (inline)", keys: "mod+shift+g", onSelect: profileGas },
        { label: "Show coverage", onSelect: () => showCoverage() },
        { label: "Hide coverage", onSelect: () => setCoverageShown(false) },
        {
          label: "Analyse",
          onSelect: () => {
            playground.layout()?.showPanel("analysis");
            void analysis.analyse();
          },
        },
        {
          label: "Clear gas annotations",
          onSelect: () => setGasAnnotations(new Map()),
        },
        { label: "Deploy project", keys: "mod+alt+d", onSelect: deploy },
        { label: "Choose network", onSelect: () => void chooseNetwork() },
        { label: "Choose chain", onSelect: () => void chooseChain() },
        { label: "Choose account", onSelect: () => void chooseAccount() },
        { label: "Preview deploy plan", onSelect: previewPlan },
        { label: "Reset network", onSelect: () => void resetNetwork() },
      ],
    },
    {
      heading: "Editor",
      actions: [{ label: "Language server status", onSelect: showServerStatus }],
    },
  ]);
  function networkChoices(): NetworkChoices {
    return {
      target: target(),
      chains: chains(),
      chain: chain(),
      localChainCount: localChainCount(),
      localSource: networkSource(),
      publicNetworks: publicNetworks(),
      customNodes: customNodes(),
    };
  }

  async function chooseNetwork(): Promise<void> {
    const id = await quickPick({
      title: "Choose network",
      placeholder: "Choose where to read and call",
      value: targetId(target()),
      groups: [
        ...networkGroups(networkChoices()),
        { id: "more", label: "Custom", options: [{ id: "custom-node", label: "A node by its URL…" }] },
      ],
    });
    if (id === "custom-node") void chooseCustom();
    else if (id !== undefined) {
      const next = targetOf(id, networkChoices());
      if (next !== undefined) selectTarget(next);
    }
  }

  async function chooseChain(): Promise<void> {
    const id = await quickPick({
      title: "Choose chain",
      value: `chain:${String(chain())}`,
      groups: [chainGroup(chains(), "list")],
    });
    if (id !== undefined) selectChain(Number(id.slice("chain:".length)));
  }

  async function chooseAccount(): Promise<void> {
    const name = await quickPick({
      title: "Choose account",
      value: account(),
      groups: [
        {
          id: "accounts",
          label: "Accounts",
          options: accounts().map((a) => ({
            id: a.name,
            label: a.name,
            ...(a.account === a.name ? {} : { description: a.account }),
          })),
        },
      ],
    });
    if (name !== undefined) selectAccount(name);
  }
  /** A node of the reader's own, by its service URL. */
  async function chooseCustom(): Promise<void> {
    const url = await confirm({
      title: "A node by its URL",
      description: "Its network id and chains come from the node's /info.",
      confirmLabel: "Use this node",
      field: {
        kind: "text",
        label: "Service URL",
        placeholder: "https://node.example.com",
        defaultValue:
          target().kind === "custom" ? (target() as { url: string }).url : "",
      },
    });
    const given = url?.value.trim() ?? "";
    if (given === "") return;
    try {
      const info = await discoverNode(given);
      selectTarget({
        kind: "custom",
        url: info.url,
        id: info.id,
        chains: info.chains,
        ...(info.indexer !== undefined ? { indexer: info.indexer } : {}),
      });
      const indexerNote = info.indexer
        ? ` · GraphQL indexer${info.indexer.blockHeight !== undefined ? ` (block #${String(info.indexer.blockHeight)})` : ""}`
        : "";
      toast(`Connected to ${info.id}`, {
        description: `${String(info.chains.length)} chains at ${info.url}${indexerNote}`,
      });
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      playground.log("network", "error", why);
      toast("Could not reach node", { description: why });
    }
  }

  /** The target in words, for the status bar. */
  function targetText(): string {
    const t = target();
    if (t.kind === "local")
      return `development · ${String(chains().length)} chains`;
    if (t.kind === "public") return `${t.id} · ${String(t.count)} chains`;
    return `${t.id} · ${t.url.replace(/^https?:\/\//, "")}`;
  }

  function listModulesOn(at: number) {
    const rt = remoteTargetOf(untrack(target));
    return rt === undefined ? session.call("modules", [at]) : remoteModules(rt, at);
  }

  function describeModuleOn(at: number, name: string) {
    const rt = remoteTargetOf(untrack(target));
    return rt === undefined ? session.call("describe", [at, name]) : remoteDescribe(rt, at, name);
  }

  /** Lists the chain's modules in a picker. */
  function chooseModule(): void {
    void (async () => {
      const found = await listModulesOn(chain());
      if ("error" in found) {
        playground.log("network", "error", found.error);
        toast("No modules", { description: found.error });
        return;
      }
      const name = await quickPick({
        title: "Open module",
        placeholder: `Open a module on chain ${String(chain())}`,
        groups: [
          {
            id: "modules",
            label: `Modules on chain ${String(chain())}`,
            options: found.modules.map((one) => ({ id: one, label: one })),
          },
        ],
      });
      if (name !== undefined) openPage(chain(), name);
    })();
  }

  /** Opens `name`'s code on `at` as the chain holds it, at `line` (zero-based) when given. */
  function openSource(at: number, name: string, line?: number): void {
    const id = chainTab(at, name);
    // The client selects the line once the tab's editor is up.
    const reveal = (): void => {
      docs.open(id);
      if (line === undefined) return;
      const at0 = { line: Math.max(0, line), character: 0 };
      client.navigate(chainUri(at, name), { start: at0, end: at0 });
    };
    if (chainDocs().has(id)) {
      reveal();
      return;
    }
    void (async () => {
      const found = await describeModuleOn(at, name);
      if (!("code" in found)) {
        const why =
          "error" in found
            ? found.error
            : `chain ${String(at)} has no module ${name}`;
        playground.log("network", "error", why);
        toast(`Cannot open ${name}`, { description: why });
        return;
      }
      setChainDocs(
        new Map([...chainDocs(), [id, { chain: at, name, code: found.code }]]),
      );
      serveModule(at, name, found.code);
      reveal();
      await serveDependencies(at, name);
    })();
  }

  /** Opens the page of `name` on `at`, at `focus`'s section when one is named. */
  function openPage(at: number, name: string, focus?: string, how?: OpenOptions): void {
    const id = `page:${String(at)}/${name}`;
    const focusAt = (pages().get(id)?.focusAt ?? 0) + 1;
    setPages(new Map([...pages(), [id, { chain: at, name, focus, focusAt }]]));
    docs.open(id, how);
    void serve(at, name);
  }

  function record(t: TransactionData): void {
    const scoped = t.networkId !== undefined ? t : { ...t, networkId: activeNetworkScope(untrack(target)) };
    runs.record(asRun(scoped, (key) => explorerTxUrl(activeExplorerUrl(), key)));
  }

  /**
   * Everyone a call can name as a signer: the development accounts, and the
   * wallet's own keys open now, as `k:` accounts (their secrets stay in the
   * wallet).
   */
  function signers(): DevAccount[] {
    const ext = activeExternalSession();
    const extAccounts: DevAccount[] =
      ext !== null
        ? ext.accounts.map((a) => ({
            name: a.label ?? a.accountName,
            account: a.accountName,
            public: a.publicKeys[0] ?? "",
            secret: "",
            ...(a.keys?.[0] !== undefined ? { scheme: a.keys[0].scheme, keysetKey: a.keys[0].keysetKey } : {}),
          }))
        : [];
    const ownAccounts: DevAccount[] =
      activeNetworkId() === "mainnet01"
        ? []
        : walletKeys().map((k) => ({
            name: k.name,
            account: k.account,
            public: k.public,
            secret: "",
            scheme: k.scheme,
            keysetKey: k.keysetKey,
          }));
    const devList = isDevTarget() ? accounts() : [];
    const seen = new Set<string>();
    const combined: DevAccount[] = [];
    for (const a of [...extAccounts, ...ownAccounts, ...devList]) {
      if (seen.has(a.account)) continue;
      seen.add(a.account);
      combined.push(a);
    }
    return combined;
  }

  /** Each account's coin balance on each chain of the active network, fetched in parallel. */
  async function balancesOf(
    names: readonly string[],
  ): Promise<ReadonlyMap<string, (string | null)[]>> {
    const targetChains = untrack(chains);
    const out = new Map<string, (string | null)[]>(names.map((n) => [n, []]));
    if (names.length === 0 || targetChains.length === 0) return out;
    const code = '(map (lambda (a) (try "" (format "{}" [(coin.get-balance a)]))) (read-msg "accounts"))';
    const data = { accounts: [...names] };
    const perChain = await Promise.all(
      targetChains.map(async (at) => {
        try {
          const read = await readOn(at, code, data);
          return "result" in read &&
            (read.result as { status?: string }).status === "success"
            ? ((read.result as { data?: string[] }).data ?? [])
            : [];
        } catch {
          return [];
        }
      }),
    );
    for (const values of perChain) {
      names.forEach((n, i) =>
        out
          .get(n)
          ?.push(
            values[i] === "" || values[i] === undefined
              ? null
              : (values[i] ?? null),
          ),
      );
    }
    return out;
  }



  /** A call of a module's function, recorded in the Transactions panel. */
  async function callOn(
    request: CallRequest,
  ): Promise<{ answer: CallAnswer; recorded: TransactionData }> {
    const rt = remoteTargetOf(untrack(target));
    const answer =
      rt !== undefined
        ? await remoteCall(session, activeWallet(), rt, request)
        : request.mode === "send"
          ? await sendCall(session, devSigner, request)
          : await session.call("call", [request]);
    const recorded = fromCall(request, answer);
    record(recorded);
    if (request.mode === "send") {
      setLedger(untrack(ledger) + 1);
      if (rt === undefined) scheduleSaveChainState();
    }
    return { answer, recorded };
  }

  /** Funds any account from the active network's faucet (in-browser devnet, custom devnet, or testnet06). */
  async function fundAny(req: WalletFundRequest): Promise<FundOutcome> {
    const rt = remoteTargetOf(untrack(target));
    if (rt !== undefined) {
      const dev = untrack(network);
      const operator = isDevTarget() && dev !== undefined && "accounts" in dev ? signWithHeld(dev.accounts) : undefined;
      const out = await remoteFund(rt, req.account, req.keys, req.chain, req.amount, "keys-all", operator);
      record({
        id: `faucet-${String(Date.now())}-${String(req.chain)}`,
        time: Date.now(),
        chain: req.chain,
        kind: "send",
        request: null,
        code: `faucet.fund ${req.account} ${req.amount}`,
        sent: null,
        data: null,
        requestKey: out.reqKey,
        ok: true,
        gas: out.gas,
        blockHeight: null,
        value: `Funded ${req.amount} KDA`,
        inspected: null,
        error: null,
        events: [],
      });
      setLedger(untrack(ledger) + 1);
      return out;
    }
    // Without a key, a k: or q: account is guarded by its own.
    const pubKey = req.keys[0] ?? "";
    const answer = await session.call("fund", [req.chain, req.account, pubKey, req.amount]);
    setLedger(untrack(ledger) + 1);
    if ("error" in answer) throw new Error(answer.error);
    if (answer.shown.error !== null) throw new Error(answer.shown.error);
    record({
      id: `faucet-${String(Date.now())}-${String(req.chain)}`,
      time: Date.now(),
      chain: req.chain,
      kind: "send",
      request: null,
      code: `faucet.fund ${req.account} ${req.amount}`,
      sent: null,
      data: null,
      requestKey: answer.shown.requestKey,
      ok: true,
      gas: answer.shown.gas,
      blockHeight: answer.shown.blockHeight,
      value: answer.shown.value,
      inspected: answer.shown.inspected,
      error: null,
      events: answer.shown.events,
    });
    scheduleSaveChainState();
    return { reqKey: answer.shown.requestKey, gas: answer.shown.gas };
  }

  function showTransaction(id: string): void {
    setTransaction(id);
    playground.layout()?.showPanel("transactions");
  }

  /** Opens a recorded call's function with its form filled as it was. */
  function rerun(t: Transaction): void {
    const request = t.request;
    if (request === null) return;
    const id = `page:${String(request.chain)}/${request.module}`;
    const page = pages().get(id);
    setPages(
      new Map([
        ...pages(),
        [
          id,
          {
            chain: request.chain,
            name: request.module,
            focus: page?.focus,
            focusAt: page?.focusAt ?? 0,
            rerun: { request, at: Date.now() },
          },
        ],
      ]),
    );
    docs.open(id);
    void serve(request.chain, request.module);
  }

  /** Registers `name`'s code on `at` with the language server once, with what it depends on. */
  async function serve(at: number, name: string): Promise<void> {
    if (served.has(chainUri(at, name))) return;
    const found = await describeModuleOn(at, name);
    if (!("code" in found)) return;
    serveModule(at, name, found.code);
    await serveDependencies(at, name);
  }

  /** A module's surface on `at`, read once per network change. */
  async function surfaceOf(
    at: number,
    name: string,
  ): Promise<Described | undefined> {
    const key = `${String(untrack(networkVersion))}/${String(at)}/${name}`;
    const held = surfaces.get(key);
    if (held !== undefined) return held;
    const rt = remoteTargetOf(untrack(target));
    const found =
      rt === undefined
        ? await session.call("surface", [at, name])
        : await remoteSurface(session, rt, at, name);
    if ("error" in found) return undefined;
    surfaces.set(key, found);
    return found;
  }

  async function moduleCode(
    at: number,
    name: string,
  ): Promise<{ hash: string; code: string } | undefined> {
    const found = await describeModuleOn(at, name);
    return "code" in found ? found : undefined;
  }

  /** A read through `/local` on `at`, as the page composes it. */
  function readOn(
    at: number,
    code: string,
    data?: Readonly<Record<string, wasmRuntime.PactValue>>,
  ): Promise<ChainResult> {
    const rt = remoteTargetOf(untrack(target));
    if (rt !== undefined) return remoteRead(rt, at, code, data);
    const request = JSON.stringify({
      code,
      ...(data !== undefined ? { data } : {}),
      publicMeta: { chainId: String(at), gasLimit: 150_000 },
    });
    return session.call("local", [request, false]);
  }

  /** The workspace file whose outline defines `name`. */
  async function workspaceCopy(
    name: string,
  ): Promise<WorkspaceCopy | undefined> {
    for (const path of fs.files().filter((p) => p.endsWith(".pact"))) {
      const text = fs.read(path) ?? "";
      const modules = await session.call("outline", [text]);
      if (modules.some((m) => m.name === name)) return { path, text };
    }
    return undefined;
  }

  async function plannedFor(
    path: string,
    at: number,
  ): Promise<DeployOutcome | undefined> {
    if (!fs.exists("pact.toml")) return undefined;
    await session.call("setFiles", [filesOf(fs)]);
    const report = await session.call("plan", [deployNetwork()]);
    if ("error" in report) return undefined;
    return report.outcomes.find((o) => o.step === path && o.chain === at);
  }

  /**
   * Registers a deployed module's code with the language server: read-only,
   * and read in the namespace the chain installed it in.
   */
  function serveModule(at: number, name: string, code: string): void {
    const uri = chainUri(at, name);
    served.add(uri);
    const cut = name.lastIndexOf(".");
    client.notify("pact/openModule", {
      textDocument: { uri, languageId: "pact", version: 1, text: code },
      namespace: cut === -1 ? null : name.slice(0, cut),
    });
  }

  /** Hands the language server the modules `name` implements and uses, as the chain holds them. */
  async function serveDependencies(at: number, name: string): Promise<void> {
    const surface = await surfaceOf(at, name);
    if (surface === undefined) return;
    for (const dep of [...surface.implements, ...surface.uses]) {
      if (served.has(chainUri(at, dep))) continue;
      const found = await describeModuleOn(at, dep);
      if (!("code" in found)) continue;
      serveModule(at, dep, found.code);
      await serveDependencies(at, dep);
    }
  }

  /**
   * Turns the in-browser network's post-quantum fork on or off: the network
   * starts again from genesis with it, its saved chain state dropped.
   */
  async function switchPostQuantum(on: boolean): Promise<void> {
    const kept = playground.projects.data(playground.project().key);
    if (((await kept.get<boolean>(POST_QUANTUM)) === true) === on) return;
    clearTimeout(chainSaveTimer);
    await kept.set(POST_QUANTUM, on);
    await kept.delete(CHAIN_STATE);
    await session.call("setPostQuantum", [on]);
    playground.log(
      "network",
      "info",
      on
        ? "The in-browser network starts again with post-quantum signatures: SLH-DSA keys and q: accounts."
        : "The in-browser network starts again without post-quantum signatures.",
    );
    await startOver(fs.exists("pact.toml"));
  }

  /** Starts the in-browser network over, after asking. */
  async function resetNetwork(): Promise<void> {
    const sure = await confirm({
      title: "Reset the network?",
      description:
        "Every chain starts again from genesis: deployed modules, accounts funded since and transactions are gone.",
      confirmLabel: "Reset",
      tone: "danger",
    });
    if (!sure) return;
    clearTimeout(chainSaveTimer);
    await playground.projects.data(playground.project().key).delete(CHAIN_STATE);
    await session.call("resetNetwork", []);
    setReport(undefined);
    setDeployed([]);
    surfaces.clear();
    runs.clear();
    setTransaction(undefined);
    docs.close([...chainDocs().keys(), ...pages().keys()]);
    for (const uri of served) {
      client.notify("textDocument/didClose", { textDocument: { uri } });
    }
    served.clear();
    playground.log("network", "info", "The network started again from genesis.");
    setNetworkVersion(networkVersion() + 1);
    setLedger(ledger() + 1);
    await refreshNetwork();
  }

  /** The deploy's dry run: what each step would do, with nothing sent. */
  function previewPlan(): void {
    if (!fs.exists("pact.toml")) {
      void offerProject();
      return;
    }
    playground.layout()?.showView("deploy");
    setDeploying(true);
    void (async () => {
      try {
        await session.call("setFiles", [filesOf(fs)]);
        const resolved = currentDeployTarget();
        const next: DeployReport =
          resolved.kind === "remote"
            ? await remoteDeploy(
                session,
                activeWallet(),
                resolved.networkName,
                resolved.target,
                activeProjectName(),
                true,
                () => {},
              )
            : await session.call("plan", [resolved.networkName]);
        setReport(next);
        if ("error" in next) playground.log("plan", "error", next.error);
        else {
          for (const o of next.outcomes) {
            playground.log(
              "plan",
              "info",
              `${o.step}, chain ${String(o.chain)}: ${outcomeLook(o).label}. ${o.detail}`,
            );
          }
        }
      } finally {
        setDeploying(false);
      }
    })();
  }

  /** The language server URI for a tab's document, where it has one. */
  function tabUri(id: string): string {
    const doc = chainDocs().get(id);
    return doc === undefined ? uriOf(id) : chainUri(doc.chain, doc.name);
  }

  const localChainCount = () => {
    const current = network();
    return current !== undefined && "chains" in current ? current.chains.length : 2;
  };

  const shortNetworkLabel = () => shortTargetName(target());

  const isDevTarget = () => {
    const t = target();
    return t.kind === "local" || (t.kind === "custom" && t.id === "development");
  };

  const activeIndexer = (): IndexerInfo | undefined => {
    const t = target();
    return t.kind === "custom" ? t.indexer : undefined;
  };

  const activeExplorerUrl = (): string | undefined => {
    const t = target();
    return explorerUrlFor({
      kind: t.kind,
      url: t.kind === "custom" ? t.url : undefined,
      indexer: t.kind === "custom" ? t.indexer : undefined,
    });
  };

  let idxReqSeq = 0;
  async function refreshIndexedTransactions(): Promise<void> {
    const t = untrack(target);
    if (t.kind !== "custom" || t.indexer === undefined) {
      setIndexedTxs([]);
      return;
    }
    const seq = ++idxReqSeq;
    setIndexerLoading(true);
    try {
      const [txs, info] = await Promise.all([
        fetchIndexedTransactions(t.indexer.graphqlUrl, 60),
        probeIndexer(t.url),
      ]);
      if (seq !== idxReqSeq) return;
      setIndexedTxs(txs);
      if (info !== undefined && untrack(target).kind === "custom") {
        const cur = untrack(target) as Extract<Target, { kind: "custom" }>;
        if (
          cur.url === t.url &&
          (cur.indexer?.blockHeight !== info.blockHeight ||
            cur.indexer?.transactionCount !== info.transactionCount)
        ) {
          setTarget({ ...cur, indexer: info });
        }
      }
    } catch {
      // Ignore transient indexer errors while node is mining.
    } finally {
      if (seq === idxReqSeq) setIndexerLoading(false);
    }
  }

  createEffect(
    () => {
      const t = target();
      const idxUrl = t.kind === "custom" ? t.indexer?.graphqlUrl : undefined;
      return [idxUrl, ledger(), networkVersion()] as const;
    },
    ([idxUrl]) => {
      if (!idxUrl) {
        setIndexedTxs([]);
        return;
      }
      void refreshIndexedTransactions();
    },
  );

  const visibleTransactions = (): readonly Transaction[] => {
    const scope = activeNetworkScope(target());
    const local = runs.entries().filter((t) =>
      t.networkId !== undefined ? t.networkId === scope : scope === "local",
    );
    const indexed = indexedTxs().map((t) => asRun(t, (key) => explorerTxUrl(activeExplorerUrl(), key)));
    if (indexed.length === 0) return local;
    const byKey = new Map<string, Transaction>();
    for (const t of indexed) {
      if (t.requestKey) byKey.set(t.requestKey, t);
    }
    const merged: Transaction[] = [...indexed];
    for (const t of local) {
      if (t.requestKey && byKey.has(t.requestKey)) continue;
      merged.push(t);
    }
    merged.sort((a, b) => a.time - b.time);
    return merged;
  };

  const faucetFn = () =>
    isDevTarget() ||
    (target().kind === "public" && (target() as { id: string }).id === "testnet06")
      ? (request: WalletFundRequest) => fundAny(request).then(() => undefined)
      : undefined;


  return {
    account,
    accounts,
    activeExplorerUrl,
    activeExternalSession,
    activeIndexer,
    activeNetworkId,
    activePactFile,
    activeWallet,
    balancesOf,
    callOn,
    chain,
    chainDocs,
    chains,
    chooseAccount,
    chooseCustom,
    chooseNetwork,
    clearActiveJournal,
    analysis,
    compileTarget,
    coverage,
    coverageShown,
    editorCoverage,
    setCoverageShown,
    showCoverage,
    setCompileTarget,
    connectExternal,
    connectedApps,
    consoleCompletion,
    currentDeployTarget,
    customNodes,
    deploy,
    deployNetwork,
    deployProblem,
    deployed,
    deploying,
    disconnectExternal,
    entry,
    evaluate,
    faucetFn,
    fundAny,
    gasAnnotations,
    indexerLoading,
    isDevTarget,
    ledger,
    lensCommand,
    listModulesOn,
    localChainCount,
    moduleCode,
    network,
    networkSource,
    networkVersion,
    openPage,
    openSource,
    opened,
    pages,
    plannedFor,
    previewHost,
    previewPlan,
    profileGas,
    publicNetworks,
    readOn,
    refreshIndexedTransactions,
    remoteTargetOf,
    replCommands,
    replModules,
    replTests,
    report,
    rerun,
    revision,
    run,
    runs,
    selectAccount,
    selectChain,
    selectDeployNetwork,
    selectTarget,
    session,
    setChainDocs,
    setPages,
    setTransaction,
    setup,
    shortNetworkLabel,
    showTransaction,
    signers,
    surfaceOf,
    tabUri,
    target,
    targetText,
    transaction,
    transferKda,
    visibleTransactions,
    wallet,
    workspaceCopy,
  };
}

export type PactDomain = ReturnType<typeof pactDomain>;
