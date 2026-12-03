import {
  Badge,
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
  Input,
  Separator,
  Stack,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Text,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { ArrowRight } from "@barqjs/lucide/icons/arrow-right";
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
import { TARGET_INFO } from "../pact/target.ts";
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

export const APP_TEMPLATES: readonly ProjectTemplate[] = [
  {
    id: "react-vite",
    label: "React + Vite",
    description: "Pact 5 contract, typed TS client, WalletRegistry, and React 19 UI.",
    badge: "Live preview",
    options: { kind: "app", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "react-rsbuild",
    label: "React + Rsbuild",
    description: "Pact 5 contract and React 19 UI configured for Rsbuild & Rstest.",
    badge: "Live preview",
    options: { kind: "app", framework: "react", bundler: "rsbuild", testRunner: "rstest" },
  },
  {
    id: "next",
    label: "Next.js App Router",
    description: "Pact 5 contract and Next.js 15 client page with Dev Wallet overlay.",
    badge: "Live preview",
    options: { kind: "app", framework: "next", testRunner: "vitest" },
  },
  {
    id: "vanilla-vite",
    label: "Vanilla TypeScript",
    description: "Zero-framework TypeScript dApp with @pact-toolbox/wasm and WalletRegistry.",
    badge: "Live preview",
    options: { kind: "app", framework: "vanilla", bundler: "vite", testRunner: "vitest" },
  },
];

export const CONTRACTS_TEMPLATE: ProjectTemplate = {
  id: "contracts",
  label: "Pact 5 Contracts",
  description: "Minimal contracts-only project with pact.toml, .pact module, and .repl test.",
  badge: "Pact only",
  options: { kind: "contracts" },
};

export const PROJECT_TEMPLATES: readonly ProjectTemplate[] = [
  ...APP_TEMPLATES,
  CONTRACTS_TEMPLATE,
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
    maxInlineSize: "39rem",
    inlineSize: "min(39rem, calc(100vw - 2rem))",
  }),
  fieldRow: ui({
    display: "grid",
    gridTemplateColumns: "auto minmax(0, 1fr)",
    alignItems: "center",
    gap: "calc(var(--spacing) * 3)",
  }),
  sectionLabel: ui({
    fontSize: "0.6875rem",
    fontWeight: 600,
    letterSpacing: "0.05em",
    textTransform: "uppercase",
    color: "var(--muted-foreground)",
  }),
  grid: ui({
    display: "grid",
    gridTemplateColumns: "repeat(auto-fit, minmax(14rem, 1fr))",
    gap: "calc(var(--spacing) * 2)",
  }),
  card: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 3)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "color-mix(in oklab, var(--muted) 42%, transparent)",
    textAlign: "start",
    cursor: "pointer",
    color: "var(--foreground)",
    font: "inherit",
    transition: "border-color 120ms ease, background-color 120ms ease",
    "&:hover": {
      backgroundColor: "var(--accent)",
      borderColor: "color-mix(in oklab, var(--foreground) 22%, var(--border))",
    },
    "&:focus-visible": {
      outline: "2px solid var(--ring)",
      outlineOffset: "2px",
    },
    "&:disabled": {
      opacity: 0.6,
      cursor: "wait",
    },
  }),
  wideCard: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 3)",
    padding: "calc(var(--spacing) * 2.5) calc(var(--spacing) * 3)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "color-mix(in oklab, var(--muted) 42%, transparent)",
    textAlign: "start",
    cursor: "pointer",
    color: "var(--foreground)",
    font: "inherit",
    transition: "border-color 120ms ease, background-color 120ms ease",
    "&:hover": {
      backgroundColor: "var(--accent)",
      borderColor: "color-mix(in oklab, var(--foreground) 22%, var(--border))",
    },
    "&:focus-visible": {
      outline: "2px solid var(--ring)",
      outlineOffset: "2px",
    },
    "&:disabled": {
      opacity: 0.6,
      cursor: "wait",
    },
  }),
  cardTop: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
  }),
  cardIdentity: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 2)",
    minWidth: 0,
  }),
  iconBox: ui({
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    inlineSize: "1.75rem",
    blockSize: "1.75rem",
    borderRadius: "var(--radius-sm)",
    backgroundColor: "var(--secondary)",
    color: "var(--secondary-foreground)",
    border: "1px solid color-mix(in oklab, var(--border) 80%, transparent)",
    flexShrink: 0,
  }),
  cardTitle: ui({
    fontSize: "var(--text-sm)",
    fontWeight: 600,
    color: "var(--foreground)",
    lineHeight: 1.25,
  }),
  cardDesc: ui({
    fontSize: "0.75rem",
    lineHeight: 1.45,
    color: "var(--muted-foreground)",
  }),
  examplesGrid: ui({
    display: "grid",
    gridTemplateColumns: "repeat(auto-fit, minmax(9.5rem, 1fr))",
    gap: "calc(var(--spacing) * 2)",
  }),
  exampleBtn: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 1.5)",
    padding: "calc(var(--spacing) * 2) calc(var(--spacing) * 2.5)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "transparent",
    color: "var(--foreground)",
    fontFamily: "inherit",
    fontSize: "0.75rem",
    fontWeight: 500,
    cursor: "pointer",
    transition: "border-color 120ms ease, background-color 120ms ease",
    "&:hover": {
      backgroundColor: "var(--accent)",
      borderColor: "color-mix(in oklab, var(--foreground) 20%, var(--border))",
    },
    "&:focus-visible": {
      outline: "2px solid var(--ring)",
      outlineOffset: "2px",
    },
  }),
  exampleArrow: ui({
    color: "var(--muted-foreground)",
    flexShrink: 0,
  }),
  savedList: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    maxBlockSize: "18rem",
    overflowY: "auto",
  }),
  savedRow: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
    minWidth: 0,
    padding: "calc(var(--spacing) * 2.5) calc(var(--spacing) * 3)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "color-mix(in oklab, var(--muted) 42%, transparent)",
  }),
  transferCard: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2.5)",
    padding: "calc(var(--spacing) * 3)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
    backgroundColor: "color-mix(in oklab, var(--muted) 42%, transparent)",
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
            Scaffold create-pact-toolbox-app templates, switch saved workspaces, or import and export ZIP archives.
          </DialogDescription>
        </DialogHeader>

        <Stack gap={3}>
          <Show when={error()}>
            {(msg) => <InlineAlert tone="danger">{msg()}</InlineAlert>}
          </Show>

          <Tabs
            value={tab()}
            onValueChange={(next) => {
              if (next === "new" || next === "saved" || next === "transfer") {
                setTab(next);
              }
            }}
          >
            <TabsList>
              <TabsTrigger value="new">New project</TabsTrigger>
              <TabsTrigger value="saved">{`Saved (${String(saved().length)})`}</TabsTrigger>
              <TabsTrigger value="transfer">Import / Export</TabsTrigger>
            </TabsList>

            <TabsContent value="new">
              <Stack gap={3}>
                <div class={s.fieldRow}>
                  <Text as="label" size="xs" weight="medium" color="muted" for="playground-project-name">
                    Project name
                  </Text>
                  <Input
                    id="playground-project-name"
                    size="sm"
                    value={projectName()}
                    onInput={(e) => setProjectName((e.currentTarget as HTMLInputElement | null)?.value ?? "")}
                    placeholder="hello-dapp"
                  />
                </div>

                <Stack gap={2}>
                  <span class={s.sectionLabel}>Full-stack dApp templates</span>
                  <div class={s.grid}>
                    <For each={APP_TEMPLATES}>
                      {(tpl) => (
                        <button
                          type="button"
                          class={s.card}
                          disabled={busy()}
                          onClick={() => void createFromTemplate(tpl)}
                        >
                          <div class={s.cardTop}>
                            <span class={s.cardIdentity}>
                              <span class={s.iconBox} aria-hidden="true">
                                <Globe size={14} />
                              </span>
                              <span class={s.cardTitle}>{tpl.label}</span>
                            </span>
                            <Badge variant="secondary">{tpl.badge}</Badge>
                          </div>
                          <span class={s.cardDesc}>{tpl.description}</span>
                        </button>
                      )}
                    </For>
                  </div>
                </Stack>

                <Stack gap={2}>
                  <span class={s.sectionLabel}>Contracts &amp; Pact examples</span>
                  <button
                    type="button"
                    class={s.wideCard}
                    disabled={busy()}
                    onClick={() => void createFromTemplate(CONTRACTS_TEMPLATE)}
                  >
                    <span class={s.cardIdentity}>
                      <span class={s.iconBox} aria-hidden="true">
                        <FileCode size={14} />
                      </span>
                      <Stack gap={0.5}>
                        <span class={s.cardTitle}>{CONTRACTS_TEMPLATE.label}</span>
                        <span class={s.cardDesc}>{CONTRACTS_TEMPLATE.description}</span>
                      </Stack>
                    </span>
                    <Badge variant="outline">{CONTRACTS_TEMPLATE.badge}</Badge>
                  </button>

                  <div class={s.examplesGrid}>
                    <For each={EXAMPLES}>
                      {(ex) => (
                        <button
                          type="button"
                          class={s.exampleBtn}
                          onClick={() => {
                            props.onOpenExample(ex.id);
                            props.onOpenChange(false);
                          }}
                        >
                          <span>{ex.title}</span>
                          <Inline gap={1} wrap={false}>
                            <Show when={ex.target !== undefined && ex.target !== "kadena"}>
                              <Badge variant="outline">
                                {TARGET_INFO[ex.target!].shortLabel}
                              </Badge>
                            </Show>
                            <ArrowRight size={12} class={s.exampleArrow} aria-hidden="true" />
                          </Inline>
                        </button>
                      )}
                    </For>
                  </div>
                </Stack>
              </Stack>
            </TabsContent>

            <TabsContent value="saved">
              <Stack gap={2.5}>
                <Inline gap={2}>
                  <Button size="sm" variant="secondary" onPress={() => void saveNow()}>
                    <Save aria-hidden="true" />
                    {`Save "${props.currentName}"`}
                  </Button>
                </Inline>
                <Separator />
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
                              <Badge variant="secondary">{item.template}</Badge>
                            </Inline>
                            <Text as="span" size="xs" color="muted">
                              {`${String(Object.keys(item.files).length)} files · updated ${new Date(item.updatedAt).toLocaleString()}`}
                            </Text>
                          </Stack>
                          <Inline gap={1}>
                            <Button
                              size="xs"
                              variant="default"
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
            </TabsContent>

            <TabsContent value="transfer">
              <Stack gap={2.5}>
                <div class={s.transferCard}>
                  <Stack gap={0.5}>
                    <Text as="span" size="sm" weight="medium">
                      Export current workspace
                    </Text>
                    <Text as="span" size="xs" color="muted">
                      Downloads every file in this workspace as a ready-to-run ZIP archive.
                    </Text>
                  </Stack>
                  <Inline gap={1.5}>
                    <Button
                      size="sm"
                      variant="default"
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
                    hidden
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
                    hidden
                    multiple
                    onChange={(e) => {
                      const list = e.currentTarget.files;
                      if (list && list.length > 0) void handleImport(list);
                      e.currentTarget.value = "";
                    }}
                  />
                </div>
              </Stack>
            </TabsContent>
          </Tabs>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
