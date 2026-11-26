import {
  ArcProvider,
  Button,
  CommandMenu,
  FileExplorer,
  Heading,
  Inline,
  NativeSelect,
  NativeSelectOption,
  type Problem,
  ProblemsPanel,
  Repl,
  type ReplHandle,
  type ReplOutput,
  ResponsiveTabs,
  ShareDialog,
  type SourceLocation,
  StatusBar,
  type StatusCursor,
  type TabItem,
  type TestNode,
  TestResults,
  Text,
  ThemeToggle,
  Toolbar,
  ToolbarSeparator,
  type VirtualFsEntry,
  Workbench,
  nameOf,
  problemCounts,
  toast,
  useCommands,
  virtualFs,
} from "@barqjs/arc";
import {
  CodeEditor,
  EditorTabs,
  findReferences,
  formatCode,
  languageClient,
  portTransport,
} from "@barqjs/arc/code";
import { place } from "@barqjs/arc/style";
import { type Child, For, createMemo, createSignal, onCleanup, onSettled } from "@barqjs/core";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FileTerminal } from "@barqjs/lucide/icons/file-terminal";
import { FileText } from "@barqjs/lucide/icons/file-text";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Folder } from "@barqjs/lucide/icons/folder";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Play } from "@barqjs/lucide/icons/play";
import { Share2 } from "@barqjs/lucide/icons/share-2";
import { WandSparkles } from "@barqjs/lucide/icons/wand-sparkles";
import { readUrlState } from "@barqjs/primitives/url-state";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";
import { EditorView } from "@codemirror/view";

import { EXAMPLES } from "./examples/index.ts";
import { registerPact } from "./pact/language.ts";
import type { RunResult, SourceSpan } from "./pact/protocol.ts";
import { Session, SessionStopped } from "./pact/session.ts";
import {
  ROOT_URI,
  SHARE_KEY,
  exampleTree,
  filesOf,
  isShared,
  pathOf,
  uriOf,
} from "./pact/workspace.ts";

const SEVERITIES = ["error", "warning", "info", "hint"] as const;

/** An editor's chrome: small corners and 13px interface text, as an IDE sets them. */
const THEME = {
  base: "neutral",
  accent: "blue",
  radius: "0.375rem",
  tokens: { light: { "text-sm": "0.8125rem", "text-sm--line-height": "calc(1.125 / 0.8125)" } },
} as const;

/** The server's settings: a browser has no SMT solver, so no Verify lens. */
const SERVER_SETTINGS = { codeLens: { verify: false } };

function fileIcon(entry: VirtualFsEntry, expanded: boolean): Child {
  if (entry.kind === "folder") return expanded ? <FolderOpen /> : <Folder />;
  if (entry.path.endsWith(".repl")) return <FileTerminal />;
  if (entry.path.endsWith(".pact")) return <FileCode />;
  return <FileText />;
}

type Bottom = "console" | "problems" | "tests";

function isPosition(value: unknown): value is { line: number; character: number } {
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
    kind: line.channel === "print" ? "stdout" : "result",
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
        location: run.errorSpan === null ? undefined : locationOf(run.errorSpan),
      },
      location: run.errorSpan === null ? undefined : locationOf(run.errorSpan),
    });
  }
  return { id: path, name: path, location: { uri: uriOf(path), line: 1 }, children };
}

function Playground() {
  const session = new Session();
  registerPact(async () =>
    (await session.call("builtinPages", [])).map(([name]) => name),
  );

  const first = EXAMPLES[0]!;
  const fs = virtualFs(exampleTree(first.id));
  const [example, setExample] = createSignal(first.id);
  const [open, setOpen] = createSignal<string[]>([first.entry]);
  const [active, setActive] = createSignal<string | undefined>(first.entry);
  const [bottom, setBottom] = createSignal<Bottom>("console");
  const [tests, setTests] = createSignal<TestNode[]>([]);
  const [running, setRunning] = createSignal(false);
  const [cursor, setCursor] = createSignal<StatusCursor>({ line: 1, column: 1 });
  const [sharing, setSharing] = createSignal(false);
  const views = new Map<string, EditorView>();
  /** What to do with a file's editor once it is up, for a lens that opens another file. */
  const awaiting = new Map<string, (view: EditorView) => void>();
  let repl: ReplHandle | undefined;

  const client = languageClient({
    transport: () =>
      portTransport(new Worker(new URL("./worker/lsp.worker.ts", import.meta.url), { type: "module" })),
    rootUri: ROOT_URI,
    languageId: "pact",
    onNavigate: (uri) => show(pathOf(uri)),
    onEdit: (uri, text) => fs.write(pathOf(uri), text),
    onMessage: (message) => toast(message.message),
    onCommand: lensCommand,
    initializationOptions: { pact: SERVER_SETTINGS },
    configuration: (section) => (section === "pact" ? SERVER_SETTINGS : null),
  });

  /**
   * The server's lenses name commands its editor runs: Run goes to this
   * page's session, so its output reaches the console and the tests, and a
   * reference count opens the references panel.
   */
  function lensCommand(command: { command: string; arguments?: unknown[] }): boolean {
    const [uri, at] = command.arguments ?? [];
    if (typeof uri !== "string") return false;
    if (command.command === "pact.run") {
      runScript(pathOf(uri), typeof at === "number" ? at : undefined);
      return true;
    }
    if (command.command === "pact.showReferences" && isPosition(at)) {
      withEditor(pathOf(uri), (view) => {
        const line = view.state.doc.line(Math.min(at.line + 1, view.state.doc.lines));
        view.dispatch({
          selection: { anchor: Math.min(line.from + at.character, line.to) },
          scrollIntoView: true,
        });
        view.focus();
        findReferences(view);
      });
      return true;
    }
    return false;
  }

  function withEditor(path: string, act: (view: EditorView) => void): void {
    show(path);
    const view = views.get(path);
    if (view === undefined) awaiting.set(path, act);
    else act(view);
  }

  /** Every file is open in the server, shown or not, so `load` and names resolve across them. */
  function syncServer(): void {
    for (const path of fs.files()) client.open(uriOf(path), fs.read(path) ?? "");
  }

  const stopWatching = fs.onChange((change) => {
    if (change.kind === "write" || change.kind === "create") {
      const text = fs.read(change.path);
      if (text !== undefined) client.update(uriOf(change.path), text);
    } else if (change.kind === "remove") {
      client.close(uriOf(change.path));
    } else {
      syncServer();
    }
  });

  onSettled(() => {
    syncServer();
    void readUrlState<unknown>({ key: SHARE_KEY }).then((shared) => {
      if (!isShared(shared)) return;
      load(shared.tree, shared.active);
    });
    return () => {
      stopWatching();
      client.dispose();
      session.dispose();
    };
  });
  onCleanup(() => views.clear());

  function load(tree: Parameters<typeof fs.load>[0], entry: string): void {
    for (const path of fs.files()) client.close(uriOf(path));
    fs.load(tree);
    syncServer();
    const shown = fs.exists(entry) ? [entry] : fs.files().slice(0, 1);
    setOpen(shown);
    setActive(shown[0]);
    setTests([]);
  }

  function show(path: string): void {
    if (fs.entry(path)?.kind !== "file") return;
    if (!open().includes(path)) setOpen([...open(), path]);
    setActive(path);
  }

  function retarget(from: string, to: string): void {
    const moved = (path: string): string =>
      path === from || path.startsWith(`${from}/`) ? to + path.slice(from.length) : path;
    setOpen(open().map(moved));
    const current = active();
    if (current !== undefined) setActive(moved(current));
  }

  function forget(gone: string): void {
    const kept = (path: string): boolean => path !== gone && !path.startsWith(`${gone}/`);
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
      toast("Nothing to run", { description: "Add a .repl script to the workspace." });
      return;
    }
    runScript(path);
  }

  /** Runs a script, or with a zero-based `line` the transaction or test there after its setup. */
  function runScript(path: string, line?: number): void {
    setBottom("console");
    void guarded(async () => {
      await session.call("setFiles", [filesOf(fs)]);
      const result =
        line === undefined
          ? await session.call("runScript", [path])
          : await session.call("runUnit", [path, line]);
      const what = line === undefined ? path : `${path}:${String(line + 1)}`;
      repl?.print({ kind: "info", text: `Ran ${what}` }, ...outputsOf(result));
      setTests([testNode(path, result), ...tests().filter((node) => node.id !== path)]);
    });
  }

  function runTests(paths: readonly string[]): void {
    setBottom("tests");
    setRunning(true);
    setTests(
      paths.map((path) => ({
        id: path,
        name: path,
        status: "running",
        location: { uri: uriOf(path), line: 1 },
      })),
    );
    void guarded(async () => {
      await session.call("setFiles", [filesOf(fs)]);
      const nodes: TestNode[] = [];
      for (const path of paths) {
        nodes.push(testNode(path, await session.call("runScript", [path])));
        setTests([...nodes, ...tests().slice(nodes.length)]);
      }
    }).finally(() => setRunning(false));
  }

  function scripts(): string[] {
    return fs.files().filter((path) => path.endsWith(".repl"));
  }

  function fileOfTest(id: string): string {
    const at = id.indexOf("#");
    return at === -1 ? id : id.slice(0, at);
  }

  function evaluate(code: string, signal: AbortSignal): Promise<ReplOutput[]> {
    const stop = (): void => session.stop();
    signal.addEventListener("abort", stop, { once: true });
    return guarded(async () => {
      await session.call("setFiles", [filesOf(fs)]);
      const result = await session.call("eval", [code]);
      const failed = result.tests.filter((t) => !t.passed);
      return [
        ...outputsOf(result),
        ...failed.map((t): ReplOutput => ({ kind: "error", text: `FAIL ${t.name}: ${t.message ?? ""}` })),
      ];
    }).then((outputs) => {
      signal.removeEventListener("abort", stop);
      return outputs ?? [];
    });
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
    const view = path === undefined ? undefined : views.get(path);
    if (view !== undefined) formatCode(view);
  }

  function chooseExample(event: Event): void {
    const id = (event.currentTarget as HTMLSelectElement).value;
    setExample(id);
    const chosen = EXAMPLES.find((e) => e.id === id) ?? first;
    load(exampleTree(id), chosen.entry);
  }

  const problems = createMemo<Problem[]>(() =>
    client.diagnostics().flatMap((file) =>
      file.diagnostics.map((one, at) => ({
        id: `${file.uri}#${String(at)}`,
        severity: SEVERITIES[(one.severity ?? 1) - 1] ?? "error",
        message: typeof one.message === "string" ? one.message : one.message.value,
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
  );

  function goTo(location: SourceLocation): void {
    const line = location.line - 1;
    const character = (location.column ?? 1) - 1;
    client.navigate(location.uri, {
      start: { line, character },
      end: { line: (location.endLine ?? location.line) - 1, character: (location.endColumn ?? location.column ?? 1) - 1 },
    });
  }

  useCommands(() => [
    {
      heading: "Workspace",
      actions: [
        { label: "Run the script", keys: "mod+enter", onSelect: run },
        { label: "Run every test", keys: "mod+shift+t", onSelect: () => runTests(scripts()) },
        { label: "Format the file", keys: "mod+s", onSelect: format },
        { label: "Share the workspace", keys: "mod+shift+s", onSelect: () => setSharing(true) },
        { label: "New file", keys: "mod+alt+n", onSelect: newFile },
        {
          label: "Focus the REPL",
          keys: "mod+`",
          onSelect: () => {
            setBottom("console");
            repl?.focus();
          },
        },
      ],
    },
    {
      heading: "Go to",
      actions: [
        { label: "Console", keys: "g c", onSelect: () => setBottom("console") },
        { label: "Problems", keys: "g p", onSelect: () => setBottom("problems") },
        { label: "Tests", keys: "g t", onSelect: () => setBottom("tests") },
      ],
    },
    {
      heading: "Examples",
      actions: EXAMPLES.map((e) => ({
        label: `Open the ${e.title} example`,
        onSelect: () => {
          setExample(e.id);
          load(exampleTree(e.id), e.entry);
        },
      })),
    },
  ]);

  function tabs(): TabItem[] {
    return open().map((path) => ({ id: path, label: nameOf(path), title: path }));
  }

  const trackCursor = EditorView.updateListener.of((update) => {
    if (!update.selectionSet && !update.focusChanged) return;
    const head = update.state.selection.main;
    const line = update.state.doc.lineAt(head.head);
    setCursor({ line: line.number, column: head.head - line.from + 1, selected: head.to - head.from });
  });

  return (
    <>
      <CommandMenu bindKeys />
      <Workbench
        fill="viewport"
        aria-label="Pact playground"
        bar={
          <Inline gap={3} justify="between">
            <Inline gap={3}>
              <Heading level={1} size="sm">
                Pact playground
              </Heading>
              <NativeSelect aria-label="Example" size="sm" value={example()} onChange={chooseExample}>
                <For each={EXAMPLES}>
                  {(e) => <NativeSelectOption value={e.id}>{e.title}</NativeSelectOption>}
                </For>
              </NativeSelect>
            </Inline>
            <Toolbar aria-label="Workspace">
              <Button size="sm" onPress={run}>
                <Play aria-hidden="true" />
                Run
              </Button>
              <Button size="sm" variant="outline" onPress={() => runTests(scripts())} disabled={running()}>
                <FlaskConical aria-hidden="true" />
                Run tests
              </Button>
              <ToolbarSeparator />
              <Button size="sm" variant="ghost" onPress={format}>
                <WandSparkles aria-hidden="true" />
                Format
              </Button>
              <ShareDialog
                state={{ tree: fs.toJSON(), active: active() ?? "" }}
                stateKey={SHARE_KEY}
                open={sharing()}
                onOpenChange={setSharing}
                trigger={
                  <Button size="sm" variant="ghost">
                    <Share2 aria-hidden="true" />
                    Share
                  </Button>
                }
              />
              <ToolbarSeparator />
              <ThemeToggle size="icon-sm" />
            </Toolbar>
          </Inline>
        }
        status={
          <StatusBar
            language="Pact"
            cursor={cursor()}
            problems={problemCounts(problems())}
            onProblemsClick={() => setBottom("problems")}
            tasks={[
              ...client.progress().map((task) => ({
                id: String(task.token),
                label: task.title,
                progress: task.percentage === undefined ? undefined : task.percentage / 100,
              })),
              ...(running() ? [{ id: "tests", label: "Running the tests" }] : []),
            ]}
          />
        }
      >
        <ResizablePanelGroup orientation="horizontal" autoSaveId="pact-playground">
          <ResizablePanel id="files" defaultSize={18} minSize="10rem">
            <FileExplorer
              fs={fs}
              title="Workspace"
              icon={fileIcon}
              activePath={active()}
              onOpen={show}
              onMove={retarget}
              onDelete={forget}
            />
          </ResizablePanel>
          <ResizableHandle />
          <ResizablePanel id="main" defaultSize={82}>
            <ResizablePanelGroup orientation="vertical" autoSaveId="pact-playground-main">
              <ResizablePanel id="editor" defaultSize={62} minSize={20}>
                <EditorTabs
                  aria-label="Open files"
                  items={tabs()}
                  selectedKey={active()}
                  onSelectionChange={setActive}
                  onClose={(ids) => {
                    const left = open().filter((path) => !ids.includes(path));
                    setOpen(left);
                    if (ids.includes(active() ?? "")) setActive(left[0]);
                  }}
                  onReorder={setOpen}
                  empty={<Text color="muted">Open a file from the workspace.</Text>}
                >
                  {(tab) => (
                    <CodeEditor
                      label={tab.title ?? tab.label}
                      language="pact"
                      value={fs.read(tab.id) ?? ""}
                      onChange={(text) => fs.write(tab.id, text)}
                      onSubmit={run}
                      onView={(view) => {
                        views.set(tab.id, view);
                        const act = awaiting.get(tab.id);
                        awaiting.delete(tab.id);
                        act?.(view);
                        return () => views.delete(tab.id);
                      }}
                      extensions={[client.document(uriOf(tab.id)), trackCursor]}
                      class={place.fill}
                      flush
                      lineNumbers
                      folding
                      minHeight="100%"
                      maxHeight="100%"
                    />
                  )}
                </EditorTabs>
              </ResizablePanel>
              <ResizableHandle />
              <ResizablePanel id="panel" defaultSize={38} minSize={15}>
                <ResponsiveTabs
                  aria-label="Panels"
                  keepMounted
                  fill
                  selectedKey={bottom()}
                  onSelectionChange={(id) => setBottom(id as Bottom)}
                  items={[
                    { id: "console", label: "Console" },
                    { id: "problems", label: "Problems", count: problems().length },
                    { id: "tests", label: "Tests" },
                  ]}
                >
                  {(tab) =>
                    tab.id === "console" ? (
                      <Repl
                        aria-label="Pact REPL"
                        fill
                        flush
                        storageKey="pact-playground-repl"
                        placeholder="Forms run against what the last script left. Mod+Enter in the editor runs the script."
                        handle={(given) => {
                          repl = given;
                        }}
                        onSubmit={evaluate}
                      />
                    ) : tab.id === "problems" ? (
                      <ProblemsPanel flush problems={problems()} onSelect={goTo} />
                    ) : (
                      <TestResults
                        flush
                        tests={tests()}
                        running={running()}
                        onRun={(id) => runTests([fileOfTest(id)])}
                        onRunAll={() => runTests(scripts())}
                        onRerunFailed={(ids) => runTests([...new Set(ids.map(fileOfTest))])}
                        onStop={() => {
                          session.stop();
                          setRunning(false);
                        }}
                        onSelect={goTo}
                      />
                    )
                  }
                </ResponsiveTabs>
              </ResizablePanel>
            </ResizablePanelGroup>
          </ResizablePanel>
        </ResizablePanelGroup>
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
