# UX findings left for barq

What the playground review found in barq and deliberately did not change,
with the reason. Everything else is fixed in the working tree of
`/Users/sashoush/Workspace/barq` (uncommitted). Screenshots are under
`/private/tmp/claude-501/-Users-sashoush-Workspace/44daf423-899c-4bac-a9a2-61c487f385d7/scratchpad/ux/`.

## 1. The dev diagnostics pill covers the page

- File: `packages/vite/src/overlay.ts` (lines 187-189: `.pill, .panel { position: fixed; right: 16px; bottom: 16px }`).
- Symptom: "4 warnings · 60 notes" sits over the status bar's cursor and
  language items and the REPL's input (`before/before-dark-1440.png`,
  `after/after-dark-1440.png`, bottom right).
- None of it is the app's: every entry is from barq's own linked sources.
  Warnings: BARQ018 at `aria/src/dialog.tsx:775`, `aria/src/tree.tsx:1692`,
  `aria/src/gridlist.tsx:1198`, `arc/src/editor/renderer.tsx:161`. Notes: 44
  BARQ033 in `arc/src/code/style.ts`, the rest BARQ004/017/033 across arc and aria.
- Why not done: `packages/vite` is outside the packages this pass was cleared
  to change (arc, ui, aria, primitives).
- Proposed fix: count and badge only the app's own files (the overlay
  already computes `library` at lines 556 and 586), so a clean app shows
  nothing; when it does show, collapse to an 8px dot that expands on hover,
  and remember a dismissal per session.

## 2. The BARQ018 warnings themselves

- Files: as above.
- Why not done: `dialog.tsx:775` reads `containsFocus` once on purpose (its
  comment says so), and the three `row()` reads change rendering behaviour;
  each needs its owner's review, not a UX pass.

## 3. An IDE type scale

- The playground sets `text-sm` to 13px through the theme's `tokens`
  (`App.tsx`, `THEME`). arc's `density` is one token (`--spacing`) by design,
  so `compact` tightens room but leaves 14px interface text.
- Proposed: a documented `scale: "ide"` on the theme (13px `text-sm`, 12px
  `text-xs`, 18px line height) rather than each app overriding base tokens.

## 4. Status bar height

- Now 24px plus its 1px edge at every density (`status-bar.tsx`), down from
  27px. VS Code's is 22px, but arc's `target.size` keeps a pointer target at
  24px (WCAG 2.2 target size), so the bar stops there. A decision for the
  design system, not a bug.

## 5. Panel chrome still worth a design decision

- `Repl` inside a tab panel repeats the tab's name in its own toolbar
  ("Console" tab, "Pact REPL" header). Proposed: a `title={false}` or
  `toolbar="actions"` option that keeps the run/clear/copy buttons only.
- `EditorTabs` uses ResponsiveTabs' `line` variant (underline). An editor
  look (flat boxes, a top accent on the active tab, a 1px separator) would
  be a new `variant="editor"`.
- `FileExplorer`'s header actions use the existing `interaction.reveal`,
  which shows them while the header is hovered or focused. VS Code reveals
  them for the whole view; that needs `reveal` to take an ancestor marker.
- The collapse-all button is disabled while no folder is open, which is why
  it reads dim. The semantics are right, so it stays.

## 6. ui's style sheets still key tabs on data-slot

- Files: `packages/ui/styles/*.css`, compiled into `registry/style-*.json`.
- `tabs.tsx` now reads the list's variant and the root's orientation through
  its `group/tabs-list` and `group/tabs` marker classes, so a wrapper that
  renames the slots (arc's `ResponsiveTabs`) keeps the line variant. The
  shadcn style sheets still select `[data-slot="tabs-list"]` and would miss
  under the same wrapper. Not changed, since they are transcribed upstream CSS.

## 7. Stale generated registry

- `bun run registry` also rewrites `packages/ui/registry/chart.json`: it was
  already behind `src/ui/chart.tsx` before this pass. Left as it was to keep
  this change to its own files.
