import { ArcProvider, IconButton, defineSettings } from "@barqjs/arc";
import {
  type DocumentEditor,
  RunLog,
  StatusBarItem,
  resultTreeControls,
  type VirtualFsEntry,
  type WorkbenchPanel,
  type WorkbenchView,
  treeOfPaths,
} from "@barqjs/arc-workbench";
import { portTransport } from "@barqjs/arc-code/language";
import { MonacoEditor, type MonacoLanguageClient } from "@barqjs/arc-monaco";
import { createPlayground } from "@barqjs/arc-playground";
import * as monaco from "monaco-editor";
import { place } from "@barqjs/arc/style";
import { type Child, Show, createSignal, onCleanup, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileCog } from "@barqjs/lucide/icons/file-cog";
import { FileTerminal } from "@barqjs/lucide/icons/file-terminal";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { Flame } from "@barqjs/lucide/icons/flame";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Library } from "@barqjs/lucide/icons/library";
import { Network } from "@barqjs/lucide/icons/network";
import { Play } from "@barqjs/lucide/icons/play";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import { Shield } from "@barqjs/lucide/icons/shield";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";

import { EXAMPLES } from "./examples/index.ts";
import { ROOT_URI, appEntryOf, isPact, chainDocOf, chainUri, tabOf } from "./pact/workspace.ts";
import { PROJECT_TEMPLATES, entryOf } from "./pact/templates.ts";
import { DeployView } from "./views/DeployView.tsx";
import { ModulePage } from "./views/ModulePage.tsx";
import { NetworkPicker, targetTone } from "./views/NetworkPicker.tsx";
import { PACT_PAIRS, PACT_STARTERS, isPactComplete } from "./pact/console.ts";
import { WalletPicker } from "./views/WalletPicker.tsx";
import { pactPreviewAdapter } from "./preview/adapter.ts";
import { pactboxPackages } from "./preview/packages.ts";
import { WalletView } from "@pactbox/wallet-ui/dev";
import { remoteCall } from "./pact/remote.ts";
import { TransactionDetail } from "./views/TransactionDetail.tsx";
import { ModulesView } from "./views/ModulesView.tsx";
import { AnalysisPanel } from "./views/AnalysisPanel.tsx";
import { TerminalPanel } from "./views/TerminalPanel.tsx";
import { TargetPicker } from "./views/TargetPicker.tsx";
import { THEME } from "./theme.ts";
import { PREVIEW_ORIGIN, type PactDomain, pactDomain } from "./pact/domain.tsx";
import { serveTypeScript } from "./pact/typescript.ts";
import { SETTINGS, serverSettings } from "./pact/settings.ts";
import { type CompileTarget, DEFAULT_COMPILE_TARGET } from "./pact/target.ts";
import { persisted } from "@barqjs/primitives/storage";

function PactMark() {
  return (
    <svg width="15" height="15" viewBox="0 0 32 32" fill="none" aria-hidden="true">
      <rect x="8.5" y="6.5" width="4.4" height="19" rx="1.4" fill="currentColor" />
      <path
        d="M12.9 6.5H19.4C22.4 6.5 24.6 8.6 24.6 11.6V13.3C24.6 16.3 22.4 18.4 19.4 18.4H12.9V14.5H18.9C20 14.5 20.7 13.8 20.7 12.8V12.1C20.7 11.1 20 10.4 18.9 10.4H12.9V6.5Z"
        fill="currentColor"
      />
    </svg>
  );
}

function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (entry.path.endsWith(".repl")) return <FileTerminal />;
  if (entry.path.endsWith(".pact")) return <FileCode />;
  if (entry.path.endsWith(".toml")) return <FileCog />;
  return <FileText />;
}

function Playground() {
  const settings = defineSettings("pact-playground", SETTINGS);
  const target = persisted<CompileTarget>("pact-playground:target", DEFAULT_COMPILE_TARGET);
  const [compileTarget] = target;
  const findings = resultTreeControls();
  const [fundOpen, setFundOpen] = createSignal(false);
  const [fundAccount, setFundAccount] = createSignal<string | undefined>();
  // Assigned once the playground exists; the playground calls into it only after.
  let pact: PactDomain;
  let tsService: ReturnType<typeof serveTypeScript> | undefined;
  const pendingDecls: Record<string, string> = {};
  const playground = createPlayground({
    id: "pact-playground",
    root: ROOT_URI,
    language: {
      monaco,
      id: "pact",
      matches: isPact,
      transport: () =>
        portTransport(new Worker(new URL("./worker/lsp.worker.ts", import.meta.url), { type: "module" })),
      serverName: "Pact language server",
      initializationOptions: { pact: serverSettings(untrack(settings.values), untrack(compileTarget)) },
      configuration: (section) =>
        section === "pact" ? serverSettings(untrack(settings.values), untrack(compileTarget)) : null,
      onCommand: (command) => pact.lensCommand(command),
      // A deployed module opens as its page, whose code the client then selects in.
      onNavigate: (uri) => {
        const doc = chainDocOf(uri);
        if (doc === undefined || pact.chainDocs().has(tabOf(uri))) return false;
        pact.openPage(doc.chain, doc.name);
        return true;
      },
    },
    documentOf: tabOf,
    // The language server keeps a closed chain document: another may use it.
    onClose: (ids) => {
      pact.setChainDocs(new Map([...pact.chainDocs()].filter(([id]) => !ids.includes(id))));
      pact.setPages(new Map([...pact.pages()].filter(([id]) => !ids.includes(id))));
    },
    examples: EXAMPLES.map((one) => ({
      id: one.id,
      title: one.title,
      description: one.description,
      files: treeOfPaths(Object.entries(one.files)),
      entry: one.entry,
    })),
    templates: PROJECT_TEMPLATES.map((one) => ({
      id: one.id,
      label: one.label,
      description: one.description,
      create: async (name: string) => {
        const created = await pact.session.call("scaffoldWith", [name, one.options]);
        if ("error" in created) throw new Error(created.error);
        const entries: [string, string][] = created.map((file) => [file.path, file.contents]);
        const paths = created.map((file) => file.path);
        if (one.options.kind === "app" && appEntryOf(paths) !== undefined) {
          await pact.session.call("setFiles", [Object.fromEntries(entries)]);
          const meta = await pact.session.call("projectMeta", []);
          const generated = await pact.session.call("codegen", [{ runtime: "wasm" }]);
          if (!("error" in generated)) {
            const outPrefix = (
              meta !== null && !("error" in meta) ? meta.codegenOut : "src/pact"
            ).replace(/^\/+|\/+$/g, "");
            for (const [rel, contents] of Object.entries(generated.files)) {
              entries.push([`${outPrefix}/${rel}`, contents]);
            }
          }
        }
        return {
          files: treeOfPaths(entries),
          entry: entryOf(paths),
        };
      },
    })),
    validateName: (name) =>
      /^[A-Za-z][A-Za-z0-9_-]*$/.test(name)
        ? undefined
        : "Start with a letter, then letters, digits, - or _, as pact new asks.",
    repl: {
      label: "Pact REPL",
      prompt: "pact>",
      placeholder: "Pact code, or :help for the commands",
      hint: "Tab completes · Enter runs",
      isComplete: isPactComplete,
      closePairs: PACT_PAIRS,
      commands: () => pact.replCommands,
      complete: (text, caret, explicit) => pact.consoleCompletion(text, caret, explicit),
      starters: () => [...PACT_STARTERS, ...(pact.entry() === undefined ? [] : [`:load ${pact.entry() ?? ""}`])],
      context: () => `${pact.targetText()} · chain ${String(pact.chain())} · ${String(pact.replModules().length)} modules`,
      evaluate: (code, signal) => pact.evaluate(code, signal),
      actions: () => (
        <>
          <IconButton
            label={pact.entry() ? `Load ${pact.entry() ?? ""}` : "Load workspace script"}
            size="xs"
            tooltipSide="bottom"
            isDisabled={pact.entry() === undefined}
            onPress={() => {
              const file = pact.entry();
              if (file) playground.repl()?.run(`:load ${file}`);
            }}
          >
            <Play />
          </IconButton>
          <IconButton
            label="Reset REPL session"
            size="xs"
            tooltipSide="bottom"
            onPress={() => playground.repl()?.run(":reset")}
          >
            <RotateCw />
          </IconButton>
        </>
      ),
    },
    tests: [
      {
        matches: (path) => path.endsWith(".repl"),
        discover: (path, source) => pact.replTests.discover(path, source),
        run: (path, run) => pact.replTests.run(path, run),
      },
    ],
    preview: {
      origin: PREVIEW_ORIGIN,
      wasmURL: `${import.meta.env.BASE_URL}esbuild.wasm`,
      present: (files) => appEntryOf(files.files()) !== undefined,
      adapter: pactPreviewAdapter(
        {
          network: () => pact.previewHost.network(),
          testRunner: () => pact.previewHost.testRunner(),
          wallet: () => pact.previewHost.wallet(),
          node: () => pact.previewHost.node(),
          onSent: () => pact.previewHost.onSent(),
          onDeployed: (listener) => pact.previewHost.onDeployed(listener),
          deployed: () => pact.previewHost.deployed(),
          walletProvider: (session) => pact.previewHost.walletProvider(session),
        },
        PREVIEW_ORIGIN,
      ),
      npm: async () => ({ packages: await pactboxPackages() }),
      onDeclarations: (decls) => {
        if (tsService !== undefined) tsService.addDeclarations(decls);
        else Object.assign(pendingDecls, decls);
      },
    },
    terminal: {
      label: "Terminal",
      content: () => <TerminalPanel fs={playground.fs} pact={pact} />,
    },
    settings,
    onOpen: (project) => pact.opened(project),
  });
  pact = pactDomain(playground, settings, target);
  const { fs } = playground;
  tsService = serveTypeScript(fs);
  if (Object.keys(pendingDecls).length > 0) tsService.addDeclarations(pendingDecls);
  onCleanup(() => tsService?.dispose());
  const client = playground.client as MonacoLanguageClient;

  const views: readonly WorkbenchView[] = [
    {
      id: "modules",
      label: "Modules",
      icon: <Library />,
      keys: "mod+shift+m",
      content: () => (
        <ModulesView
          chains={pact.chains()}
          chain={pact.chain()}
          version={pact.networkVersion()}
          modules={async (at) => {
            const found = await pact.listModulesOn(at);
            if ("error" in found) throw new Error(found.error);
            return found.modules;
          }}
          surface={pact.surfaceOf}
          onOpen={pact.openPage}
        />
      ),
    },
    {
      id: "deploy",
      label: "Deploy and run",
      icon: <Rocket />,
      keys: "mod+shift+d",
      content: () => (
        <DeployView
          report={pact.report()}
          network={pact.network()}
          files={new Set(fs.files())}
          running={pact.deploying()}
          onDeploy={pact.deploy}
          onPlan={pact.previewPlan}
          setup={pact.setup()}
          chosenNetwork={pact.currentDeployTarget().networkName}
          onNetwork={pact.selectDeployNetwork}
          deployed={pact.deployed()}
          onOpenModule={(name) => pact.openPage(pact.chain(), name)}
          onSelect={playground.goTo}
          onShowProblems={() => playground.layout()?.showPanel("problems")}
          activeTargetLabel={pact.targetText()}
          targetKind={pact.target().kind}
          onClearJournal={
            pact.currentDeployTarget().kind === "remote"
              ? () => void pact.clearActiveJournal()
              : undefined
          }
        />
      ),
    },
    // Not ⇧⌘W: browsers close the window on it.
    {
      id: "wallet",
      label: "Wallet",
      icon: <WalletIcon />,
      keys: "mod+shift+k",
      content: () => (
        <WalletView
          wallet={pact.wallet}
          accounts={[
            ...(pact.activeExternalSession()?.accounts.map((a) => ({
              name: a.label ?? a.accountName,
              account: a.accountName,
              public: a.publicKeys[0] ?? "",
              secret: "",
            })) ?? []),
            ...(pact.isDevTarget() ? pact.accounts() : []),
          ]}
          chains={pact.chains()}
          chain={pact.chain()}
          activeAccount={pact.account()}
          onSelectAccount={pact.selectAccount}
          networkLabel={pact.shortNetworkLabel()}
          balances={pact.balancesOf}
          total={(values) => pact.session.call("sumDecimals", [[...values]])}
          fund={pact.faucetFn()}
          fundOpen={fundOpen()}
          fundAccount={fundAccount()}
          onFundOpenChange={setFundOpen}
          explorer={pact.activeExplorerUrl()}
          transfer={pact.transferKda}
          version={pact.ledger()}
        />
      ),
    },
  ];

  function panels(): WorkbenchPanel[] {
    return [
      {
        id: "transactions",
        label: "Transactions",
        count: pact.visibleTransactions().length,
        keys: "g t",
        actions: () => (
          <Show when={pact.activeIndexer()}>
            {(indexer) => (
              <>
                <IconButton
                  label={`Read the indexer again (${indexer().graphqlUrl})`}
                  size="xs"
                  tooltipSide="bottom"
                  isDisabled={pact.indexerLoading()}
                  onPress={() => void pact.refreshIndexedTransactions()}
                >
                  <RefreshCw />
                </IconButton>
                <IconButton
                  label="Open the explorer"
                  size="xs"
                  tooltipSide="bottom"
                  href={pact.activeExplorerUrl() ?? indexer().explorerUrl}
                >
                  <ExternalLink />
                </IconButton>
              </>
            )}
          </Show>
        ),
        content: () => (
          <RunLog
            flush
            aria-label="Transactions"
            entries={pact.visibleTransactions()}
            selected={pact.transaction()}
            onSelect={pact.setTransaction}
            kinds={{ local: "Local", send: "Send" }}
            detail={(t) => <TransactionDetail transaction={t} accounts={pact.signers()} />}
            onRerun={pact.rerun}
            canRerun={(t) => t.request !== null}
            onClear={() => {
              pact.runs.clear();
              pact.setTransaction(undefined);
            }}
            empty="Calls from a module page and the steps a deploy sends are kept here, with the project."
          />
        ),
      },
      {
        id: "analysis",
        label: "Analysis",
        count: pact.analysis.findings(),
        actions: () => (
          <>
            <findings.Controls />
            <IconButton
              label="Analyse again"
              size="xs"
              tooltipSide="bottom"
              onPress={() => void pact.analysis.analyse()}
            >
              <RefreshCw />
            </IconButton>
          </>
        ),
        content: () => (
          <AnalysisPanel
            analysis={pact.analysis}
            target={pact.compileTarget()}
            file={pact.activePactFile()}
            controls={findings}
            read={(path) => fs.read(path)}
            onGo={playground.goTo}
          />
        ),
      },
    ];
  }

  const editors: readonly DocumentEditor[] = [
    {
      id: "module",
      matches: (id) => pact.pages().has(id),
      label: (id) => {
        const page = pact.pages().get(id);
        return page === undefined
          ? { label: id, icon: <Box /> }
          : {
              label: page.name,
              title: `${page.name} on chain ${String(page.chain)}`,
              icon: <Box />,
            };
      },
      render: (doc) => (
        <ModulePage
          chain={pact.pages().get(doc.id)?.chain ?? 0}
          name={pact.pages().get(doc.id)?.name ?? ""}
          focus={pact.pages().get(doc.id)?.focus}
          focusAt={pact.pages().get(doc.id)?.focusAt ?? 0}
          uri={(() => {
            const page = pact.pages().get(doc.id);
            return page === undefined
              ? ""
              : chainUri(page.chain, page.name);
          })()}
          lsp={client}
          symbols={() => {
            const page = pact.pages().get(doc.id);
            return page === undefined
              ? undefined
              : client.symbols(chainUri(page.chain, page.name));
          }}
          chains={pact.chains()}
          surface={pact.surfaceOf}
          hash={async (at, name) =>
            (await pact.moduleCode(at, name))?.hash
          }
          code={async (at, name) =>
            (await pact.moduleCode(at, name))?.code
          }
          read={pact.readOn}
          revision={pact.revision()}
          rows={async (at, module, table, offset, limit) => {
            if (untrack(pact.target).kind !== "local") {
              return {
                error:
                  "Direct table scans are only available on the local in-browser network; use the module's read functions on remote networks.",
              };
            }
            return pact.session.call("rows", [
              at,
              module,
              table,
              offset,
              limit,
            ]);
          }}
          workspace={() =>
            pact.workspaceCopy(
              untrack(pact.pages).get(doc.id)?.name ?? "",
            )
          }
          planned={pact.plannedFor}
          onOpenSource={(line) => {
            const page = pact.pages().get(doc.id);
            if (page !== undefined)
              pact.openSource(page.chain, page.name, line);
          }}
          onOpenModule={(name) =>
            pact.openPage(
              pact.pages().get(doc.id)?.chain ?? pact.chain(),
              name,
            )
          }
          onOpenChain={(nextChain) => {
            const page = pact.pages().get(doc.id);
            if (page !== undefined) pact.openPage(nextChain, page.name);
          }}
          version={pact.ledger()}
          accounts={pact.signers()}
          account={pact.account()}
          call={pact.callOn}
          peek={(request) => {
            const rt = pact.remoteTargetOf(untrack(pact.target));
            return rt !== undefined
              ? remoteCall(pact.session, pact.activeWallet(), rt, request)
              : pact.session.call("call", [request]);
          }}
          onShowTransaction={pact.showTransaction}
          rerun={pact.pages().get(doc.id)?.rerun}
        />
      ),
    },
    {
      id: "chain",
      matches: (id) => pact.chainDocs().has(id),
      label: (id) => {
        const doc = pact.chainDocs().get(id);
        return {
          label: doc?.name ?? id,
          title: doc === undefined ? id : `${doc.name} on chain ${String(doc.chain)}, read-only`,
          icon: <FileCode />,
        };
      },
      render: (doc) => (
        <MonacoEditor
          label={pact.chainDocs().get(doc.id)?.name ?? doc.id}
          uri={pact.tabUri(doc.id)}
          reveal={doc.reveal()}
          lsp={client}
          value={pact.chainDocs().get(doc.id)?.code ?? ""}
          readOnly
          class={place.fill}
          flush
          lineNumbers
          folding
          minHeight="100%"
          maxHeight="100%"
        />
      ),
    },
  ];

  return (
    <playground.App
      brand={{ mark: <PactMark />, title: "PactBox" }}
      aria-label="PactBox playground"
      views={views}
      panels={panels()}
      editors={editors}
      fileIcon={fileIcon}
      problems={pact.deployProblem()}
      coverage={pact.coverage()}
      onShowCoverage={(node) => pact.showCoverage(node.id)}
      tasks={pact.deploying() ? [{ id: "deploy", label: "Deploying" }] : []}
      languageOf={(id) => (pact.chainDocs().has(id) || pact.pages().has(id) ? "Pact" : undefined)}
      editor={{
        annotations: (path) => pact.gasAnnotations().get(path),
        coverage: (path) => pact.editorCoverage(path),
        onSubmit: pact.run,
        actions: () => (
          <>
            <IconButton
              label="Run script"
              shortcut="⌘↵"
              size="xs"
              tooltipSide="bottom"
              isDisabled={pact.entry() === undefined}
              onPress={pact.run}
            >
              <Play />
            </IconButton>
            <IconButton
              label="Profile gas"
              shortcut="⇧⌘G"
              size="xs"
              tooltipSide="bottom"
              isDisabled={pact.entry() === undefined}
              onPress={pact.profileGas}
            >
              <Flame />
            </IconButton>
          </>
        ),
      }}
      barStart={
        <TargetPicker target={pact.compileTarget()} onSelect={pact.setCompileTarget} />
      }
      barEnd={
        <>
            <NetworkPicker
              target={pact.target()}
              chains={pact.chains()}
              chain={pact.chain()}
              localChainCount={pact.localChainCount()}
              localSource={pact.networkSource()}
              publicNetworks={pact.publicNetworks()}
              customNodes={pact.customNodes()}
              onSelectTarget={pact.selectTarget}
              onSelectChain={pact.selectChain}
              onCustomNode={() => void pact.chooseCustom()}
            />
            <WalletPicker
              wallet={pact.wallet}
              accounts={pact.isDevTarget() ? pact.accounts() : []}
              activeAccount={pact.account()}
              chains={pact.chains()}
              chain={pact.chain()}
              networkId={pact.activeNetworkId()}
              version={pact.ledger()}
              balances={pact.balancesOf}
              total={(values) => pact.session.call("sumDecimals", [[...values]])}
              canFund={pact.faucetFn() !== undefined}
              onFund={(account) => {
                setFundAccount(account);
                playground.layout()?.showView("wallet");
                setFundOpen(true);
              }}
              onSelectAccount={pact.selectAccount}
              onOpenWalletPanel={() => playground.layout()?.showView("wallet")}
              connectedApps={pact.connectedApps()}
              allowExternalWallet={pact.target().kind !== "local"}
              externalSession={pact.activeExternalSession()}
              onConnectExternal={pact.connectExternal}
              onDisconnectExternal={pact.disconnectExternal}
            />
        </>
      }
      statusEnd={
        <StatusBarItem
          label={`Analysis of ${pact.activePactFile() ?? "the workspace"}: ${String(pact.analysis.findings())} findings. Show the Analysis panel`}
          onPress={() => playground.layout()?.showPanel("analysis")}
        >
          <Shield aria-hidden="true" />
          {String(pact.analysis.findings())}
        </StatusBarItem>
      }
      statusStart={
                <Show
                  when={pact.chains().length > 0}
                  fallback={
                    <StatusBarItem label="Starting the local network">
                      <Network aria-hidden="true" />
                      Starting network…
                    </StatusBarItem>
                  }
                >
                  <StatusBarItem
                    tone={targetTone(pact.target(), pact.publicNetworks())}
                    label={`Network ${pact.shortNetworkLabel()}, chain ${String(pact.chain())}: choose another`}
                    onPress={() => void pact.chooseNetwork()}
                  >
                    {`${pact.shortNetworkLabel()} · chain ${String(pact.chain())}`}
                  </StatusBarItem>
                  <Show when={pact.account()}>
                    {(name) => (
                      <StatusBarItem
                        label={`Signer ${name()}: choose another`}
                        priority="low"
                        onPress={() => void pact.chooseAccount()}
                      >
                        <WalletIcon aria-hidden="true" />
                        {name()}
                      </StatusBarItem>
                    )}
                  </Show>
                </Show>
      }
    />
  );
}

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      <Playground />
    </ArcProvider>
  );
}
