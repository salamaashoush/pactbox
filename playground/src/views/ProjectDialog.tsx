import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  FileDropZone,
  IconButton,
  Inline,
  InlineAlert,
  Stack,
  Text,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { Download } from "@barqjs/lucide/icons/download";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FolderInput } from "@barqjs/lucide/icons/folder-input";
import { FolderOpen } from "@barqjs/lucide/icons/folder-open";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Plus } from "@barqjs/lucide/icons/plus";
import { Save } from "@barqjs/lucide/icons/save";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { toast } from "@barqjs/ui/sonner";

import { EXAMPLES } from "../examples/index.ts";
import {
  type SavedProject,
  deleteSavedProject,
  exportProjectZip,
  importLocalFiles,
  listSavedProjects,
} from "../pact/projects.ts";
import type { Files, ScaffoldOptions } from "../pact/protocol.ts";

export interface ProjectTemplate {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  readonly badge: string;
  readonly options: ScaffoldOptions;
}

export const PROJECT_TEMPLATES: readonly ProjectTemplate[] = [
  {
    id: "react-vite",
    label: "React + Vite dApp",
    description: "Pact 5 contract, typed TS client, WalletRegistry, and interactive React 19 UI.",
    badge: "Live preview",
    options: { kind: "app", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "react-rsbuild",
    label: "React + Rsbuild dApp",
    description: "Pact 5 contract + React 19 UI configured for Rsbuild & Rstest.",
    badge: "Live preview",
    options: { kind: "app", framework: "react", bundler: "rsbuild", testRunner: "rstest" },
  },
  {
    id: "next",
    label: "Next.js App Router dApp",
    description: "Pact 5 contract + Next.js 15 App Router client with Dev Wallet overlay.",
    badge: "Live preview",
    options: { kind: "app", framework: "next", testRunner: "vitest" },
  },
  {
    id: "vanilla-vite",
    label: "Vanilla TypeScript dApp",
    description: "Zero-framework TypeScript dApp using @pact-toolbox/wasm and WalletRegistry.",
    badge: "Live preview",
    options: { kind: "app", framework: "vanilla", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "contracts",
    label: "Pact 5 Contracts",
    description: "Clean contracts-only project with pact.toml, .pact module, and .repl test.",
    badge: "Pact only",
    options: { kind: "contracts" },
  },
];

export interface ProjectDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly initialTab?: "new" | "saved" | "transfer";
  readonly currentName: string;
  readonly currentFiles: () => Files;
  readonly onCreateTemplate: (name: string, template: ProjectTemplate) => Promise<void>;
  readonly onOpenExample: (id: string) => void;
  readonly onOpenSaved: (project: SavedProject) => void;
  readonly onSaveCurrent: (name?: string) => Promise<void>;
  readonly onImportFiles: (name: string, files: Files) => void;
}

const ui = layer("playground-projects");
const s = {
  content: ui({
    maxInlineSize: "38rem",
    inlineSize: "min(38rem, calc(100vw - 2rem))",
  }),
  tabs: ui({
    display: "flex",
    gap: "calc(var(--spacing) * 1)",
    borderBlockEnd: "1px solid var(--border)",
    paddingBlockEnd: "calc(var(--spacing) * 2)",
  }),
  tab: ui({
    background: "transparent",
    border: "1px solid transparent",
    borderRadius: "var(--radius-sm)",
    padding: "calc(var(--spacing) * 1) calc(var(--spacing) * 2.5)",
    fontSize: "var(--text-sm)",
    fontWeight: 500,
    color: "var(--muted-foreground)",
    cursor: "pointer",
    "&:hover": {
      color: "var(--foreground)",
      backgroundColor: "var(--sunken)",
    },
  }),
  tabActive: ui({
    backgroundColor: "var(--sunken)",
    borderColor: "var(--border)",
    color: "var(--foreground)",
  }),
  nameRow: ui({
    display: "flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 2)",
  }),
  input: ui({
    flex: "1 1 0",
    padding: "calc(var(--spacing) * 1.5) calc(var(--spacing) * 2)",
    fontSize: "var(--text-sm)",
    color: "var(--foreground)",
    backgroundColor: "var(--background)",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-sm)",
    outline: "none",
    "&:focus": {
      borderColor: "var(--primary)",
    },
  }),
  grid: ui({
    display: "grid",
    gridTemplateColumns: "repeat(auto-fill, minmax(15.5rem, 1fr))",
    gap: "calc(var(--spacing) * 2)",
  }),
  card: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 1)",
    padding: "calc(var(--spacing) * 2.5)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
    textAlign: "start",
    cursor: "pointer",
    color: "inherit",
    font: "inherit",
    transition: "border-color 120ms ease, background-color 120ms ease",
    "&:hover": {
      borderColor: "var(--primary)",
      backgroundColor: "color-mix(in oklab, var(--primary) 6%, var(--sunken))",
    },
    "&:disabled": {
      opacity: 0.6,
      cursor: "wait",
    },
  }),
  cardHead: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 1.5)",
  }),
  cardTitle: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 1.5)",
    fontSize: "var(--text-sm)",
    fontWeight: 600,
    color: "var(--foreground)",
  }),
  badge: ui({
    fontSize: "0.6875rem",
    fontWeight: 500,
    padding: "0.0625rem 0.4375rem",
    borderRadius: "9999px",
    border: "1px solid var(--border)",
    backgroundColor: "var(--background)",
    color: "var(--muted-foreground)",
    whiteSpace: "nowrap",
  }),
  badgeLive: ui({
    borderColor: "color-mix(in oklab, var(--primary) 45%, transparent)",
    backgroundColor: "color-mix(in oklab, var(--primary) 12%, transparent)",
    color: "var(--primary)",
  }),
  cardDesc: ui({
    fontSize: "0.75rem",
    lineHeight: 1.4,
    color: "var(--muted-foreground)",
  }),
  sectionLabel: ui({
    fontSize: "0.6875rem",
    fontWeight: 600,
    letterSpacing: "0.05em",
    textTransform: "uppercase",
    color: "var(--muted-foreground)",
  }),
  savedList: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 1.5)",
    maxBlockSize: "18rem",
    overflowY: "auto",
  }),
  savedRow: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 2) calc(var(--spacing) * 2.5)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
  }),
  transferCard: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 3)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
  }),
};

export function ProjectDialog(props: ProjectDialogProps) {
  const [tab, setTab] = createSignal<"new" | "saved" | "transfer">(props.initialTab ?? "new");
  const [projectName, setProjectName] = createSignal("hello-dapp");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [saved, setSaved] = createSignal<readonly SavedProject[]>([]);
  let folderInput: HTMLInputElement | undefined;
  let filesInput: HTMLInputElement | undefined;

  async function refreshSaved(): Promise<void> {
    setSaved(await listSavedProjects());
  }

  createEffect(
    () => [props.open, props.initialTab] as const,
    ([isOpen, initial]) => {
      if (!isOpen) return;
      setError(null);
      if (initial) setTab(initial);
      void refreshSaved();
    },
  );

  async function createFromTemplate(tpl: ProjectTemplate): Promise<void> {
    const clean = projectName().trim() || "hello-dapp";
    if (!/^[A-Za-z][A-Za-z0-9_-]*$/.test(clean)) {
      setError("Project name must start with a letter and use only letters, digits, '-' or '_'.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await props.onCreateTemplate(clean, tpl);
      props.onOpenChange(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleImport(list: FileList | readonly File[]): Promise<void> {
    setError(null);
    setBusy(true);
    try {
      const files = await importLocalFiles(list);
      const firstFile = Array.from(list)[0];
      const base =
        firstFile?.name.replace(/\.zip$/i, "").replace(/[^A-Za-z0-9_-]+/g, "-") || "imported-project";
      props.onImportFiles(base, files);
      toast.success(`Imported ${String(Object.keys(files).length)} files`);
      props.onOpenChange(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function removeSaved(id: string): Promise<void> {
    await deleteSavedProject(id);
    await refreshSaved();
  }

  async function saveNow(): Promise<void> {
    await props.onSaveCurrent();
    await refreshSaved();
    toast.success(`Saved "${props.currentName}"`);
  }

  return (
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent aria-label="Projects and templates" class={s.content}>
        <DialogHeader>
          <DialogTitle>Projects &amp; templates</DialogTitle>
          <DialogDescription>
            Scaffold full create-pact-toolbox-app templates, switch saved workspaces, or import and export ZIP archives.
          </DialogDescription>
        </DialogHeader>

        <Stack gap={3}>
          <div class={s.tabs} role="tablist" aria-label="Project sections">
            <button
              type="button"
              role="tab"
              aria-selected={tab() === "new"}
              class={tab() === "new" ? `${s.tab} ${s.tabActive}` : s.tab}
              onClick={() => setTab("new")}
            >
              New project
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab() === "saved"}
              class={tab() === "saved" ? `${s.tab} ${s.tabActive}` : s.tab}
              onClick={() => setTab("saved")}
            >
              {`Saved (${String(saved().length)})`}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab() === "transfer"}
              class={tab() === "transfer" ? `${s.tab} ${s.tabActive}` : s.tab}
              onClick={() => setTab("transfer")}
            >
              Import / Export
            </button>
          </div>

          <Show when={error()}>
            {(msg) => <InlineAlert tone="danger">{msg()}</InlineAlert>}
          </Show>

          <Show when={tab() === "new"}>
            <Stack gap={2.5}>
              <div class={s.nameRow}>
                <Text as="label" size="xs" color="muted" for="playground-project-name">
                  Project name
                </Text>
                <input
                  id="playground-project-name"
                  class={s.input}
                  value={projectName()}
                  onInput={(e) => setProjectName(e.currentTarget.value)}
                  placeholder="hello-dapp"
                />
              </div>

              <span class={s.sectionLabel}>create-pact-toolbox-app templates</span>
              <div class={s.grid}>
                <For each={PROJECT_TEMPLATES}>
                  {(tpl) => (
                    <button
                      type="button"
                      class={s.card}
                      disabled={busy()}
                      onClick={() => void createFromTemplate(tpl)}
                    >
                      <div class={s.cardHead}>
                        <span class={s.cardTitle}>
                          {tpl.options.kind === "app" ? (
                            <Globe size={14} aria-hidden="true" />
                          ) : (
                            <FileCode size={14} aria-hidden="true" />
                          )}
                          {tpl.label}
                        </span>
                        <span
                          class={
                            tpl.options.kind === "app"
                              ? `${s.badge} ${s.badgeLive}`
                              : s.badge
                          }
                        >
                          {tpl.badge}
                        </span>
                      </div>
                      <span class={s.cardDesc}>{tpl.description}</span>
                    </button>
                  )}
                </For>
              </div>

              <span class={s.sectionLabel}>Built-in Pact examples</span>
              <Inline gap={1.5}>
                <For each={EXAMPLES}>
                  {(ex) => (
                    <Button
                      size="xs"
                      variant="outline"
                      onPress={() => {
                        props.onOpenExample(ex.id);
                        props.onOpenChange(false);
                      }}
                    >
                      {ex.title}
                    </Button>
                  )}
                </For>
              </Inline>
            </Stack>
          </Show>

          <Show when={tab() === "saved"}>
            <Stack gap={2}>
              <Inline gap={2}>
                <Button size="xs" variant="secondary" onPress={() => void saveNow()}>
                  <Save aria-hidden="true" />
                  {`Save "${props.currentName}"`}
                </Button>
              </Inline>
              <Show
                when={saved().length > 0}
                fallback={
                  <Text as="p" size="sm" color="muted">
                    No saved projects in this browser yet. Edits auto-save once you create or save a workspace.
                  </Text>
                }
              >
                <div class={s.savedList}>
                  <For each={saved()}>
                    {(item) => (
                      <div class={s.savedRow}>
                        <Stack gap={0.5}>
                          <Inline gap={1.5}>
                            <Text as="span" size="sm" weight="medium">
                              {item.name}
                            </Text>
                            <span class={s.badge}>{item.template}</span>
                          </Inline>
                          <Text as="span" size="xs" color="muted">
                            {`${String(Object.keys(item.files).length)} files · updated ${new Date(item.updatedAt).toLocaleString()}`}
                          </Text>
                        </Stack>
                        <Inline gap={1}>
                          <Button
                            size="xs"
                            variant="primary"
                            onPress={() => {
                              props.onOpenSaved(item);
                              props.onOpenChange(false);
                            }}
                          >
                            <FolderOpen aria-hidden="true" />
                            Open
                          </Button>
                          <IconButton
                            label={`Export ${item.name} as ZIP`}
                            size="xs"
                            variant="ghost"
                            onPress={() => {
                              exportProjectZip(item.name, item.files);
                              toast.success(`Exported ${item.name}.zip`);
                            }}
                          >
                            <Download />
                          </IconButton>
                          <IconButton
                            label={`Delete ${item.name}`}
                            size="xs"
                            variant="ghost"
                            onPress={() => void removeSaved(item.id)}
                          >
                            <Trash2 />
                          </IconButton>
                        </Inline>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </Stack>
          </Show>

          <Show when={tab() === "transfer"}>
            <Stack gap={2.5}>
              <div class={s.transferCard}>
                <Inline gap={2}>
                  <Stack gap={0.5}>
                    <Text as="span" size="sm" weight="medium">
                      Export current workspace
                    </Text>
                    <Text as="span" size="xs" color="muted">
                      Downloads every file in this workspace as a ready-to-run ZIP archive.
                    </Text>
                  </Stack>
                </Inline>
                <Inline gap={1.5}>
                  <Button
                    size="sm"
                    variant="primary"
                    onPress={() => {
                      const files = props.currentFiles();
                      exportProjectZip(props.currentName, files);
                      toast.success(`Exported ${props.currentName}.zip`);
                    }}
                  >
                    <Download aria-hidden="true" />
                    {`Download ${props.currentName}.zip`}
                  </Button>
                </Inline>
              </div>

              <div class={s.transferCard}>
                <Text as="span" size="sm" weight="medium">
                  Import a project
                </Text>
                <FileDropZone
                  title="Drop a .zip archive or source files"
                  browseLabel="Choose .zip or files"
                  accept={[".zip", ".pact", ".repl", ".toml", ".ts", ".tsx", ".js", ".jsx", ".json", ".html", ".css"]}
                  onFiles={(files) => void handleImport(files)}
                />
                <Inline gap={1.5}>
                  <Button
                    size="xs"
                    variant="outline"
                    onPress={() => folderInput?.click()}
                  >
                    <FolderInput aria-hidden="true" />
                    Import local folder
                  </Button>
                  <Button
                    size="xs"
                    variant="outline"
                    onPress={() => filesInput?.click()}
                  >
                    <Plus aria-hidden="true" />
                    Import files
                  </Button>
                </Inline>
                <input
                  ref={(el) => {
                    folderInput = el;
                  }}
                  type="file"
                  style={{ display: "none" }}
                  multiple
                  {...({ webkitdirectory: "", directory: "" } as Record<string, string>)}
                  onChange={(e) => {
                    const list = e.currentTarget.files;
                    if (list && list.length > 0) void handleImport(list);
                    e.currentTarget.value = "";
                  }}
                />
                <input
                  ref={(el) => {
                    filesInput = el;
                  }}
                  type="file"
                  style={{ display: "none" }}
                  multiple
                  onChange={(e) => {
                    const list = e.currentTarget.files;
                    if (list && list.length > 0) void handleImport(list);
                    e.currentTarget.value = "";
                  }}
                />
              </div>
            </Stack>
          </Show>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
