import {
  ArcProvider,
  Button,
  CommandMenu,
  type CommandMenuGroup,
  EmptyState,
  Heading,
  IconButton,
  ResponsiveTabs,
  ShareDialog,
  type SourceLocation,
  type TabItem,
  ThemeToggle,
  Toolbar,
  confirm,
  toast,
  useCommands,
} from "@barqjs/arc";
import {
  ConsoleLogView,
  FileExplorer,
  type LogEntry,
  PaneHeader,
  type Problem,
  ProblemsPanel,
  type ReplHandle,
  type ReplOutput,
  StatusBar,
  StatusBarItem,
  type StatusCursor,
  type TestNode,
  TestResults,
  type VirtualFsEntry,
  Workbench,
  nameOf,
  problemCounts,
  virtualFs,
} from "@barqjs/arc-workbench";
import { EditorTabs, portTransport } from "@barqjs/arc-code";
import {
  MonacoEditor,
  type MonacoInlineAnnotation,
  monacoLanguageClient,
} from "@barqjs/arc-monaco";
import * as monaco from "monaco-editor";
import { place } from "@barqjs/arc/style";
import {
  type Child,
  For,
  Show,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  untrack,
} from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { Eraser } from "@barqjs/lucide/icons/eraser";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileCog } from "@barqjs/lucide/icons/file-cog";
import { FileTerminal } from "@barqjs/lucide/icons/file-terminal";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { Files } from "@barqjs/lucide/icons/files";
import { Flame } from "@barqjs/lucide/icons/flame";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Globe } from "@barqjs/lucide/icons/globe";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { Library } from "@barqjs/lucide/icons/library";
import { Maximize2 } from "@barqjs/lucide/icons/maximize-2";
import { Minimize2 } from "@barqjs/lucide/icons/minimize-2";
import { Network } from "@barqjs/lucide/icons/network";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { Search } from "@barqjs/lucide/icons/search";
import { Share2 } from "@barqjs/lucide/icons/share-2";
import { WandSparkles } from "@barqjs/lucide/icons/wand-sparkles";
import { X } from "@barqjs/lucide/icons/x";
import { readUrlState } from "@barqjs/primitives/url-state";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  type ResizablePanelHandle,
} from "@barqjs/ui/resizable";

import { EXAMPLES } from "./examples/index.ts";
import { createLocalPactBridge } from "./pact/bridge.ts";
import { located, outcomeLook } from "./pact/deploy.ts";
import { registerPact } from "./pact/language.ts";
import { activeNetworkScope, resolveDeployTarget } from "./state/deploy.ts";
import type {
  DeploySetup,
  PublicNetwork,
  StepProgress,
  CallAnswer,
  CallRequest,
  ChainResult,
  DeployOutcome,
  DeployReport,
  DevAccount,
  DevNetwork,
  RunResult,
  SourceSpan,
} from "./pact/protocol.ts";
import { Session, SessionStopped } from "./pact/session.ts";
import {
  ROOT_URI,
  SHARE_KEY,
  appEntryOf,
  exampleTree,
  filesOf,
  isPact,
  isShared,
  languageOf,
  type ChainDoc,
  chainDocOf,
  chainTab,
  pathOf,
  chainUri,
  tabOf,
  uriOf,
} from "./pact/workspace.ts";
import {
  clearChainState,
  loadChainState,
  saveChainState,
} from "./pact/chain-store.ts";
import {
  discoveredTsTestNode,
  isTsTest,
  runTsTestFile,
} from "./pact/ts-tests.ts";
import {
  type SavedProject,
  exportProjectZip,
  filesToTree,
  getLastProjectId,
  loadSavedProject,
  saveProject,
  setLastProjectId,
} from "./pact/projects.ts";
import { shell } from "./shell.ts";
import { DeployView } from "./views/DeployView.tsx";
import { type FaucetRequest, FaucetView } from "./views/FaucetView.tsx";
import { ModulePage, type WorkspaceCopy } from "./views/ModulePage.tsx";
import {
  type CustomNodeEntry,
  NetworkSwitcher,
  type NetworkTarget,
} from "./views/NetworkSwitcher.tsx";
import {
  type PactCompletionItem,
  PactConsole,
  ansi,
  formatDocForConsole,
  formatHelpForConsole,
} from "./views/PactConsole.tsx";
import { PreviewPane } from "./views/PreviewPane.tsx";
import { ProjectDialog, type ProjectTemplate } from "./views/ProjectDialog.tsx";
import { WalletSwitcher } from "./views/WalletSwitcher.tsx";
import { DevWallet, type HeldKey } from "@pact-toolbox/dev-wallet";
import {
  type DevWalletConnection,
  type DevWalletProvider,
  type DevWalletSignRequest,
  createDevWalletProvider,
  devWalletAdapter,
  injectDevWalletProvider,
} from "@pact-toolbox/wallet-dev";
import type { Wallet } from "@pact-toolbox/wallet";
import * as wasmRuntime from "@pact-toolbox/wasm";
import {
  FUND_AMOUNT,
  WalletView,
  type WalletTransferRequest,
  approveExternalSigning,
  approveSigning,
  requestConnection,
  requestUnlock,
} from "@pact-toolbox/wallet-ui/dev";
import {
  type ExternalWalletId,
  type ExternalWalletSession,
  connectExternalWallet,
} from "./pact/external-wallet.ts";
import {
  type FundOutcome,
  type IndexerInfo,
  type RemoteTarget,
  clearRemoteCache,
  clearRemoteJournal,
  discoverNode,
  explorerUrlFor,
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
  toRuntimeNetwork,
} from "./pact/remote.ts";
import { deployWith, sendCall } from "./pact/signing.ts";
import { literal } from "./pact/modules.ts";
import { TransactionsPanel } from "./views/TransactionsPanel.tsx";
import {
  type Transaction,
  fromCall,
  fromDeploy,
  fromRawSend,
  loadTransactions,
  saveTransactions,
} from "./pact/transactions.ts";
import { type Described, ModulesView } from "./views/ModulesView.tsx";
import { type Match, SearchView } from "./views/SearchView.tsx";
import {
  COMPILE_TARGETS,
  type CompileTarget,
  ZK_DIAGNOSTIC_CODES,
  loadCompileTarget,
  saveCompileTarget,
  setLspTarget,
} from "./pact/target.ts";
import { LazyZkClient } from "./pact/zk-client.ts";
import { TargetInspectorPanel } from "./views/TargetInspectorPanel.tsx";
import { TargetSwitcher } from "./views/TargetSwitcher.tsx";
import { THEME } from "./theme.ts";

const SEVERITIES = ["error", "warning", "info", "hint"] as const;

/** How long work runs before the status bar says so: a quick run never flashes a task. */
const BUSY_AFTER_MS = 200;

/** What the reader chose to see from the language server, kept between visits. */
interface Settings {
  references: boolean;
  run: boolean;
  parameterNames: boolean;
  types: boolean;
}

const SETTINGS_KEY = "pact-playground-settings";
const DEFAULT_SETTINGS: Settings = {
  references: true,
  run: true,
  parameterNames: true,
  types: true,
};

function storedSettings(): Settings {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    return raw === null
      ? DEFAULT_SETTINGS
      : { ...DEFAULT_SETTINGS, ...(JSON.parse(raw) as Partial<Settings>) };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

/** The server's settings: a browser has no SMT solver, so no Verify lens. */
function serverSettings(
  settings: Settings,
  compileTarget: CompileTarget,
): Record<string, unknown> {
  return {
    target: compileTarget,
    codeLens: {
      verify: false,
      references: settings.references,
      run: settings.run,
    },
    inlayHints: {
      parameterNames: settings.parameterNames,
      types: settings.types,
    },
  };
}

type View = "explorer" | "modules" | "search" | "tests" | "deploy" | "wallet" | "faucet";
type Bottom = "console" | "problems" | "output" | "transactions" | "target-inspector";
type Pick = "example" | "chain" | "account" | "module" | "network";

/** Where the playground reads and calls: the in-browser network, or a real one. */
type Target = NetworkTarget;

const PICKS: Record<Pick, { title: string; placeholder: string }> = {
  example: { title: "Open example", placeholder: "Open an example" },
  chain: { title: "Choose chain", placeholder: "Choose a chain" },
  account: { title: "Choose account", placeholder: "Choose an account" },
  module: { title: "Open module", placeholder: "Open a module on this chain" },
  network: {
    title: "Choose network",
    placeholder: "Choose where to read and call",
  },
};

const VIEWS: readonly {
  id: View;
  label: string;
  icon: Child;
  keys?: string;
  shortcut?: string;
}[] = [
  {
    id: "explorer",
    label: "Explorer",
    icon: <Files />,
    keys: "mod+shift+e",
    shortcut: "⇧⌘E",
  },
  {
    id: "modules",
    label: "Modules",
    icon: <Library />,
    keys: "mod+shift+m",
    shortcut: "⇧⌘M",
  },
  {
    id: "search",
    label: "Search",
    icon: <Search />,
    keys: "mod+shift+f",
    shortcut: "⇧⌘F",
  },
  { id: "tests", label: "Tests", icon: <FlaskConical /> },
  {
    id: "deploy",
    label: "Deploy and run",
    icon: <Rocket />,
    keys: "mod+shift+d",
    shortcut: "⇧⌘D",
  },
  // Not ⇧⌘W: browsers close the window on it.
  {
    id: "wallet",
    label: "Wallet",
    icon: <WalletIcon />,
    keys: "mod+shift+k",
    shortcut: "⇧⌘K",
  },
  {
    id: "faucet",
    label: "Faucet",
    icon: <HandCoins />,
  },
];

/** The parts F6 moves between, and what in each takes focus. */
const PARTS = [
  {
    id: "side-bar",
    focus:
      "[role=region]:not([hidden]) [role=treegrid], [role=region]:not([hidden]) input",
  },
  { id: "editor-area", focus: "[role=tabpanel]:not([hidden]) .monaco-editor textarea" },
  { id: "bottom-panel", focus: "[role=tab][aria-selected=true]" },
] as const;

function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (entry.path.endsWith(".repl")) return <FileTerminal />;
  if (entry.path.endsWith(".pact")) return <FileCode />;
  if (entry.path.endsWith(".toml")) return <FileCog />;
  return <FileText />;
}

function languageName(path: string | undefined): string {
  const language = path === undefined ? undefined : languageOf(path);
  if (language === "pact") return "Pact";
  if (language === "toml") return "TOML";
  if (language === "typescript") return "TypeScript";
  if (language === "javascript") return "JavaScript";
  if (language === "json") return "JSON";
  if (language === "html") return "HTML";
  if (language === "css") return "CSS";
  if (language === "markdown") return "Markdown";
  return "Plain text";
}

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

/** A script's tests as one node per file. */
function testNode(path: string, run: RunResult): TestNode {
  const children: TestNode[] = run.tests.map((test, at) => ({
    id: `${path}#${String(at)}`,
    name: test.name,
    status: test.passed ? "passed" : "failed",
    location: locationOf(test.span),
    failure:
      test.passed || test.message === null
        ? undefined
        : { message: test.message, location: locationOf(test.span) },
  }));
  if (run.error !== null) {
    children.push({
      id: `${path}#error`,
      name: "the script stopped",
      status: "failed",
      failure: {
        message: run.error,
        location:
          run.errorSpan === null ? undefined : locationOf(run.errorSpan),
      },
      location: run.errorSpan === null ? undefined : locationOf(run.errorSpan),
    });
  }
  return {
    id: path,
    name: path,
    location: { uri: uriOf(path), line: 1 },
    children,
  };
}

function Playground() {
  const session = new Session();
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
  const [autoApproveDevTxs, setAutoApproveDevTxs] = createSignal(
    (() => {
      try {
        return sessionStorage.getItem("pact-playground:auto-approve") === "1";
      } catch {
        return false;
      }
    })(),
  );
  /**
   * Hands a preview page its own provider over the playground's wallet. The
   * page is same-origin, so the provider object goes into its window directly.
   */
  function injectPreviewWallet(targetWindow: Window, appName: string): () => void {
    if (activeNetworkId() === "mainnet01") return () => {};
    const provider = createDevWalletProvider(wallet, {
      origin: "preview",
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
    const detach = injectDevWalletProvider(provider, {
      targetWindow,
      id: "playground",
      name: "Playground Dev Wallet",
      rdns: "io.kadena.playground",
    });
    return () => {
      detach();
      walletProviders.delete(provider);
      refreshConnectedApps();
    };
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
            `(try "" (format "{}" [(coin.get-balance ${literal(first.sender)})]))`,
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
        const fundPubKey =
          matched?.public ??
          (first.sender.startsWith("k:") ? first.sender.slice(2) : undefined);
        if (fundPubKey && faucetFn() !== undefined) {
          onFundSender = async () => {
            await fundFromFaucet(first.sender, fundPubKey, chainNum);
            const after = await readOn(
              chainNum,
              `(try "" (format "{}" [(coin.get-balance ${literal(first.sender)})]))`,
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
      appName: req.appName ?? projectName(),
      reviews: req.reviews,
      senderLabel,
      senderBalance,
      onFundSender,
    });
    if (res.autoApprove) {
      setAutoApproveDevTxs(true);
      try {
        sessionStorage.setItem("pact-playground:auto-approve", "1");
      } catch {
        // ignore
      }
    }
    return res.approved;
  }

  /** The wallet's own keys it holds open, which sign beside the development accounts. */
  const [walletKeys, setWalletKeys] = createSignal<readonly HeldKey[]>([]);
  /** Optional connected external wallet (eckoWALLET / Chainweaver) for real-network signing. */
  const [externalWallet, setExternalWallet] = createSignal<ExternalWalletSession | null>(null);
  /** Recent transactions fetched from the active node's GraphQL indexer, when available. */
  const [indexedTxs, setIndexedTxs] = createSignal<readonly Transaction[]>([]);
  const [indexerLoading, setIndexerLoading] = createSignal(false);
  /** Custom nodes remembered across network switches & reloads. */
  const CUSTOM_NODES_KEY = "pact-playground-custom-nodes";
  const [customNodes, setCustomNodes] = createSignal<readonly CustomNodeEntry[]>(
    (() => {
      try {
        const raw = localStorage.getItem(CUSTOM_NODES_KEY);
        if (!raw) return [];
        const parsed = JSON.parse(raw) as unknown;
        return Array.isArray(parsed) ? (parsed as CustomNodeEntry[]) : [];
      } catch {
        return [];
      }
    })(),
  );
  function rememberCustomNode(node: CustomNodeEntry): void {
    const next = [node, ...untrack(customNodes).filter((n) => n.url !== node.url)].slice(0, 6);
    setCustomNodes(next);
    try {
      localStorage.setItem(CUSTOM_NODES_KEY, JSON.stringify(next));
    } catch {
      // Ignore storage errors.
    }
  }

  function syncSignerKeys(held: readonly HeldKey[], ext: ExternalWalletSession | null): void {
    const map: Record<string, string> = {};
    for (const k of held) map[k.name] = k.public;
    if (ext !== null) {
      for (const acc of ext.accounts) {
        const pub = acc.publicKeys[0];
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
  registerPact(async () => {
    const pages = await session.call("builtinPages", []);
    setBuiltinPages(pages);
    return pages.map(([name]) => name);
  });

  const first = EXAMPLES[0]!;
  const fs = virtualFs(exampleTree(first.id));
  const [example, setExample] = createSignal(first.id);
  const [projectId, setProjectId] = createSignal<string | null>(null);
  const [projectName, setProjectName] = createSignal<string>(first.title);
  const [projectTemplate, setProjectTemplate] = createSignal<string>("example");
  const [projectsOpen, setProjectsOpen] = createSignal(false);
  const [projectsTab, setProjectsTab] = createSignal<"new" | "saved" | "transfer">("new");
  const [previewOpen, setPreviewOpen] = createSignal(false);
  const [deployVersion, setDeployVersion] = createSignal(0);
  const [open, setOpen] = createSignal<string[]>([first.entry]);
  const [active, setActive] = createSignal<string | undefined>(first.entry);
  const [view, setView] = createSignal<View>("explorer");
  const [bottom, setBottom] = createSignal<Bottom>("console");
  const [tests, setTests] = createSignal<TestNode[]>([]);
  const [running, setRunning] = createSignal(false);
  const [cursor, setCursor] = createSignal<StatusCursor>({
    line: 1,
    column: 1,
  });
  const [sharing, setSharing] = createSignal(false);
  const [cmdOpen, setCmdOpen] = createSignal(false);
  const [report, setReport] = createSignal<DeployReport | undefined>();
  const [network, setNetwork] = createSignal<DevNetwork | undefined>();
  const [deploying, setDeploying] = createSignal(false);
  /** The manifest network deploys go to; `""` is its first local one. */
  const [deployNetwork, setDeployNetwork] = createSignal("");
  const [setup, setSetup] = createSignal<DeploySetup | undefined>();
  /** The project's modules the last deploy holds, by name. */
  const [deployed, setDeployed] = createSignal<readonly string[]>([]);
  const [chain, setChainRaw] = createSignal(
    (() => {
      try {
        const raw = localStorage.getItem("pact-playground:active-chain");
        const parsed = raw !== null ? Number.parseInt(raw, 10) : 0;
        return Number.isFinite(parsed) && parsed >= 0 ? parsed : 0;
      } catch {
        return 0;
      }
    })(),
  );
  const setChain = (next: number): void => {
    setChainRaw(next);
    try {
      localStorage.setItem("pact-playground:active-chain", String(next));
    } catch {
      // ignore
    }
  };
  const [account, setAccountRaw] = createSignal<string | undefined>(
    (() => {
      try {
        return localStorage.getItem("pact-playground:active-account") ?? undefined;
      } catch {
        return undefined;
      }
    })(),
  );
  const setAccount = (next: string | undefined): void => {
    setAccountRaw(next);
    try {
      if (next === undefined) localStorage.removeItem("pact-playground:active-account");
      else localStorage.setItem("pact-playground:active-account", next);
    } catch {
      // ignore
    }
  };
  const [pick, setPick] = createSignal<Pick | undefined>();
  const [target, setTarget] = createSignal<Target>({ kind: "local" });
  const [compileTarget, setCompileTargetRaw] = createSignal<CompileTarget>(
    loadCompileTarget(),
  );
  const [publicNetworks, setPublicNetworks] = createSignal<
    readonly PublicNetwork[]
  >([]);
  const [moduleNames, setModuleNames] = createSignal<readonly string[]>([]);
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
  const [transactions, setTransactions] =
    createSignal<readonly Transaction[]>(loadTransactions());
  const [transaction, setTransaction] = createSignal<string | undefined>();
  /** Moves whenever the chains' state may have changed: a send, a deploy, a reset. */
  const [ledger, setLedger] = createSignal(0);
  /** Moves whenever the network's modules may have changed. */
  const [networkVersion, setNetworkVersion] = createSignal(0);
  const surfaces = new Map<string, Described>();
  /** Moves whenever a workspace file changes, for what compares against the workspace. */
  const [revision, setRevision] = createSignal(0);
  const [output, setOutput] = createSignal<LogEntry[]>([]);
  const [settings, setSettings] = createSignal<Settings>(storedSettings());
  const [sideOpen, setSideOpen] = createSignal(true);
  const [maximised, setMaximised] = createSignal(false);
  const [gasAnnotations, setGasAnnotations] = createSignal<
    ReadonlyMap<string, readonly MonacoInlineAnnotation[]>
  >(new Map());
  const views = new Map<string, monaco.editor.IStandaloneCodeEditor>();
  /** The chain documents the language server holds, shown or not. */
  const served = new Set<string>();
  /** What to do with a file's editor once it is up, for a lens that opens another file. */
  const awaiting = new Map<string, (editor: monaco.editor.IStandaloneCodeEditor) => void>();
  let repl: ReplHandle | undefined;
  let side: ResizablePanelHandle | null = null;
  let editor: ResizablePanelHandle | null = null;
  let panel: ResizablePanelHandle | null = null;
  let logged = 0;

  function log(source: string, level: LogEntry["level"], text: string): void {
    logged += 1;
    const entry: LogEntry = {
      id: String(logged),
      time: new Date(),
      source,
      level,
      text,
    };
    setOutput((before) => [...before, entry]);
  }

  const client = monacoLanguageClient({
    monaco,
    transport: () => {
      const worker = new Worker(new URL("./worker/lsp.worker.ts", import.meta.url), {
        type: "module",
      });
      return Object.assign(portTransport(worker), {
        close: () => worker.terminate(),
      });
    },
    rootUri: ROOT_URI,
    languageId: "pact",
    onNavigate: (uri) => {
      // A deployed module opens as its page, whose code the client then selects in.
      const doc = chainDocOf(uri);
      if (doc === undefined || chainDocs().has(tabOf(uri))) show(tabOf(uri));
      else openPage(doc.chain, doc.name);
    },
    onEdit: (uri, text) => {
      if (uri.startsWith(ROOT_URI)) fs.write(pathOf(uri), text);
    },
    onMessage: (message) => {
      log(
        "language server",
        message.type === "error"
          ? "error"
          : message.type === "warning"
            ? "warn"
            : "info",
        message.message,
      );
      if (message.type === "error") toast(message.message);
    },
    onCommand: lensCommand,
    initializationOptions: {
      pact: serverSettings(settings(), untrack(compileTarget)),
    },
    configuration: (section) =>
      section === "pact"
        ? serverSettings(settings(), untrack(compileTarget))
        : null,
  });

  function change(next: Partial<Settings>): void {
    const merged = { ...settings(), ...next };
    setSettings(merged);
    try {
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(merged));
    } catch {
      // Ignore storage quota or private-browsing errors.
    }
    client.notify("workspace/didChangeConfiguration", {
      settings: { pact: serverSettings(merged, untrack(compileTarget)) },
    });
  }

  function selectCompileTarget(next: CompileTarget): void {
    setCompileTargetRaw(next);
    saveCompileTarget(next);
    setLspTarget(client, next, serverSettings(untrack(settings), next));
    if (next === "kadena") {
      zkClient.dispose();
      if (untrack(bottom) === "target-inspector") {
        setBottom("console");
      }
    }
  }

  /**
   * The server's lenses name commands its editor runs: Run goes to this
   * page's session, so its output reaches the console and the tests, and a
   * reference count opens Monaco's Peek References widget.
   */
  function lensCommand(command: {
    command: string;
    arguments?: unknown[];
  }): boolean {
    const [uri, at] = command.arguments ?? [];
    if (typeof uri !== "string") return false;
    if (command.command === "pact.run") {
      runScript(pathOf(uri), typeof at === "number" ? at : undefined);
      return true;
    }
    if (command.command === "pact.showReferences" && isPosition(at)) {
      withEditor(tabOf(uri), () => {
        client.findReferences(uri, at);
      });
      return true;
    }
    return false;
  }

  function withEditor(
    path: string,
    act: (editor: monaco.editor.IStandaloneCodeEditor) => void,
  ): void {
    show(path);
    const view = views.get(path);
    if (view === undefined) awaiting.set(path, act);
    else act(view);
  }

  /** Every Pact file is open in the server, shown or not, so `load` and names resolve across them. */
  function syncServer(): void {
    for (const path of fs.files().filter(isPact))
      client.open(uriOf(path), fs.read(path) ?? "");
  }

  /** A manifest edit changes the networks and signers: read them again once typing pauses. */
  let manifestTimer: ReturnType<typeof setTimeout> | undefined;
  let autosaveTimer: ReturnType<typeof setTimeout> | undefined;
  let codegenTimer: ReturnType<typeof setTimeout> | undefined;
  let chainSaveTimer: ReturnType<typeof setTimeout> | undefined;
  let chainLoadEpoch = 0;
  const stopWatching = fs.onChange((change) => {
    setRevision((count) => count + 1);
    if (change.path === "pact.toml") {
      clearTimeout(manifestTimer);
      manifestTimer = setTimeout(() => void refreshNetwork(), 400);
    }
    if (change.path.endsWith(".pact") && appEntryOf(fs.files()) !== undefined) {
      clearTimeout(codegenTimer);
      codegenTimer = setTimeout(() => void syncCodegen(), 600);
    }
    if (projectId() !== null) {
      clearTimeout(autosaveTimer);
      autosaveTimer = setTimeout(() => void saveCurrentProject(), 1000);
    }
    if (change.path.endsWith(".repl") || isTsTest(change.path)) {
      void discoverWorkspaceTests();
    }
    if (change.kind === "write" || change.kind === "create") {
      const text = fs.read(change.path);
      if (text !== undefined && isPact(change.path)) {
        client.update(uriOf(change.path), text);
      }
    } else if (change.kind === "remove") {
      client.close(uriOf(change.path));
    } else {
      syncServer();
    }
  });

  onSettled(() => {
    syncServer();
    void session
      .call("networks", [])
      .then(setPublicNetworks)
      .catch(() => {});
    void readUrlState<unknown>({ key: SHARE_KEY }).then(async (shared) => {
      if (isShared(shared)) {
        setProjectId(null);
        setProjectName("Shared workspace");
        setProjectTemplate("shared");
        load(shared.tree, shared.active, { chainKey: "shared" });
        return;
      }
      const lastId = getLastProjectId();
      if (lastId) {
        const saved = await loadSavedProject(lastId);
        if (saved && Object.keys(saved.files).length > 0) {
          openSavedProject(saved);
          return;
        }
      }
      await restoreChainStateFor(`example:${example()}`);
      void discoverWorkspaceTests();
    });
    return () => {
      stopWatching();
      clearTimeout(manifestTimer);
      clearTimeout(autosaveTimer);
      clearTimeout(codegenTimer);
      clearTimeout(chainSaveTimer);
    };
  });
  // Always tear down workers, WASM instances, and Monaco models even
  // if disposal happens before `onSettled` runs (e.g. rapid Vite HMR reloads).
  onCleanup(() => {
    stopWatching();
    clearTimeout(manifestTimer);
    clearTimeout(autosaveTimer);
    clearTimeout(codegenTimer);
    clearTimeout(chainSaveTimer);
    views.clear();
    surfaces.clear();
    client.dispose();
    session.dispose();
    zkClient.dispose();
    wallet.destroy();
    for (const model of monaco.editor.getModels()) {
      model.dispose();
    }
  });

  function appEntry(): string | undefined {
    void revision();
    return appEntryOf(fs.files());
  }

  async function saveCurrentProject(overrideName?: string): Promise<void> {
    const id = projectId() ?? `proj-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const name = overrideName?.trim() || projectName();
    setProjectId(id);
    setProjectName(name);
    setLastProjectId(id);
    await saveProject({
      id,
      name,
      template: projectTemplate(),
      activeFile: active() ?? fs.files()[0] ?? "",
      files: filesOf(fs),
      updatedAt: Date.now(),
    });
  }

  async function syncCodegen(): Promise<void> {
    if (!fs.exists("pact.toml")) return;
    await session.call("setFiles", [filesOf(fs)]);
    const generated = await session.call("codegen", [{ runtime: "wasm" }]);
    if ("error" in generated) return;
    const manifest = fs.read("pact.toml") ?? "";
    const outMatch = /^\s*out\s*=\s*"([^"]+)"/m.exec(manifest);
    const outPrefix = (outMatch?.[1] ?? "src/pact").replace(/^\/+|\/+$/g, "");
    for (const [rawPath, contents] of Object.entries(generated.files)) {
      const clean = rawPath.replace(/^\.\//, "").replace(/^\/+/, "");
      const target =
        clean.startsWith(`${outPrefix}/`) || clean.includes("/")
          ? clean
          : `${outPrefix}/${clean}`;
      if (fs.read(target) !== contents) {
        fs.write(target, contents);
      }
    }
  }

  function currentChainKey(): string {
    return projectId() ?? `example:${example()}`;
  }

  /** Persists the local Chainweb devnet's mined blocks + deploy journal to IndexedDB. */
  function scheduleSaveChainState(immediate = false): void {
    const key = currentChainKey();
    clearTimeout(chainSaveTimer);
    const run = () => {
      void (async () => {
        try {
          const exported = await session.call("exportChainState", []);
          if (typeof exported === "string" && exported.length > 0) {
            await saveChainState(key, exported);
          }
        } catch {
          // Ignore export failures if worker is restarting or disposed.
        }
      })();
    };
    if (immediate) run();
    else chainSaveTimer = setTimeout(run, 150);
  }

  /**
   * Restores a workspace's persisted local chain state from IndexedDB, or
   * auto-deploys once for app workspaces that have no persisted state yet.
   */
  async function restoreChainStateFor(
    chainKey: string,
    opts?: { autoDeployIfApp?: boolean; skipReset?: boolean },
  ): Promise<void> {
    const myEpoch = ++chainLoadEpoch;
    try {
      await session.call("setFiles", [filesOf(fs)]);
      if (myEpoch !== chainLoadEpoch) return;
      if (!opts?.skipReset) {
        await session.call("resetNetwork", []);
        if (myEpoch !== chainLoadEpoch) return;
      }
      const saved = await loadChainState(chainKey);
      if (myEpoch !== chainLoadEpoch) return;

      let restored = false;
      if (saved !== null) {
        const res = await session.call("importChainState", [saved]);
        if (myEpoch !== chainLoadEpoch) return;
        if ("error" in res) {
          log("network", "warn", `Cleared stale saved chain state: ${res.error}`);
          await clearChainState(chainKey);
        } else {
          restored = true;
          log(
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

      if (!restored && opts?.autoDeployIfApp && fs.exists("pact.toml")) {
        deploy();
      }
    } catch (error) {
      log("network", "error", error instanceof Error ? error.message : String(error));
    }
  }

  function load(
    tree: Parameters<typeof fs.load>[0],
    entry: string,
    opts?: { chainKey?: string; autoDeployIfApp?: boolean; skipChainRestore?: boolean },
  ): void {
    const previousFiles = fs.files();
    for (const path of previousFiles.filter(isPact)) client.close(uriOf(path));
    // Release chain inspector tabs, cached module surfaces, and stale Monaco
    // models from the previous workspace so memory stays flat across switches.
    surfaces.clear();
    const chainTabs = [...chainDocs().keys(), ...pages().keys()];
    if (chainTabs.length > 0) closeTabs(chainTabs);
    for (const uri of served) {
      client.notify("textDocument/didClose", { textDocument: { uri } });
    }
    served.clear();
    clearTimeout(chainSaveTimer);
    fs.load(tree);
    syncServer();
    const shown = fs.exists(entry) ? [entry] : fs.files().slice(0, 1);
    setOpen(shown);
    setActive(shown[0]);
    setTests([]);
    setReport(undefined);
    setDeployed([]);
    void discoverWorkspaceTests();
    if (opts?.skipChainRestore) {
      chainLoadEpoch += 1;
      const myEpoch = chainLoadEpoch;
      void (async () => {
        try {
          await session.call("resetNetwork", []);
          if (myEpoch !== chainLoadEpoch) return;
          await refreshNetwork();
          if (opts.autoDeployIfApp && appEntryOf(fs.files()) !== undefined && fs.exists("pact.toml")) {
            deploy();
          }
        } catch {
          // ignore reset errors when switching workspace
        }
      })();
    } else {
      void restoreChainStateFor(opts?.chainKey ?? currentChainKey(), {
        autoDeployIfApp: opts?.autoDeployIfApp,
      });
    }
  }

  function openExample(id: string): void {
    const chosen = EXAMPLES.find((e) => e.id === id) ?? first;
    setExample(chosen.id);
    setProjectId(null);
    setProjectName(chosen.title);
    setProjectTemplate("example");
    setLastProjectId(null);
    setPreviewOpen(false);
    const nextTarget = chosen.target ?? "kadena";
    if (untrack(compileTarget) !== nextTarget) {
      selectCompileTarget(nextTarget);
    }
    load(exampleTree(chosen.id), chosen.entry, { chainKey: `example:${chosen.id}` });
    if (nextTarget !== "kadena") {
      showPanel("target-inspector");
    }
  }

  function openSavedProject(saved: SavedProject): void {
    setProjectId(saved.id);
    setProjectName(saved.name);
    setProjectTemplate(saved.template);
    setLastProjectId(saved.id);
    const isApp = appEntryOf(Object.keys(saved.files)) !== undefined;
    load(filesToTree(saved.files), saved.activeFile, {
      chainKey: saved.id,
      autoDeployIfApp: isApp,
    });
    if (isApp) {
      setPreviewOpen(true);
      void syncCodegen();
    } else {
      setPreviewOpen(false);
    }
  }

  async function createProjectFromTemplate(name: string, tpl: ProjectTemplate): Promise<void> {
    const created = await session.call("scaffoldWith", [name, tpl.options]);
    if ("error" in created) throw new Error(created.error);
    const files: Record<string, string> = {};
    for (const f of created) files[f.path] = f.contents;
    const id = `proj-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const preferredEntry =
      files["src/App.tsx"] !== undefined
        ? "src/App.tsx"
        : files["src/app/page.tsx"] !== undefined
          ? "src/app/page.tsx"
          : files["src/main.ts"] !== undefined
            ? "src/main.ts"
            : Object.keys(files).find((p) => p.endsWith(".repl")) ?? Object.keys(files)[0] ?? "";
    setProjectId(id);
    setProjectName(name);
    setProjectTemplate(tpl.id);
    setLastProjectId(id);
    load(filesToTree(files), preferredEntry, { chainKey: id, skipChainRestore: true });
    await syncCodegen();
    await saveCurrentProject(name);
    if (tpl.options.kind === "app") {
      setPreviewOpen(true);
      deploy();
    } else {
      setPreviewOpen(false);
    }
    toast.success(`Created ${tpl.label} "${name}"`);
  }

  function importProjectWorkspace(name: string, files: Record<string, string>): void {
    const id = `proj-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const preferredEntry =
      appEntryOf(Object.keys(files)) ??
      Object.keys(files).find((p) => p.endsWith(".repl")) ??
      Object.keys(files).find((p) => p.endsWith(".pact")) ??
      Object.keys(files)[0] ??
      "";
    setProjectId(id);
    setProjectName(name);
    setProjectTemplate("imported");
    setLastProjectId(id);
    const isApp = appEntryOf(Object.keys(files)) !== undefined;
    load(filesToTree(files), preferredEntry, { chainKey: id, autoDeployIfApp: isApp });
    void syncCodegen().then(() => saveCurrentProject(name));
    setPreviewOpen(isApp);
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
  }

  function show(path: string): void {
    if (
      fs.entry(path)?.kind !== "file" &&
      !chainDocs().has(path) &&
      !pages().has(path)
    )
      return;
    if (!open().includes(path)) setOpen([...open(), path]);
    setActive(path);
  }

  function retarget(from: string, to: string): void {
    const moved = (path: string): string =>
      path === from || path.startsWith(`${from}/`)
        ? to + path.slice(from.length)
        : path;
    setOpen(open().map(moved));
    const current = active();
    if (current !== undefined) setActive(moved(current));
  }

  function forget(gone: string): void {
    const kept = (path: string): boolean =>
      path !== gone && !path.startsWith(`${gone}/`);
    const left = open().filter(kept);
    setOpen(left);
    if (!kept(active() ?? "")) setActive(left[0]);
  }

  /** The script Run starts from: the open `.repl` file, or the first one. */
  function entry(): string | undefined {
    const current = active();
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
      repl?.print({ kind: "error", text });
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
    showPanel("console");
    void guarded(async () => {
      await session.call("setFiles", [filesOf(fs)]);
      const result =
        line === undefined
          ? await session.call("runScript", [path])
          : await session.call("runUnit", [path, line]);
      const what = line === undefined ? path : `${path}:${String(line + 1)}`;
      repl?.print({ kind: "info", text: `Ran ${what}` }, ...outputsOf(result));
      setTests([
        testNode(path, result),
        ...tests().filter((node) => node.id !== path),
      ]);
    });
  }

  let testDiscoverEpoch = 0;
  async function discoverWorkspaceTests(): Promise<void> {
    const epoch = ++testDiscoverEpoch;
    const replPaths = fs.files().filter((p) => p.endsWith(".repl"));
    const tsPaths = fs.files().filter(isTsTest);
    const allPaths = [...replPaths, ...tsPaths];
    if (allPaths.length === 0) {
      if (epoch === testDiscoverEpoch) setTests([]);
      return;
    }
    const existing = new Map(untrack(tests).map((n) => [n.id, n]));
    const nodes: TestNode[] = [];
    for (const path of replPaths) {
      if (epoch !== testDiscoverEpoch) return;
      const prev = existing.get(path);
      if (prev !== undefined && (prev.status === "passed" || prev.status === "failed")) {
        nodes.push(prev);
        continue;
      }
      try {
        const units = await session.call("listTests", [path, fs.read(path) ?? ""]);
        if (epoch !== testDiscoverEpoch) return;
        nodes.push({
          id: path,
          name: path,
          status: "queued",
          location: { uri: uriOf(path), line: 1 },
          children: units
            .filter((u) => u.kind !== "Transaction")
            .map((u, idx) => ({
              id: `${path}#${String(idx)}`,
              name: u.path ?? u.kind,
              status: "queued",
              location: locationOf(u.span),
            })),
        });
      } catch {
        nodes.push({
          id: path,
          name: path,
          status: "queued",
          location: { uri: uriOf(path), line: 1 },
        });
      }
    }
    for (const path of tsPaths) {
      const prev = existing.get(path);
      if (prev !== undefined && (prev.status === "passed" || prev.status === "failed")) {
        nodes.push(prev);
        continue;
      }
      nodes.push(discoveredTsTestNode(path, fs.read(path) ?? ""));
    }
    if (epoch === testDiscoverEpoch) setTests(nodes);
  }

  function runTests(paths: readonly string[], onlyTestName?: string): void {
    if (running() || paths.length === 0) return;
    showView("tests");
    setRunning(true);
    void guarded(async () => {
      // Queue both .repl scripts and TypeScript (.test.ts / .spec.ts) suites
      // so rows fill in place without discarding unrelated suites.
      const queued = await Promise.all(
        paths.map(async (path): Promise<TestNode> => {
          if (isTsTest(path)) {
            const base = discoveredTsTestNode(path, fs.read(path) ?? "");
            return {
              ...base,
              status: "running",
              children: base.children?.map((c) => ({ ...c, status: "queued" })),
            };
          }
          const units = await session.call("listTests", [
            path,
            fs.read(path) ?? "",
          ]);
          return {
            id: path,
            name: path,
            status: "running",
            location: { uri: uriOf(path), line: 1 },
            children: units
              .filter((unit) => unit.kind !== "Transaction")
              .map((unit, at) => ({
                id: `${path}#${String(at)}`,
                name: unit.path ?? unit.kind,
                status: "queued",
                location: locationOf(unit.span),
              })),
          };
        }),
      );
      const mergeNodes = (updates: readonly TestNode[]) => {
        const byId = new Map(updates.map((n) => [n.id, n]));
        const existing = tests();
        const kept = existing.map((n) => byId.get(n.id) ?? n);
        const existingIds = new Set(existing.map((n) => n.id));
        const added = updates.filter((n) => !existingIds.has(n.id));
        setTests([...kept, ...added]);
      };
      mergeNodes(queued);
      await session.call("setFiles", [filesOf(fs)]);
      for (const path of paths) {
        let node: TestNode;
        if (isTsTest(path)) {
          await syncCodegen();
          const currentFiles = filesOf(fs);
          const rep = report();
          const ns =
            rep && "namespace" in rep && rep.namespace
              ? rep.namespace
              : projectName();
          node = await runTsTestFile(
            path,
            currentFiles,
            {
              projectName: projectName(),
              networkId: "development",
              namespace: ns,
              accounts: accounts(),
              bridge: createLocalPactBridge(session, {
                networkId: activeNetworkScope(untrack(target)),
                onRecord: record,
                onSent: () => scheduleSaveChainState(),
              }),
              onChainMutated: () => setLedger((n) => n + 1),
            },
            onlyTestName,
          );
        } else {
          const result = await session.call("runScript", [path]);
          node = testNode(path, result);
        }
        mergeNodes([node]);
        const failed = (node.children ?? []).filter(
          (t) => t.status === "failed",
        ).length;
        const passed = (node.children ?? []).filter(
          (t) => t.status === "passed",
        ).length;
        log(
          "tests",
          failed > 0 ? "error" : "info",
          `${path}: ${String(passed)} passed, ${String(failed)} failed`,
        );
      }
    }).finally(() => {
      setRunning(false);
    });
  }

  function runTestById(id: string): void {
    const file = fileOfTest(id);
    if (!id.includes("#")) {
      runTests([file]);
      return;
    }
    const parent = tests().find((n) => n.id === file);
    const child = parent?.children?.find((c) => c.id === id);
    if (isTsTest(file)) {
      runTests([file], child?.name);
      return;
    }
    const zeroLine = child?.location?.line !== undefined ? child.location.line - 1 : undefined;
    if (zeroLine !== undefined) {
      runScript(file, zeroLine);
    } else {
      runTests([file]);
    }
  }

  function scripts(): string[] {
    return [
      ...fs.files().filter((path) => path.endsWith(".repl")),
      ...fs.files().filter(isTsTest),
    ];
  }

  function fileOfTest(id: string): string {
    const at = id.indexOf("#");
    return at === -1 ? id : id.slice(0, at);
  }

  function evaluate(code: string, signal: AbortSignal): Promise<ReplOutput[]> {
    const trimmed = code.trim();
    if (trimmed === ":clear" || trimmed === ":cls") {
      queueMicrotask(() => repl?.clear());
      return Promise.resolve([]);
    }
    if (trimmed === ":help" || trimmed === ":h" || trimmed.startsWith(":help ") || trimmed.startsWith(":h ")) {
      const topic = trimmed.replace(/^:h(?:elp)?\s*/, "").trim();
      return Promise.resolve([
        {
          kind: "info",
          text: formatHelpForConsole(topic || undefined),
        },
      ]);
    }
    if (trimmed === ":builtins" || trimmed.startsWith(":builtins ")) {
      const filter = trimmed.slice(9).trim().toLowerCase();
      const pages = builtinPages();
      const names = pages
        .map(([name]) => name)
        .filter((n) => !filter || n.toLowerCase().includes(filter))
        .sort();
      if (names.length === 0) {
        return Promise.resolve([
          { kind: "info", text: `No Pact 5 builtins match '${filter}'.` },
        ]);
      }
      const cols = 4;
      const colW = Math.min(26, Math.max(...names.map((n) => n.length)) + 2);
      const rows: string[] = [
        `${ansi.bold(ansi.cyan(`Pact 5 builtins`))} ${ansi.dim(`(${String(names.length)}${filter ? ` matching "${filter}"` : ""})`)}`,
      ];
      for (let i = 0; i < names.length; i += cols) {
        rows.push(
          "  " +
            names
              .slice(i, i + cols)
              .map((n) => n.padEnd(colW))
              .join("")
              .trimEnd(),
        );
      }
      rows.push("", ansi.dim("Run :doc <name> for full documentation and examples."));
      return Promise.resolve([{ kind: "info", text: rows.join("\n") }]);
    }
    if (trimmed === ":accounts") {
      const list = signers();
      const current = account();
      if (list.length === 0) {
        return Promise.resolve([{ kind: "info", text: "No dev accounts available on this network." }]);
      }
      const rows = [
        ansi.bold(ansi.cyan("DEV ACCOUNTS")),
        ...list.map((a) => {
          const mark = a.name === current ? ansi.green("●") : ansi.dim("○");
          const acct = a.account.length > 34 ? `${a.account.slice(0, 18)}…${a.account.slice(-10)}` : a.account;
          return `  ${mark} ${ansi.bold(a.name.padEnd(12))} ${ansi.dim(acct)}`;
        }),
      ];
      return Promise.resolve([{ kind: "info", text: rows.join("\n") }]);
    }
    if (trimmed === ":env") {
      const curTarget = target();
      const netUrl = curTarget.kind === "custom" ? curTarget.url : undefined;
      const idxUrl = curTarget.kind === "custom" ? curTarget.indexer?.graphqlUrl : undefined;
      const ext = activeExternalSession();
      const rows = [
        ansi.bold(ansi.cyan("ENVIRONMENT")),
        `  ${ansi.dim("network:")} ${targetText()}`,
        ...(netUrl ? [`  ${ansi.dim("rpc:")}     ${netUrl}`] : []),
        ...(idxUrl ? [`  ${ansi.dim("indexer:")} ${idxUrl}`] : []),
        `  ${ansi.dim("chain:")}   ${String(chain())}`,
        `  ${ansi.dim("wallet:")}  ${ext ? `${ext.name} (${ext.networkId})` : "Dev Wallet"}`,
        `  ${ansi.dim("signer:")}  ${account() ?? "none"}`,
        `  ${ansi.dim("modules:")} ${String(replModules().length)} on chain ${String(chain())}`,
        `  ${ansi.dim("files:")}   ${fs.files().join(", ") || "(empty)"}`,
      ];
      return Promise.resolve([{ kind: "info", text: rows.join("\n") }]);
    }
    const stop = (): void => session.stop();
    signal.addEventListener("abort", stop, { once: true });
    return guarded(async (): Promise<ReplOutput[]> => {
      if (trimmed === ":reset") {
        await session.call("reset", []);
        return [{ kind: "info", text: "REPL session reset." }];
      }
      if (trimmed === ":modules") {
        const res = await listModulesOn(chain());
        if ("error" in res) return [{ kind: "error", text: res.error }];
        setReplModules(res.modules);
        if (res.modules.length === 0) {
          return [{ kind: "info", text: `No modules deployed on chain ${String(chain())}.` }];
        }
        return [
          {
            kind: "info",
            text: [
              `${ansi.bold(ansi.cyan(`MODULES ON CHAIN ${String(chain())}`))} ${ansi.dim(`(${String(res.modules.length)})`)}`,
              ...res.modules.map((m) => `  ${ansi.green(m)}`),
              "",
              ansi.dim("Tip: run :describe <module> or type <module>. + Tab to inspect functions."),
            ].join("\n"),
          },
        ];
      }
      if (trimmed === ":describe" || trimmed.startsWith(":describe ")) {
        const name = trimmed.slice(9).trim();
        if (!name) return [{ kind: "error", text: "Usage: :describe <module-name> (e.g. :describe coin)" }];
        const surf = await surfaceOf(chain(), name);
        if (!surf) {
          return [{ kind: "error", text: `Module '${name}' not found on chain ${String(chain())}. Run :modules to list available modules.` }];
        }
        const out: string[] = [
          `${ansi.bold(ansi.cyan(surf.name))} ${ansi.dim(surf.interface ? "interface" : "module")} ${ansi.dim(`(${String(surf.defs.length)} defs)`)}`,
        ];
        if (surf.docs) out.push(`  ${surf.docs.split("\n")[0]}`);
        for (const def of surf.defs) {
          out.push(`  ${ansi.yellow(def.kind.padEnd(10))} ${def.head}`);
        }
        return [{ kind: "info", text: out.join("\n") }];
      }
      if (trimmed === ":doc" || trimmed.startsWith(":doc ")) {
        const name = trimmed.slice(4).trim();
        if (!name) return [{ kind: "error", text: "Usage: :doc <builtin-name> (e.g. :doc with-read)" }];
        const doc = await session.call("builtinDoc", [name]);
        if (!doc) {
          const low = name.toLowerCase();
          const suggestions = builtinPages()
            .map(([n]) => n)
            .filter((n) => n.toLowerCase().includes(low))
            .slice(0, 8);
          const hint =
            suggestions.length > 0
              ? `\nDid you mean: ${suggestions.join(", ")}?`
              : "\nRun :builtins <filter> to search available builtins.";
          return [{ kind: "error", text: `No documentation found for '${name}'.${hint}` }];
        }
        return [{ kind: "info", text: formatDocForConsole(doc) }];
      }
      if (trimmed === ":keygen") {
        const pair = await session.call("keygen", []);
        if ("error" in pair) return [{ kind: "error", text: pair.error }];
        return [
          {
            kind: "info",
            text: [
              ansi.bold(ansi.cyan("ED25519 KEYPAIR")),
              `  ${ansi.dim("account:")} ${ansi.green(`k:${pair.public}`)}`,
              `  ${ansi.dim("public:")}  ${pair.public}`,
              `  ${ansi.dim("secret:")}  ${ansi.yellow(pair.secret)}`,
            ].join("\n"),
          },
        ];
      }
      if (trimmed === ":fmt" || trimmed.startsWith(":fmt ") || trimmed === ":format" || trimmed.startsWith(":format ")) {
        const expr = trimmed.replace(/^:f(?:mt|ormat)\s*/, "").trim();
        if (!expr) return [{ kind: "error", text: "Usage: :fmt <pact-expression>" }];
        const formatted = await session.call("format", [expr, true, 80]);
        if ("error" in formatted) return [{ kind: "error", text: formatted.error }];
        return [{ kind: "result", text: formatted.text.trim() }];
      }
      if (trimmed === ":plan" || trimmed.startsWith(":plan ")) {
        const netName = trimmed.slice(5).trim() || deployNetwork() || "local";
        await session.call("setFiles", [filesOf(fs)]);
        const rt = remoteTargetOf(untrack(target));
        const rep =
          rt !== undefined
            ? await remoteDeploy(
                session,
                activeWallet(),
                netName,
                rt,
                projectName(),
                true,
                () => {},
              )
            : await session.call("plan", [netName]);
        if ("error" in rep) return [{ kind: "error", text: rep.error }];
        if (rep.outcomes.length === 0) {
          return [{ kind: "info", text: `Deploy plan for "${netName}" has no pending steps.` }];
        }
        const rows = [
          `${ansi.bold(ansi.cyan(`DEPLOY PLAN (${netName})`))} ${ansi.dim(`(${String(rep.outcomes.length)} steps)`)}`,
          ...rep.outcomes.map((o) => {
            const color = o.status === "failed" || o.status === "refused" ? ansi.red : ansi.green;
            return `  [ch ${String(o.chain)}] ${color(o.status.padEnd(9))} ${o.step}${o.detail ? ` ${ansi.dim(o.detail)}` : ""}`;
          }),
        ];
        return [{ kind: "info", text: rows.join("\n") }];
      }
      if (trimmed === ":test" || trimmed.startsWith(":test ")) {
        const arg = trimmed.slice(5).trim();
        const targets = arg
          ? [arg]
          : fs.files().filter((f) => f.endsWith(".repl"));
        if (targets.length === 0) {
          return [{ kind: "info", text: "No .repl test scripts found in workspace." }];
        }
        await session.call("setFiles", [filesOf(fs)]);
        const out: ReplOutput[] = [];
        let totalPassed = 0;
        let totalFailed = 0;
        for (const file of targets) {
          if (!fs.exists(file)) {
            out.push({ kind: "error", text: `File not found in workspace: ${file}` });
            continue;
          }
          const res = await session.call("runScript", [file]);
          const passed = res.tests.filter((t) => t.passed);
          const failed = res.tests.filter((t) => !t.passed);
          totalPassed += passed.length;
          totalFailed += failed.length;
          const lines: string[] = [
            `${failed.length === 0 && !res.error ? ansi.green("PASS") : ansi.red("FAIL")} ${ansi.bold(file)} ${ansi.dim(`(${String(passed.length)}/${String(res.tests.length)} tests)`)}`,
          ];
          for (const t of passed) lines.push(`  ${ansi.green("✓")} ${t.name}`);
          for (const t of failed) lines.push(`  ${ansi.red("✗")} ${t.name}${t.message ? `: ${t.message}` : ""}`);
          if (res.error) lines.push(`  ${ansi.red(res.error)}`);
          out.push({ kind: failed.length > 0 || res.error ? "error" : "info", text: lines.join("\n") });
        }
        if (targets.length > 1) {
          out.push({
            kind: totalFailed > 0 ? "error" : "info",
            text: `Summary: ${String(totalPassed)} passed, ${String(totalFailed)} failed across ${String(targets.length)} files.`,
          });
        }
        return out;
      }
      if (trimmed === ":load" || trimmed.startsWith(":load ")) {
        const requested = trimmed.slice(5).trim() || entry();
        if (!requested) return [{ kind: "error", text: "Usage: :load <file>" }];
        if (!fs.exists(requested)) {
          return [{ kind: "error", text: `File not found in workspace: ${requested}` }];
        }
        await session.call("setFiles", [filesOf(fs)]);
        const res = await session.call("runScript", [requested]);
        const failed = res.tests.filter((t) => !t.passed);
        const passed = res.tests.filter((t) => t.passed);
        const lines: ReplOutput[] = [
          ...outputsOf(res).map((o): ReplOutput =>
            o.kind === "info" ? { ...o, kind: "result" } : o,
          ),
          ...failed.map((t): ReplOutput => ({
            kind: "error",
            text: `FAIL ${t.name}: ${t.message ?? ""}`,
          })),
        ];
        if (!res.error) {
          lines.push({
            kind: "info",
            text:
              res.tests.length > 0
                ? `Loaded ${requested} (${String(passed.length)}/${String(res.tests.length)} tests passed)`
                : `Loaded ${requested}`,
          });
        }
        return lines;
      }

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
          const meta = gas !== null ? ansi.dim(`  [${rt.id} ch ${String(at)} · ${String(gas)} gas]`) : "";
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
    }).then((outputs) => {
      signal.removeEventListener("abort", stop);
      return outputs ?? [];
    });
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

  async function resolveReplModuleMembers(moduleName: string): Promise<readonly PactCompletionItem[]> {
    const surf = await surfaceOf(chain(), moduleName);
    if (!surf) return [];
    return surf.defs.map((def): PactCompletionItem => ({
      label: def.name,
      kind: "function",
      detail: def.kind,
      doc: def.docs ? `${def.head}\n\n${def.docs}` : def.head,
    }));
  }

  async function refreshNetwork(): Promise<void> {
    await session.call("setFiles", [filesOf(fs)]);
    const next = await session.call("devAccounts", []);
    setNetwork(next);
    if ("accounts" in next) await wallet.holdDevAccounts(next.accounts);
    setSetup(await session.call("deploySetup", []));
    if ("accounts" in next) {
      const names = new Set([
        ...next.accounts.map((a) => a.name),
        ...wallet.held.map((k) => k.name),
      ]);
      const current = account();
      if (current === undefined || !names.has(current)) {
        setAccount(
          next.accounts.find((a) => !a.name.startsWith("sender"))?.name ??
            next.accounts[0]?.name,
        );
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
    showView("deploy");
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
            log("deploy", "error", planned.error);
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
            log("deploy", "error", planned.error);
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
            log(
              "deploy",
              level,
              `${o.step}, chain ${String(o.chain)}: ${outcomeLook(o).label}. ${o.detail}`,
            );
          }
        } else {
          log("deploy", "error", next.error);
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
        log("deploy", "error", text);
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
    if (made !== undefined) show(made);
    deploy();
  }

  /** A fresh script beside the open file, named so it does not clash. */
  function newFile(): void {
    let n = 1;
    while (fs.exists(`untitled-${String(n)}.repl`)) n += 1;
    const path = `untitled-${String(n)}.repl`;
    fs.write(path, "");
    show(path);
  }

  function format(): void {
    const path = active();
    if (path === undefined || !isPact(path)) return;
    void client.format(uriOf(path));
  }

  function runEditorAction(actionId: string): void {
    const path = active();
    const ed = path === undefined ? undefined : views.get(path);
    if (!ed) return;
    ed.focus();
    void ed.getAction(actionId)?.run();
  }

  /** Profiles gas on the active `.repl` script via `pact/gasReport` and annotates lines inline. */
  function profileGas(): void {
    const path = entry();
    if (path === undefined) {
      toast("Nothing to profile", { description: "Open or add a .repl script first." });
      return;
    }
    show(path);
    const uri = uriOf(path);
    void client
      .request<{
        ok: boolean;
        passed: number;
        failed: number;
        error: string | null;
        totalGas: number;
        totalMilligas: number;
        forms: { line: number; endLine: number; gas: number; milligas: number }[];
      }>("pact/gasReport", { textDocument: { uri } })
      .then((res) => {
        const byLine = new Map<number, { gas: number; milligas: number }>();
        for (const f of res.forms) {
          const line = f.line + 1;
          const prev = byLine.get(line) ?? { gas: 0, milligas: 0 };
          byLine.set(line, { gas: prev.gas + f.gas, milligas: prev.milligas + f.milligas });
        }
        const annotations: MonacoInlineAnnotation[] = [...byLine.entries()]
          .filter(([, v]) => v.gas > 0 || v.milligas > 0)
          .map(([line, v]) => {
            const label =
              v.gas > 0
                ? `${v.gas.toLocaleString("en-US")} gas`
                : `${(v.milligas / 1000).toFixed(2)} gas`;
            return {
              line,
              text: label,
              hover: `Gas: **${label}** (${v.milligas.toLocaleString("en-US")} milligas)`,
            };
          });
        setGasAnnotations((prev) => {
          const next = new Map(prev);
          next.set(path, annotations);
          return next;
        });
        const summary = res.error
          ? `Gas report (${path}): ${res.error}`
          : `Gas report (${path}): ${res.totalGas.toLocaleString("en-US")} gas across ${String(res.forms.length)} forms (${String(res.passed)} passed, ${String(res.failed)} failed)`;
        log("gas", res.ok ? "info" : "warn", summary);
        toast(summary);
      })
      .catch((err: unknown) => {
        const msg = err instanceof Error ? err.message : String(err);
        log("gas", "error", msg);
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
        log("language server", "info", summary);
        toast(summary);
      })
      .catch(() => {});
  }

  function isSideExpanded(): boolean {
    return side !== undefined && side !== null ? !side.isCollapsed() : sideOpen();
  }

  function showView(next: View): void {
    setView(next);
    if (!isSideExpanded()) side?.expand();
  }

  /** The activity bar: a view's button shows it, and pressed again folds the side bar. */
  function pressView(next: View): void {
    if (isSideExpanded() && view() === next) side?.collapse();
    else showView(next);
  }

  function toggleSide(): void {
    if (isSideExpanded()) side?.collapse();
    else side?.expand();
  }

  function showPanel(next: Bottom): void {
    setBottom(next);
    if (panel?.isCollapsed() === true) panel.expand();
  }

  function togglePanel(): void {
    // The panel's own state: a layout restored collapsed reports no collapse.
    if (panel?.isCollapsed() === true) panel.expand();
    else panel?.collapse();
  }

  function toggleMaximised(): void {
    if (maximised()) editor?.expand();
    else editor?.collapse();
  }

  /** F6 moves between the side bar, the editor and the panel, as an editor's parts. */
  function focusPart(step: 1 | -1): void {
    const parts = PARTS.map((part) => ({
      ...part,
      element: document.getElementById(part.id),
    })).filter(
      (part) =>
        part.element !== null &&
        part.element.getAttribute("data-panel-size") !== "0",
    );
    if (parts.length === 0) return;
    const at = parts.findIndex(
      (part) => part.element?.contains(document.activeElement) === true,
    );
    const next = parts[(at + step + parts.length) % parts.length];
    next?.element?.querySelector<HTMLElement>(next.focus)?.focus();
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

  const problems = createMemo<Problem[]>(() => [
    ...deployProblem(),
    ...client
      .diagnostics()
      .filter((file) => file.uri.startsWith(ROOT_URI))
      .flatMap((file) =>
        file.diagnostics.map((one, at) => ({
          id: `${file.uri}#${String(at)}`,
          severity: SEVERITIES[(one.severity ?? 1) - 1] ?? "error",
          message:
            typeof one.message === "string" ? one.message : one.message.value,
          location: {
            uri: file.uri,
            line: one.range.start.line + 1,
            column: one.range.start.character + 1,
            endLine: one.range.end.line + 1,
            endColumn: one.range.end.character + 1,
          },
          source: one.source,
          code: one.code === undefined ? undefined : String(one.code),
        })),
      ),
  ]);

  const zkDiagnostics = createMemo<readonly Problem[]>(() =>
    problems().filter(
      (p) => p.code !== undefined && ZK_DIAGNOSTIC_CODES.has(p.code),
    ),
  );

  const activePactFile = createMemo<string | undefined>(() => {
    void revision();
    const current = active();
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

  function goTo(location: SourceLocation): void {
    const line = location.line - 1;
    const character = (location.column ?? 1) - 1;
    client.navigate(location.uri, {
      start: { line, character },
      end: {
        line: (location.endLine ?? location.line) - 1,
        character: (location.endColumn ?? location.column ?? 1) - 1,
      },
    });
  }

  function openMatch(match: Match): void {
    goTo({
      uri: uriOf(match.path),
      line: match.line,
      column: match.column,
      endColumn: match.column + match.length,
    });
  }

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
        urls: ["https://playground.local"],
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
      networkName: t.id || t.url.replace(/^https?:\/\//, ""),
      urls: [t.url],
      chainId: ch,
    };
  }

  function selectChain(nextChain: number): void {
    setChain(nextChain);
    for (const p of walletProviders) p.setNetwork(walletNetworkOf(target(), nextChain));
  }

  function selectAccount(nextAccount: string): void {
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
    setTarget(next);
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
    const tabsToClose = [...chainDocs().keys(), ...pages().keys()];
    if (tabsToClose.length > 0) closeTabs(tabsToClose);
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

  function toggle(key: keyof Settings, on: string, off: string) {
    return {
      label: settings()[key] ? off : on,
      onSelect: () => change({ [key]: !settings()[key] }),
    };
  }

  useCommands(() => [
    {
      heading: "File",
      actions: [
        {
          label: "New project / template",
          onSelect: () => {
            setProjectsTab("new");
            setProjectsOpen(true);
          },
        },
        {
          label: "Saved projects",
          onSelect: () => {
            setProjectsTab("saved");
            setProjectsOpen(true);
          },
        },
        {
          label: "Import project (.zip / folder)",
          onSelect: () => {
            setProjectsTab("transfer");
            setProjectsOpen(true);
          },
        },
        {
          label: "Export project (.zip)",
          onSelect: () => {
            exportProjectZip(projectName(), filesOf(fs));
            toast.success(`Exported ${projectName()}.zip`);
          },
        },
        {
          label: "Save project in browser",
          onSelect: () => {
            void saveCurrentProject().then(() => toast.success(`Saved "${projectName()}"`));
          },
        },
        { label: "New file", keys: "mod+alt+n", onSelect: newFile },
        { label: "Format document", keys: "mod+s", onSelect: format },
        { label: "Open example", onSelect: () => setPick("example") },
        { label: "Open module", keys: "mod+alt+o", onSelect: chooseModule },
        {
          label: "Share workspace",
          keys: "mod+shift+s",
          onSelect: () => setSharing(true),
        },
      ],
    },
    {
      heading: "Run",
      actions: [
        { label: "Run script", keys: "mod+enter", onSelect: run },
        { label: "Profile gas (inline)", keys: "mod+shift+g", onSelect: profileGas },
        {
          label: "Clear gas annotations",
          onSelect: () => setGasAnnotations(new Map()),
        },
        {
          label: "Run all tests",
          keys: "mod+shift+t",
          onSelect: () => runTests(scripts()),
        },
        { label: "Deploy project", keys: "mod+alt+d", onSelect: deploy },
        { label: "Choose chain", onSelect: () => setPick("chain") },
        { label: "Choose account", onSelect: () => setPick("account") },
        { label: "Preview deploy plan", onSelect: previewPlan },
        { label: "Reset network", onSelect: () => void resetNetwork() },
      ],
    },
    {
      heading: "View",
      actions: [
        ...VIEWS.map((v) => ({
          label: `Show ${v.label}`,
          keys: v.keys,
          onSelect: () => showView(v.id),
        })),
        { label: "Toggle side bar", keys: "mod+b", onSelect: toggleSide },
        { label: "Toggle panel", keys: "mod+j", onSelect: togglePanel },
        {
          label: "Show REPL",
          keys: "g c",
          onSelect: () => {
            showPanel("console");
            repl?.focus();
          },
        },
        {
          label: "Show Problems",
          keys: "g p",
          onSelect: () => showPanel("problems"),
        },
        {
          label: "Show Output",
          keys: "g o",
          onSelect: () => showPanel("output"),
        },
        {
          label: "Show Transactions",
          keys: "g t",
          onSelect: () => showPanel("transactions"),
        },
        ...(compileTarget() !== "kadena"
          ? [
              {
                label: "Show ZK / Midnight Inspector",
                onSelect: () => showPanel("target-inspector"),
              },
            ]
          : []),
        ...COMPILE_TARGETS.map((entry) => ({
          label: `Switch compilation target: ${entry.label}`,
          onSelect: () => selectCompileTarget(entry.id),
        })),
        { label: "Focus next part", keys: "f6", onSelect: () => focusPart(1) },
        {
          label: "Focus previous part",
          keys: "shift+f6",
          onSelect: () => focusPart(-1),
        },
        {
          label: "Focus REPL",
          keys: "mod+`",
          onSelect: () => {
            showPanel("console");
            repl?.focus();
          },
        },
      ],
    },
    {
      heading: "Editor",
      actions: [
        {
          label: "Rename symbol",
          onSelect: () => runEditorAction("editor.action.rename"),
        },
        {
          label: "Peek references",
          onSelect: () => runEditorAction("editor.action.referenceSearch.trigger"),
        },
        {
          label: "Go to symbol in file",
          onSelect: () => runEditorAction("editor.action.quickOutline"),
        },
        {
          label: "Organize imports",
          onSelect: () => runEditorAction("editor.action.organizeImports"),
        },
        { label: "Language server status", onSelect: showServerStatus },
        toggle("references", "Show reference counts", "Hide reference counts"),
        toggle("run", "Show run lenses", "Hide run lenses"),
        toggle(
          "parameterNames",
          "Show parameter names",
          "Hide parameter names",
        ),
        toggle("types", "Show inferred types", "Hide inferred types"),
      ],
    },
  ]);

  function pickGroups(): CommandMenuGroup[] {
    const mark = (on: boolean) => (on ? Check : undefined);
    switch (pick()) {
      case "example":
        return [
          {
            heading: "Examples",
            actions: EXAMPLES.map((e) => ({
              label: e.title,
              icon: mark(e.id === example()),
              keywords: [e.description],
              onSelect: () => openExample(e.id),
            })),
          },
        ];
      case "chain":
        return [
          {
            heading: "Chains",
            actions: chains().map((c) => ({
              label: `Chain ${String(c)}`,
              icon: mark(c === chain()),
              onSelect: () => selectChain(c),
            })),
          },
        ];
      case "module":
        return [
          {
            heading: `Modules on chain ${String(chain())}`,
            actions: moduleNames().map((name) => ({
              label: name,
              onSelect: () => openPage(chain(), name),
            })),
          },
        ];
      case "network":
        return [
          {
            heading: "In the browser",
            actions: [
              {
                label: `development, ${String(
                  (() => {
                    const current = network();
                    return current !== undefined && "chains" in current ? current.chains.length : 2;
                  })(),
                )} chains`,
                icon: mark(target().kind === "local"),
                onSelect: () => selectTarget({ kind: "local" }),
              },
            ],
          },
          {
            heading: "Public networks",
            actions: publicNetworks().map((n) => ({
              label: `${n.id}, ${String(n.count)} chains`,
              icon: mark(
                target().kind === "public" &&
                  (target() as { id: string }).id === n.id,
              ),
              keywords: [n.signable ? "testnet" : "mainnet"],
              onSelect: () =>
                selectTarget({ kind: "public", id: n.id, count: n.count }),
            })),
          },
          {
            heading: "Custom",
            actions: [
              {
                label: "A node by its URL…",
                onSelect: () => void chooseCustom(),
              },
            ],
          },
        ];
      case "account":
        return [
          {
            heading: "Accounts",
            actions: accounts().map((a) => ({
              label: a.name,
              icon: mark(a.name === account()),
              keywords: [a.account],
              onSelect: () => selectAccount(a.name),
            })),
          },
        ];
      case undefined:
        return [];
    }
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
      log("network", "error", why);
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

  function tabs(): TabItem[] {
    return open().map((path) => {
      const page = pages().get(path);
      if (page !== undefined) {
        return {
          id: path,
          label: page.name,
          title: `${page.name} on chain ${String(page.chain)}`,
        };
      }
      const doc = chainDocs().get(path);
      return doc === undefined
        ? { id: path, label: nameOf(path), title: path }
        : {
            id: path,
            label: doc.name,
            title: `${doc.name} on chain ${String(doc.chain)}, read-only`,
          };
    });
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
        log("network", "error", found.error);
        toast("No modules", { description: found.error });
        return;
      }
      setModuleNames(found.modules);
      setPick("module");
    })();
  }

  /** Opens `name`'s code on `at` as the chain holds it, at `line` (zero-based) when given. */
  function openSource(at: number, name: string, line?: number): void {
    const id = chainTab(at, name);
    const revealLine = (ed: monaco.editor.IStandaloneCodeEditor, zeroLine: number): void => {
      const lineNumber = Math.max(1, zeroLine + 1);
      ed.setPosition({ lineNumber, column: 1 });
      ed.revealLineInCenterIfOutsideViewport(lineNumber);
      ed.focus();
    };
    const reveal = (): void => {
      if (line === undefined) return;
      withEditor(id, (ed) => revealLine(ed, line));
    };
    if (chainDocs().has(id)) {
      show(id);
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
        log("network", "error", why);
        toast(`Cannot open ${name}`, { description: why });
        return;
      }
      setChainDocs(
        new Map([...chainDocs(), [id, { chain: at, name, code: found.code }]]),
      );
      serveModule(at, name, found.code);
      if (!open().includes(id)) setOpen([...open(), id]);
      setActive(id);
      if (line !== undefined) {
        awaiting.set(id, (ed) => revealLine(ed, line));
      }
      await serveDependencies(at, name);
    })();
  }

  /** Opens the page of `name` on `at`, at `focus`'s section when one is named. */
  function openPage(at: number, name: string, focus?: string): void {
    const id = `page:${String(at)}/${name}`;
    const focusAt = (pages().get(id)?.focusAt ?? 0) + 1;
    setPages(new Map([...pages(), [id, { chain: at, name, focus, focusAt }]]));
    if (!open().includes(id)) setOpen([...open(), id]);
    setActive(id);
    void serve(at, name);
  }

  function record(t: Transaction): void {
    const scoped: Transaction =
      t.networkId !== undefined ? t : { ...t, networkId: activeNetworkScope(untrack(target)) };
    // An updater: a deploy records its steps in one batch, before a read would see the last.
    setTransactions((before) => {
      const next = [...before, scoped];
      saveTransactions(next);
      return next;
    });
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
          }))
        : [];
    const ownAccounts: DevAccount[] =
      activeNetworkId() === "mainnet01"
        ? []
        : walletKeys().map((k) => ({
            name: k.name,
            account: `k:${k.public}`,
            public: k.public,
            secret: "",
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
    const list = names.map((n) => literal(n)).join(" ");
    const code = `(map (lambda (a) (try "" (format "{}" [(coin.get-balance a)]))) [${list}])`;
    const perChain = await Promise.all(
      targetChains.map(async (at) => {
        try {
          const read = await readOn(at, code);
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

  /** Reads a single account's KDA balance on `at` (`null` if absent on that chain). */
  async function readSingleBalance(acct: string, at: number): Promise<string | null> {
    const read = await readOn(
      at,
      `(try "" (format "{}" [(coin.get-balance ${literal(acct)})]))`,
    );
    const raw =
      "result" in read &&
      (read.result as { status?: string }).status === "success"
        ? (read.result as { data?: unknown }).data
        : "";
    return typeof raw === "string" && raw.length > 0 ? raw : null;
  }

  /** A call of a module's function, recorded in the Transactions panel. */
  async function callOn(
    request: CallRequest,
  ): Promise<{ answer: CallAnswer; recorded: Transaction }> {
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
  async function fundAny(req: FaucetRequest): Promise<FundOutcome> {
    const rt = remoteTargetOf(untrack(target));
    if (rt !== undefined) {
      const dev = untrack(network);
      const operator = isDevTarget() && dev !== undefined && "accounts" in dev ? signWithHeld(dev.accounts) : undefined;
      const out = await remoteFund(rt, req.account, req.keys, req.chain, req.amount, req.pred, operator);
      record({
        id: `faucet-${String(Date.now())}-${String(req.chain)}`,
        time: Date.now(),
        chain: req.chain,
        kind: "send",
        request: null,
        code: `(faucet.fund ${literal(req.account)} ${req.amount})`,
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
    const pubKey =
      req.keys[0] ??
      (req.account.startsWith("k:") && req.account.length === 66 ? req.account.slice(2) : "");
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
      code: `(faucet.fund ${literal(req.account)} ${req.amount})`,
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

  /** Funds an account with the default 20 KDA from the active faucet. */
  async function fundFromFaucet(
    account: string,
    key: string,
    at: number,
  ): Promise<void> {
    await fundAny({
      account,
      keys: key ? [key] : [],
      pred: "keys-all",
      chain: at,
      amount: FUND_AMOUNT,
    });
  }

  function showTransaction(id: string): void {
    setTransaction(id);
    showPanel("transactions");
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
    if (!open().includes(id)) setOpen([...open(), id]);
    setActive(id);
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
  function readOn(at: number, code: string): Promise<ChainResult> {
    const rt = remoteTargetOf(untrack(target));
    if (rt !== undefined) return remoteRead(rt, at, code);
    const request = JSON.stringify({
      code,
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

  function closeTabs(ids: readonly string[]): void {
    const left = open().filter((path) => !ids.includes(path));
    setOpen(left);
    if (ids.includes(active() ?? "")) setActive(left[0]);
    // The language server keeps a closed chain document: another may use it.
    setChainDocs(new Map([...chainDocs()].filter(([id]) => !ids.includes(id))));
    setPages(new Map([...pages()].filter(([id]) => !ids.includes(id))));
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
    await clearChainState(currentChainKey());
    await session.call("resetNetwork", []);
    setReport(undefined);
    setDeployed([]);
    surfaces.clear();
    setTransactions([]);
    saveTransactions([]);
    setTransaction(undefined);
    // Close all chain docs and module pages BEFORE clearing their maps.
    const tabsToClose = [...chainDocs().keys(), ...pages().keys()];
    closeTabs(tabsToClose);
    for (const uri of served) {
      client.notify("textDocument/didClose", { textDocument: { uri } });
    }
    served.clear();
    log("network", "info", "The network started again from genesis.");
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
    showView("deploy");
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
        if ("error" in next) log("plan", "error", next.error);
        else {
          for (const o of next.outcomes) {
            log(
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
  function tabUri(id: string): string | undefined {
    const doc = chainDocs().get(id);
    if (doc !== undefined) return chainUri(doc.chain, doc.name);
    return isPact(id) ? uriOf(id) : undefined;
  }

  const exampleTitle = () =>
    EXAMPLES.find((e) => e.id === example())?.title ?? "Examples";

  const localChainCount = () => {
    const current = network();
    return current !== undefined && "chains" in current ? current.chains.length : 2;
  };

  const shortNetworkLabel = () => {
    const t = target();
    if (t.kind === "local") return "development";
    if (t.kind === "public") return t.id;
    return t.id || t.url.replace(/^https?:\/\//, "");
  };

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

  let remotePollAbort = new AbortController();
  createEffect(
    () => target(),
    () => {
      remotePollAbort.abort();
      remotePollAbort = new AbortController();
    },
  );

  const visibleTransactions = (): readonly Transaction[] => {
    const scope = activeNetworkScope(target());
    const local = transactions().filter((t) =>
      t.networkId !== undefined ? t.networkId === scope : scope === "local",
    );
    const indexed = indexedTxs();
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

  function handleRemotePreviewSend(
    ch: number,
    body: string,
    sendResult: Record<string, unknown>,
  ): void {
    const scope = activeNetworkScope(untrack(target));
    const initial = fromRawSend(ch, body, sendResult);
    for (const tx of initial) record({ ...tx, networkId: scope });
    const rt = remoteTargetOf(untrack(target));
    const keys = Array.isArray(sendResult.requestKeys)
      ? (sendResult.requestKeys as unknown[]).filter((k): k is string => typeof k === "string")
      : [];
    if (rt === undefined || keys.length === 0) return;
    const net = toRuntimeNetwork(rt);
    const pollUrl = `${net.url.replace(/\/+$/, "")}/chainweb/0.0/${net.id}/chain/${String(ch)}/pact/api/v1/poll`;
    const signal = remotePollAbort.signal;
    void (async () => {
      const deadline = Date.now() + 60_000;
      let delay = 600;
      while (!signal.aborted && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, delay));
        if (signal.aborted) return;
        try {
          const res = await fetch(pollUrl, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ requestKeys: keys }),
            signal,
          });
          if (!res.ok) continue;
          const polled = (await res.json()) as Record<string, unknown>;
          if (keys.some((k) => polled[k] !== undefined)) {
            const settled = fromRawSend(ch, body, sendResult, polled).map((tx) => ({
              ...tx,
              networkId: scope,
            }));
            setTransactions((before) => {
              const byRk = new Map(
                settled.filter((s) => s.requestKey).map((s) => [s.requestKey!, s]),
              );
              const updated = before.map((row) =>
                row.requestKey && byRk.has(row.requestKey) ? byRk.get(row.requestKey)! : row,
              );
              saveTransactions(updated);
              return updated;
            });
            setLedger((n) => n + 1);
            return;
          }
        } catch {
          if (signal.aborted) return;
          // Retry poll until deadline.
        }
        delay = Math.min(delay + 600, 3000);
      }
    })();
  }

  const faucetFn = () =>
    isDevTarget() ||
    (target().kind === "public" && (target() as { id: string }).id === "testnet06")
      ? fundFromFaucet
      : undefined;

  return (
    <>
      <CommandMenu bindKeys open={cmdOpen()} onOpenChange={setCmdOpen} />
      <CommandMenu
        registered={false}
        shortcut={false}
        open={pick() !== undefined}
        onOpenChange={(next) => {
          if (!next) setPick(undefined);
        }}
        title={PICKS[pick() ?? "example"].title}
        placeholder={PICKS[pick() ?? "example"].placeholder}
        groups={pickGroups()}
      />
      <ProjectDialog
        open={projectsOpen()}
        onOpenChange={setProjectsOpen}
        initialTab={projectsTab()}
        currentName={projectName()}
        currentFiles={() => filesOf(fs)}
        onCreateTemplate={createProjectFromTemplate}
        onOpenExample={openExample}
        onOpenSaved={openSavedProject}
        onSaveCurrent={saveCurrentProject}
        onImportFiles={importProjectWorkspace}
      />
      <Workbench
        fill="viewport"
        aria-label="Pact playground"
        classes={{ bar: shell.topBar }}
        bar={
          <>
            <div class={shell.topGroup}>
              <div class={shell.brand}>
                <span class={shell.brandMark} aria-hidden="true">
                  <svg width="13" height="13" viewBox="0 0 16 16" fill="none">
                    <path
                      d="M3.5 2.5v11M3.5 8l5.5-5.5M6.2 5.3L12.5 13.5"
                      stroke="currentColor"
                      stroke-width="2"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    />
                  </svg>
                </span>
                <Heading level={1} size="sm" class={shell.brandTitle}>
                  Pact
                </Heading>
              </div>
              <span class={shell.slash} aria-hidden="true">/</span>
              <button
                type="button"
                class={shell.pillButton}
                aria-label="Projects and templates"
                onClick={() => {
                  setProjectsTab("new");
                  setProjectsOpen(true);
                }}
              >
                <span>{projectName()}</span>
                <ChevronDown class={shell.pillChevron} aria-hidden="true" />
              </button>
              <TargetSwitcher
                target={compileTarget()}
                onSelect={selectCompileTarget}
              />
              <button
                type="button"
                class={shell.cmdTrigger}
                aria-label="Open command palette"
                onClick={() => setCmdOpen(true)}
              >
                <Search class={shell.glyph} aria-hidden="true" />
                <span>Commands</span>
                <span class={shell.kbdHint}>⌘K</span>
              </button>
            </div>
            <div class={shell.topGroup}>
              <Show when={appEntry() !== undefined}>
                <Button
                  size="sm"
                  variant={previewOpen() ? "secondary" : "outline"}
                  onPress={() => setPreviewOpen((v) => !v)}
                >
                  <Globe aria-hidden="true" />
                  Preview
                </Button>
              </Show>
              <Button
                size="sm"
                variant="default"
                isDisabled={entry() === undefined || running()}
                onPress={run}
              >
                <Play aria-hidden="true" />
                Run
              </Button>
              <span class={shell.divider} aria-hidden="true" />
              <NetworkSwitcher
                target={target()}
                chains={chains()}
                chain={chain()}
                localChainCount={localChainCount()}
                localSource={networkSource()}
                publicNetworks={publicNetworks()}
                customNodes={customNodes()}
                onSelectTarget={selectTarget}
                onSelectChain={selectChain}
                onCustomNode={() => void chooseCustom()}
              />
              <WalletSwitcher
                wallet={wallet}
                accounts={isDevTarget() ? accounts() : []}
                activeAccount={account()}
                chains={chains()}
                chain={chain()}
                networkId={activeNetworkId()}
                networkLabel={shortNetworkLabel()}
                version={ledger()}
                balances={balancesOf}
                total={(values) => session.call("sumDecimals", [[...values]])}
                fund={faucetFn()}
                onSelectAccount={selectAccount}
                onOpenWalletPanel={() => showView("wallet")}
                connectedApps={connectedApps()}
                allowExternalWallet={target().kind !== "local"}
                externalSession={activeExternalSession()}
                onConnectExternal={connectExternal}
                onDisconnectExternal={disconnectExternal}
              />
              <span class={shell.divider} aria-hidden="true" />
              <IconButton
                label="Export project as ZIP"
                size="sm"
                tooltipSide="bottom"
                onPress={() => {
                  exportProjectZip(projectName(), filesOf(fs));
                  toast.success(`Exported ${projectName()}.zip`);
                }}
              >
                <Download />
              </IconButton>
              <ShareDialog
                state={{ tree: fs.toJSON(), active: active() ?? "" }}
                stateKey={SHARE_KEY}
                open={sharing()}
                onOpenChange={setSharing}
                trigger={
                  <IconButton label="Share workspace" size="sm" tooltipSide="bottom">
                    <Share2 />
                  </IconButton>
                }
              />
              <ThemeToggle size="icon-sm" />
            </div>
          </>
        }
        status={
          <StatusBar
            start={
              <>
                <Show when={chains().length === 0}>
                  <StatusBarItem label="Starting the local network">
                    <Network aria-hidden="true" />
                    Starting network…
                  </StatusBarItem>
                </Show>
                <Show when={client.status() !== "ready"}>
                  <StatusBarItem
                    label={`Pact language server: ${client.status()}`}
                    onPress={showServerStatus}
                  >
                    {client.status() === "failed" ? "LSP offline" : "LSP starting…"}
                  </StatusBarItem>
                </Show>
              </>
            }
            language={
              chainDocs().has(active() ?? "") || pages().has(active() ?? "")
                ? "Pact"
                : languageName(active())
            }
            cursor={cursor()}
            problems={problemCounts(problems())}
            onProblemsClick={() => showPanel("problems")}
            taskDelay={BUSY_AFTER_MS}
            tasks={[
              ...client.progress().map((task) => ({
                id: String(task.token),
                label: task.title,
                progress:
                  task.percentage === undefined
                    ? undefined
                    : task.percentage / 100,
              })),
              ...(running() ? [{ id: "tests", label: "Running tests" }] : []),
              ...(deploying() ? [{ id: "deploy", label: "Deploying" }] : []),
            ]}
          />
        }
      >
        <div class={shell.frame}>
          <Toolbar
            aria-label="Views"
            orientation="vertical"
            class={shell.activity}
          >
            <For each={VIEWS}>
              {(v) => (
                <IconButton
                  label={v.label}
                  shortcut={v.shortcut}
                  tooltipSide="right"
                  isPressed={sideOpen() && view() === v.id}
                  onPress={() => pressView(v.id)}
                >
                  {v.icon}
                </IconButton>
              )}
            </For>
          </Toolbar>
          <ResizablePanelGroup
            orientation="horizontal"
            autoSaveId="pact-playground-shell"
            class={shell.panels}
          >
            <ResizablePanel
              id="side-bar"
              defaultSize={20}
              minSize="12rem"
              collapsible
              panelRef={(handle) => {
                side = handle;
              }}
              onCollapse={() => setSideOpen(false)}
              onExpand={() => setSideOpen(true)}
            >
              <div
                class={shell.view}
                hidden={view() !== "explorer"}
                role="region"
                aria-label="Explorer"
              >
                <FileExplorer
                  fs={fs}
                  title="Explorer"
                  icon={fileIcon}
                  activePath={active()}
                  onOpen={show}
                  onMove={retarget}
                  onDelete={forget}
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "modules"}
                role="region"
                aria-label="Modules"
              >
                <ModulesView
                  chains={chains()}
                  chain={chain()}
                  version={networkVersion()}
                  modules={async (at) => {
                    const found = await listModulesOn(at);
                    if ("error" in found) throw new Error(found.error);
                    return found.modules;
                  }}
                  surface={surfaceOf}
                  onOpen={openPage}
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "search"}
                role="region"
                aria-label="Search"
              >
                <SearchView
                  files={() => fs.files()}
                  read={(path) => fs.read(path)}
                  onOpen={openMatch}
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "tests"}
                role="region"
                aria-label="Tests"
              >
                <PaneHeader title="Tests" />
                <TestResults
                  flush
                  class={shell.scroll}
                  tests={tests()}
                  running={running()}
                  onRun={runTestById}
                  onRunAll={() => runTests(scripts())}
                  onRerunFailed={(ids) =>
                    runTests([...new Set(ids.map(fileOfTest))])
                  }
                  onStop={() => {
                    session.stop();
                    setRunning(false);
                    setTests((prev) =>
                      prev.map((node) => ({
                        ...node,
                        status: node.status === "running" || node.status === "queued" ? "skipped" : node.status,
                        children: node.children?.map((c) => ({
                          ...c,
                          status: c.status === "running" || c.status === "queued" ? "skipped" : c.status,
                        })),
                      })),
                    );
                  }}
                  onSelect={goTo}
                  empty={
                    <EmptyState
                      placement="section"
                      icon={<FlaskConical />}
                      heading="No test suites found"
                      description="Add a .repl script or .test.ts file and click Run all to run them in the browser."
                    />
                  }
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "deploy"}
                role="region"
                aria-label="Deploy and run"
              >
                <DeployView
                  report={report()}
                  network={network()}
                  files={new Set(fs.files())}
                  running={deploying()}
                  onDeploy={deploy}
                  onPlan={previewPlan}
                  setup={setup()}
                  chosenNetwork={deployNetwork()}
                  onNetwork={selectDeployNetwork}
                  deployed={deployed()}
                  onOpenModule={(name) => openPage(chain(), name)}
                  onSelect={goTo}
                  onShowProblems={() => showPanel("problems")}
                  activeTargetLabel={targetText()}
                  onClearJournal={
                    currentDeployTarget().kind === "remote"
                      ? () => void clearActiveJournal()
                      : undefined
                  }
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "wallet"}
                role="region"
                aria-label="Wallet"
              >
                <WalletView
                  wallet={wallet}
                  accounts={[
                    ...(activeExternalSession()?.accounts.map((a) => ({
                      name: a.label ?? a.accountName,
                      account: a.accountName,
                      public: a.publicKeys[0] ?? "",
                      secret: "",
                    })) ?? []),
                    ...(isDevTarget() ? accounts() : []),
                  ]}
                  chains={chains()}
                  chain={chain()}
                  activeAccount={account()}
                  onSelectAccount={selectAccount}
                  networkLabel={shortNetworkLabel()}
                  balances={balancesOf}
                  total={(values) => session.call("sumDecimals", [[...values]])}
                  fund={faucetFn()}
                  transfer={transferKda}
                  version={ledger()}
                />
              </div>
              <div
                class={shell.view}
                hidden={view() !== "faucet"}
                role="region"
                aria-label="Faucet"
              >
                <FaucetView
                  networkLabel={targetText()}
                  networkId={activeNetworkId()}
                  available={faucetFn() !== undefined}
                  chains={chains()}
                  chain={chain()}
                  quickAccounts={signers()}
                  version={ledger()}
                  readBalance={readSingleBalance}
                  onFund={fundAny}
                  explorerUrl={activeExplorerUrl()}
                  onKeygen={async () => {
                    const pair = await session.call("keygen", []);
                    if ("error" in pair) throw new Error(pair.error);
                    return pair;
                  }}
                />
              </div>
            </ResizablePanel>
            <ResizableHandle />
            <ResizablePanel id="main-area" defaultSize={80}>
              <ResizablePanelGroup
                orientation="vertical"
                autoSaveId="pact-playground-main"
              >
                <ResizablePanel
                  id="editor-area"
                  defaultSize={62}
                  minSize={20}
                  collapsible
                  panelRef={(handle) => {
                    editor = handle;
                  }}
                  onCollapse={() => setMaximised(true)}
                  onExpand={() => setMaximised(false)}
                >
                  <ResizablePanelGroup orientation="horizontal">
                    <ResizablePanel id="code-pane" defaultSize={previewOpen() && appEntry() !== undefined ? 52 : 100} minSize={25}>
                  <EditorTabs
                    aria-label="Open files"
                    fill
                    items={tabs()}
                    selectedKey={active()}
                    onSelectionChange={setActive}
                    onClose={closeTabs}
                    onReorder={setOpen}
                    actions={
                      <>
                        <IconButton
                          label="Run script"
                          shortcut="⌘↵"
                          size="sm"
                          tooltipSide="bottom"
                          isDisabled={entry() === undefined}
                          onPress={run}
                        >
                          <Play />
                        </IconButton>
                        <IconButton
                          label="Profile gas"
                          shortcut="⇧⌘G"
                          size="sm"
                          tooltipSide="bottom"
                          isDisabled={entry() === undefined}
                          onPress={profileGas}
                        >
                          <Flame />
                        </IconButton>
                        <IconButton
                          label="Format document"
                          shortcut="⌘S"
                          size="sm"
                          tooltipSide="bottom"
                          isDisabled={
                            active() === undefined || !isPact(active() ?? "")
                          }
                          onPress={format}
                        >
                          <WandSparkles />
                        </IconButton>
                      </>
                    }
                    empty={
                      <EmptyState
                        placement="section"
                        icon={<FileCode />}
                        heading="No file open"
                        description="Open a file from the Explorer, or press Mod+K for every command."
                      />
                    }
                  >
                    {(tab) =>
                      pages().has(tab.id) ? (
                        <ModulePage
                          chain={pages().get(tab.id)?.chain ?? 0}
                          name={pages().get(tab.id)?.name ?? ""}
                          focus={pages().get(tab.id)?.focus}
                          focusAt={pages().get(tab.id)?.focusAt ?? 0}
                          uri={(() => {
                            const page = pages().get(tab.id);
                            return page === undefined
                              ? ""
                              : chainUri(page.chain, page.name);
                          })()}
                          lsp={client}
                          symbols={() => {
                            const page = pages().get(tab.id);
                            return page === undefined
                              ? undefined
                              : client.symbols(chainUri(page.chain, page.name));
                          }}
                          chains={chains()}
                          surface={surfaceOf}
                          hash={async (at, name) =>
                            (await moduleCode(at, name))?.hash
                          }
                          code={async (at, name) =>
                            (await moduleCode(at, name))?.code
                          }
                          read={readOn}
                          revision={revision()}
                          rows={async (at, module, table, offset, limit) => {
                            if (untrack(target).kind !== "local") {
                              return {
                                error:
                                  "Direct table scans are only available on the local in-browser network; use the module's read functions on remote networks.",
                              };
                            }
                            return session.call("rows", [
                              at,
                              module,
                              table,
                              offset,
                              limit,
                            ]);
                          }}
                          workspace={() =>
                            workspaceCopy(
                              untrack(pages).get(tab.id)?.name ?? "",
                            )
                          }
                          planned={plannedFor}
                          onOpenSource={(line) => {
                            const page = pages().get(tab.id);
                            if (page !== undefined)
                              openSource(page.chain, page.name, line);
                          }}
                          onOpenModule={(name) =>
                            openPage(
                              pages().get(tab.id)?.chain ?? chain(),
                              name,
                            )
                          }
                          onOpenChain={(nextChain) => {
                            const page = pages().get(tab.id);
                            if (page !== undefined) openPage(nextChain, page.name);
                          }}
                          version={ledger()}
                          accounts={signers()}
                          account={account()}
                          call={callOn}
                          peek={(request) => {
                            const rt = remoteTargetOf(untrack(target));
                            return rt !== undefined
                              ? remoteCall(session, activeWallet(), rt, request)
                              : session.call("call", [request]);
                          }}
                          onShowTransaction={showTransaction}
                          rerun={pages().get(tab.id)?.rerun}
                        />
                      ) : (
                        <MonacoEditor
                          label={tab.title ?? tab.label}
                          language={
                            chainDocs().has(tab.id)
                              ? "pact"
                              : languageOf(tab.id)
                          }
                          uri={tabUri(tab.id)}
                          lsp={isPact(tab.id) || chainDocs().has(tab.id) ? client : undefined}
                          value={
                            chainDocs().get(tab.id)?.code ??
                            fs.read(tab.id) ??
                            ""
                          }
                          readOnly={chainDocs().has(tab.id)}
                          inlineAnnotations={gasAnnotations().get(tab.id)}
                          onChange={(text) => {
                            if (!chainDocs().has(tab.id)) {
                              fs.write(tab.id, text);
                              if (gasAnnotations().has(tab.id)) {
                                setGasAnnotations((prev) => {
                                  const next = new Map(prev);
                                  next.delete(tab.id);
                                  return next;
                                });
                              }
                            }
                          }}
                          onCursorChange={setCursor}
                          onSubmit={run}
                          onEditor={(ed) => {
                            views.set(tab.id, ed);
                            const act = awaiting.get(tab.id);
                            awaiting.delete(tab.id);
                            act?.(ed);
                            return () => views.delete(tab.id);
                          }}
                          class={place.fill}
                          flush
                          lineNumbers
                          folding
                          minHeight="100%"
                          maxHeight="100%"
                        />
                      )
                    }
                  </EditorTabs>
                    </ResizablePanel>
                    <Show when={previewOpen() && appEntry() !== undefined}>
                      <ResizableHandle />
                      <ResizablePanel id="preview-pane" defaultSize={48} minSize={25}>
                        <PreviewPane
                          projectName={projectName()}
                          entry={appEntry() ?? "src/main.tsx"}
                          files={() => filesOf(fs)}
                          version={revision()}
                          deployVersion={deployVersion()}
                          networkId={target().kind === "local" ? "development" : target().kind === "public" ? (target() as { kind: "public"; id: string }).id : (target() as { kind: "custom"; id: string }).id}
                          networkUrl={target().kind === "custom" ? (target() as { kind: "custom"; url: string }).url : undefined}
                          isLocal={target().kind === "local"}
                          chains={chains()}
                          namespace={(() => {
                            const rep = report();
                            if (rep && "namespace" in rep && rep.namespace) return rep.namespace;
                            return projectName();
                          })()}
                          accounts={target().kind === "local" ? accounts() : []}
                          injectWallet={(targetWindow) => injectPreviewWallet(targetWindow, projectName())}
                          bridge={createLocalPactBridge(session, {
                            networkId: activeNetworkScope(untrack(target)),
                            onRecord: record,
                            onSent: () => scheduleSaveChainState(),
                          })}
                          onChainMutated={() => {
                            setLedger((n) => n + 1);
                          }}
                          onRemoteSend={handleRemotePreviewSend}
                          onDeploy={deploy}
                          onUpgradeTemplate={() => {
                            void (async () => {
                              const name = projectName();
                              const current = filesOf(fs);
                              const opts =
                                "src/app/page.tsx" in current
                                  ? ({ kind: "app", framework: "next", testRunner: "vitest" } as const)
                                  : "rsbuild.config.ts" in current
                                    ? ({ kind: "app", framework: "react", bundler: "rsbuild", testRunner: "vitest" } as const)
                                    : "src/App.tsx" in current
                                      ? ({ kind: "app", framework: "react", bundler: "vite", testRunner: "vitest" } as const)
                                      : ({ kind: "app", framework: "vanilla", bundler: "vite", testRunner: "vitest" } as const);
                              const created = await session.call("scaffoldWith", [name, opts]);
                              if ("error" in created) {
                                toast.error(`Upgrade failed: ${created.error}`);
                                return;
                              }
                              const uiPaths = new Set([
                                "src/App.tsx",
                                "src/app/page.tsx",
                                "src/main.ts",
                                "package.json",
                              ]);
                              for (const file of created) {
                                if (uiPaths.has(file.path)) {
                                  fs.write(file.path, file.contents);
                                }
                              }
                              setRevision((n) => n + 1);
                              void saveCurrentProject();
                              toast.success("Upgraded workspace UI to @pact-toolbox/wallet-ui");
                            })();
                          }}
                        />
                      </ResizablePanel>
                    </Show>
                  </ResizablePanelGroup>
                </ResizablePanel>
                <ResizableHandle />
                <ResizablePanel
                  id="bottom-panel"
                  defaultSize={38}
                  minSize={15}
                  collapsible
                  panelRef={(handle) => {
                    panel = handle;
                  }}
                >
                  <ResponsiveTabs
                    aria-label="Panel"
                    keepMounted
                    fill
                    selectedKey={bottom()}
                    onSelectionChange={(id) => setBottom(id as Bottom)}
                    items={[
                      { id: "console", label: "REPL" },
                      {
                        id: "problems",
                        label: "Problems",
                        count: problems().length,
                      },
                      { id: "output", label: "Output" },
                      {
                        id: "transactions",
                        label: "Transactions",
                        count: visibleTransactions().length,
                      },
                      ...(compileTarget() !== "kadena"
                        ? [
                            {
                              id: "target-inspector",
                              label: "ZK / Midnight",
                              count: zkDiagnostics().length,
                            },
                          ]
                        : []),
                    ]}
                    actions={
                      <>
                        <Show when={bottom() === "console"}>
                          <IconButton
                            label={entry() ? `Load ${entry()}` : "Load workspace script"}
                            size="sm"
                            tooltipSide="bottom"
                            isDisabled={entry() === undefined}
                            onPress={() => {
                              const file = entry();
                              if (file) repl?.run(`:load ${file}`);
                            }}
                          >
                            <Play />
                          </IconButton>
                          <IconButton
                            label="Reset REPL session"
                            size="sm"
                            tooltipSide="bottom"
                            onPress={() => repl?.run(":reset")}
                          >
                            <RotateCw />
                          </IconButton>
                          <IconButton
                            label="Copy REPL transcript"
                            size="sm"
                            tooltipSide="bottom"
                            onPress={() => {
                              const text = repl?.plainText() ?? "";
                              if (!text) return;
                              void navigator.clipboard?.writeText(text).then(() => {
                                toast("Copied REPL transcript");
                              }).catch(() => {});
                            }}
                          >
                            <Copy />
                          </IconButton>
                        </Show>
                        <IconButton
                          label={
                            bottom() === "console"
                              ? "Clear REPL"
                              : bottom() === "transactions"
                                ? "Clear transactions"
                                : "Clear output"
                          }
                          size="sm"
                          tooltipSide="bottom"
                          isDisabled={
                            bottom() === "console"
                              ? false
                              : bottom() === "transactions"
                                ? transactions().length === 0
                                : bottom() !== "output" || output().length === 0
                          }
                          onPress={() => {
                            if (bottom() === "console") {
                              repl?.clear();
                            } else if (bottom() === "transactions") {
                              setTransactions([]);
                              saveTransactions([]);
                              setTransaction(undefined);
                            } else {
                              setOutput([]);
                            }
                          }}
                        >
                          <Eraser />
                        </IconButton>
                        <IconButton
                          label={
                            maximised() ? "Restore panel" : "Maximise panel"
                          }
                          size="sm"
                          tooltipSide="bottom"
                          onPress={toggleMaximised}
                        >
                          {maximised() ? <Minimize2 /> : <Maximize2 />}
                        </IconButton>
                        <IconButton
                          label="Close panel"
                          shortcut="⌘J"
                          size="sm"
                          tooltipSide="bottom"
                          onPress={togglePanel}
                        >
                          <X />
                        </IconButton>
                      </>
                    }
                  >
                    {(tab) =>
                      tab.id === "console" ? (
                        <PactConsole
                          entryFile={entry()}
                          networkLabel={shortNetworkLabel()}
                          files={fs.files()}
                          builtins={builtinPages()}
                          modules={replModules()}
                          resolveBuiltinDoc={(name) => session.call("builtinDoc", [name])}
                          resolveModuleMembers={resolveReplModuleMembers}
                          handle={(given) => {
                            repl = given;
                          }}
                          onSubmit={evaluate}
                        />
                      ) : tab.id === "problems" ? (
                        <ProblemsPanel
                          flush
                          problems={problems()}
                          onSelect={goTo}
                          empty={
                            <EmptyState
                              placement="section"
                              heading="No problems"
                              description="The language server and the deploy report what they find here."
                            />
                          }
                        />
                      ) : tab.id === "transactions" ? (
                        <TransactionsPanel
                          transactions={visibleTransactions()}
                          selected={transaction()}
                          accounts={signers()}
                          indexer={activeIndexer()}
                          explorerUrl={activeExplorerUrl()}
                          indexerLoading={indexerLoading()}
                          onRefreshIndexer={() => void refreshIndexedTransactions()}
                          onSelect={setTransaction}
                          onRerun={rerun}
                        />
                      ) : tab.id === "target-inspector" ? (
                        <TargetInspectorPanel
                          target={compileTarget()}
                          filePath={activePactFile()}
                          source={activePactSource()}
                          diagnostics={zkDiagnostics()}
                          onCompile={(t, path, source) =>
                            zkClient.compile(t, path, source)
                          }
                          onSelect={goTo}
                        />
                      ) : (
                        <ConsoleLogView
                          entries={output()}
                          height="100%"
                          timestamps="auto"
                          defaultFollow
                        />
                      )
                    }
                  </ResponsiveTabs>
                </ResizablePanel>
              </ResizablePanelGroup>
            </ResizablePanel>
          </ResizablePanelGroup>
        </div>
      </Workbench>
    </>
  );
}

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      <Playground />
    </ArcProvider>
  );
}
