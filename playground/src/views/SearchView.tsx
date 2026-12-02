import {
  EmptyState,
  IconButton,
  Text,
  type TreeNode,
  TreeView,
} from "@barqjs/arc";
import { PaneHeader, nameOf, parentOf } from "@barqjs/arc-workbench";
import { place } from "@barqjs/arc/style";
import { Show, createMemo, createSignal } from "@barqjs/core";
import { CaseSensitive } from "@barqjs/lucide/icons/case-sensitive";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Search } from "@barqjs/lucide/icons/search";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@barqjs/ui/input-group";

import { shell } from "../shell.ts";

/** Where a search matched: a file, and a line of it counted from 1. */
export interface Match {
  path: string;
  line: number;
  column: number;
  length: number;
}

export interface SearchViewProps {
  files: () => readonly string[];
  read: (path: string) => string | undefined;
  onOpen: (match: Match) => void;
}

const LIMIT = 2000;

/** The Search view: every line of the workspace's files that holds the text. */
export function SearchView(props: SearchViewProps) {
  const [query, setQuery] = createSignal("");
  const [matchCase, setMatchCase] = createSignal(false);
  /** Files the reader folded; every other file with results is open. */
  const [closed, setClosed] = createSignal<ReadonlySet<string>>(new Set());

  const found = createMemo(() => {
    const needle = matchCase() ? query() : query().toLocaleLowerCase();
    const out = new Map<string, Match[]>();
    if (needle === "") return out;
    let total = 0;
    for (const path of props.files()) {
      const lines = (props.read(path) ?? "").split("\n");
      lines.forEach((text, at) => {
        if (total >= LIMIT) return;
        const hay = matchCase() ? text : text.toLocaleLowerCase();
        const column = hay.indexOf(needle);
        if (column === -1) return;
        total += 1;
        const matches = out.get(path) ?? [];
        matches.push({ path, line: at + 1, column: column + 1, length: needle.length });
        out.set(path, matches);
      });
    }
    return out;
  });

  const nodes = createMemo<TreeNode[]>(() =>
    [...found()].map(([path, matches]) => ({
      id: path,
      label: nameOf(path),
      icon: <FileCode />,
      description: parentOf(path),
      end: String(matches.length),
      children: matches.map((match) => ({
        id: `${path}:${String(match.line)}`,
        label: (props.read(path) ?? "").split("\n")[match.line - 1]?.trim() ?? "",
        end: String(match.line),
      })),
    })),
  );

  function summary(): string {
    const files = found().size;
    const lines = [...found().values()].reduce((sum, matches) => sum + matches.length, 0);
    if (query() === "") return "";
    if (lines === 0) return "No results";
    return `${String(lines)} ${lines === 1 ? "result" : "results"} in ${String(files)} ${files === 1 ? "file" : "files"}`;
  }

  function open(id: string): void {
    const file = found().get(id);
    if (file !== undefined) {
      const [first] = file;
      if (first !== undefined) props.onOpen(first);
      return;
    }
    for (const matches of found().values()) {
      const match = matches.find((m) => `${m.path}:${String(m.line)}` === id);
      if (match !== undefined) props.onOpen(match);
    }
  }

  return (
    <>
      <PaneHeader title="Search" />
      <div class={shell.filterStrip}>
        <InputGroup size="sm">
          <InputGroupAddon>
            <Search />
          </InputGroupAddon>
          <InputGroupInput
            aria-label="Search the workspace"
            placeholder="Search workspace"
            value={query()}
            onInput={(event: Event) => setQuery((event.currentTarget as HTMLInputElement).value)}
          />
          <InputGroupAddon align="inline-end">
            <IconButton
              label="Match case"
              size="xs"
              variant="ghost"
              isPressed={matchCase()}
              onPress={() => setMatchCase(!matchCase())}
            >
              <CaseSensitive />
            </IconButton>
          </InputGroupAddon>
        </InputGroup>
        <Show when={query() !== ""}>
          <div role="status">
            <Text as="span" size="xs" color="muted" numeric>
              {summary()}
            </Text>
          </div>
        </Show>
      </div>
      <div class={shell.scroll}>
        <Show
          when={nodes().length > 0}
          fallback={
            <div class={place.padded}>
              <EmptyState
                placement="section"
                heading={query() === "" ? "Search the workspace" : "No results"}
                description={
                  query() === "" ? "Type to find text in every file." : "No file holds that text."
                }
              />
            </div>
          }
        >
          <TreeView
            aria-label="Search results"
            items={nodes()}
            selectionMode="single"
            expandedKeys={[...found().keys()].filter((path) => !closed().has(path))}
            onExpandedChange={(keys) => {
              setClosed(new Set([...found().keys()].filter((path) => !keys.has(path))));
            }}
            onSelectionChange={(keys) => {
              if (keys === "all") return;
              const key = [...keys][0];
              if (key !== undefined) open(String(key));
            }}
          />
        </Show>
      </div>
    </>
  );
}
