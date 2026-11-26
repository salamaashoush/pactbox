import {
  ArcProvider,
  Button,
  ConsoleLogView,
  Heading,
  Inline,
  type LogEntry,
  NativeSelect,
  NativeSelectOption,
  ResponsiveTabs,
  ThemeToggle,
  Toolbar,
  ToolbarSeparator,
  toast,
} from "@barqjs/arc";
import { CodeEditor } from "@barqjs/arc/code";
import { For, createSignal, createStore, onCleanup, onSettled } from "@barqjs/core";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@barqjs/ui/resizable";

import { EXAMPLES } from "./examples/index.ts";
import "./pact/language.ts";
import type { RunResult } from "./pact/protocol.ts";
import { Session, SessionStopped } from "./pact/session.ts";
import { type Workspace, exampleWorkspace, share, sharedWorkspace } from "./pact/workspace.ts";
import { editorPanel, main, shell, topBar } from "./styles.ts";

function location(span: { source: string; start: { line: number } }): string {
  return `${span.source}:${span.start.line + 1}`;
}

/** A run's lines in the order the session produced them, then its tests. */
function entries(run: RunResult, label: string): LogEntry[] {
  const lines: LogEntry[] = [{ level: "debug", source: "playground", text: label }];
  for (const line of run.output) {
    lines.push({
      level: line.channel === "print" ? "log" : "info",
      source: location(line.span),
      text: line.text,
    });
  }
  for (const test of run.tests) {
    lines.push({
      level: test.passed ? "info" : "error",
      source: location(test.span),
      text: test.passed ? `PASS ${test.name}` : `FAIL ${test.name}: ${test.message ?? ""}`,
    });
  }
  if (run.error !== null) {
    lines.push({ level: "error", source: run.errorSpan ? location(run.errorSpan) : "pact", text: run.error });
  }
  return lines;
}

export function App() {
  const session = new Session();
  onCleanup(() => session.dispose());

  const [workspace, setWorkspace] = createStore<Workspace>(exampleWorkspace(EXAMPLES[0]!.id));
  const [example, setExample] = createSignal(EXAMPLES[0]!.id);
  const [log, setLog] = createSignal<LogEntry[]>([]);
  const [busy, setBusy] = createSignal(false);

  function append(lines: LogEntry[]): void {
    setLog((previous) => [...previous, ...lines]);
  }

  function open(next: Workspace): void {
    setWorkspace((draft) => {
      draft.files = next.files;
      draft.active = next.active;
      draft.entry = next.entry;
    });
  }

  onSettled(() => {
    void sharedWorkspace().then((shared) => {
      if (shared !== undefined) open(shared);
    });
  });

  async function guarded(task: () => Promise<void>): Promise<void> {
    setBusy(true);
    try {
      await task();
    } catch (error) {
      const stopped = error instanceof SessionStopped;
      append([
        {
          level: "error",
          source: "playground",
          text: stopped ? `Stopped: ${error.message}. The session started over.` : String(error),
        },
      ]);
    } finally {
      setBusy(false);
    }
  }

  function run(): void {
    void guarded(async () => {
      await session.call("setFiles", [{ ...workspace.files }]);
      const result = await session.call("runScript", [workspace.entry]);
      append(entries(result, `Run ${workspace.entry}`));
    });
  }

  function runTests(): void {
    void guarded(async () => {
      await session.call("setFiles", [{ ...workspace.files }]);
      let passed = 0;
      let failed = 0;
      for (const path of Object.keys(workspace.files).filter((p) => p.endsWith(".repl"))) {
        const result = await session.call("runScript", [path]);
        passed += result.tests.filter((t) => t.passed).length;
        failed += result.tests.filter((t) => !t.passed).length + (result.ok ? 0 : 1);
        append(entries({ ...result, output: [] }, `Test ${path}`));
      }
      append([
        {
          level: failed === 0 ? "info" : "error",
          source: "playground",
          text: `${passed} passed, ${failed} failed`,
        },
      ]);
    });
  }

  function format(): void {
    void guarded(async () => {
      const path = workspace.active;
      const formatted = await session.call("format", [workspace.files[path] ?? "", path.endsWith(".repl"), 100]);
      if ("text" in formatted) {
        setWorkspace((draft) => {
          draft.files[path] = formatted.text;
        });
      } else {
        append([
          {
            level: "error",
            source: `${path}:${formatted.line + 1}`,
            text: `Not formatted: ${formatted.error}`,
          },
        ]);
      }
    });
  }

  function shareLink(): void {
    void guarded(async () => {
      const link = await share({ ...workspace, files: { ...workspace.files } });
      await navigator.clipboard.writeText(link);
      toast("Link copied", { description: "The link holds every file of this workspace." });
    });
  }

  function chooseExample(event: Event): void {
    const id = (event.currentTarget as HTMLSelectElement).value;
    setExample(id);
    open(exampleWorkspace(id));
  }

  return (
    <ArcProvider theme={{ base: "neutral", accent: "blue" }}>
      <div class={shell}>
        <header class={topBar}>
          <Inline gap={3} justify="between">
            <Inline gap={3}>
              <Heading level={1} size="md">
                Pact playground
              </Heading>
              <NativeSelect aria-label="Example" value={example()} onChange={chooseExample}>
                <For each={EXAMPLES}>
                  {(e) => <NativeSelectOption value={e.id}>{e.title}</NativeSelectOption>}
                </For>
              </NativeSelect>
            </Inline>
            <Toolbar aria-label="Workspace">
              <Button onPress={run} disabled={busy()}>
                Run
              </Button>
              <Button variant="outline" onPress={runTests} disabled={busy()}>
                Run tests
              </Button>
              <ToolbarSeparator />
              <Button variant="ghost" onPress={format} disabled={busy()}>
                Format
              </Button>
              <Button variant="ghost" onPress={shareLink}>
                Share
              </Button>
              <Button variant="ghost" onPress={() => setLog([])}>
                Clear
              </Button>
              <ThemeToggle />
            </Toolbar>
          </Inline>
        </header>
        <main class={main}>
          <ResizablePanelGroup orientation="horizontal" autoSaveId="pact-playground">
            <ResizablePanel defaultSize={58} minSize={25}>
              <div class={editorPanel}>
                <ResponsiveTabs
                  aria-label="Files"
                  overflow="scroll"
                  items={Object.keys(workspace.files).map((path) => ({ id: path, label: path }))}
                  selectedKey={workspace.active}
                  onSelectionChange={(id) =>
                    setWorkspace((draft) => {
                      draft.active = id;
                    })
                  }
                >
                  {(tab) => (
                    <CodeEditor
                      label={tab.id}
                      language="pact"
                      value={workspace.files[tab.id] ?? ""}
                      onChange={(text) =>
                        setWorkspace((draft) => {
                          draft.files[tab.id] = text;
                        })
                      }
                      onSubmit={run}
                      lineNumbers
                      minHeight="100%"
                    />
                  )}
                </ResponsiveTabs>
              </div>
            </ResizablePanel>
            <ResizableHandle withHandle />
            <ResizablePanel minSize={20}>
              <ConsoleLogView aria-label="Output" entries={log()} live={busy()} timestamps="none" height="100%" />
            </ResizablePanel>
          </ResizablePanelGroup>
        </main>
      </div>
    </ArcProvider>
  );
}
