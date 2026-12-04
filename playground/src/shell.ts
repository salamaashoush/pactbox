import { bg, edge, gap, layout, place } from "@barqjs/arc/style";
import { layer } from "@barqjs/css";

const app = layer("app");

/**
 * The playground's own layout, where arc has no pattern yet: parts of the
 * module, call and deploy views. Everything else is arc's.
 */
export const shell = {
  // A kept view is `hidden`; the column layout applies only to the shown one.
  view: app({
    "&:not([hidden])": {
      display: "flex",
      flexDirection: "column",
      height: "100%",
      minHeight: "0px",
    },
  }),
  scroll: app(layout.grow, layout.minZeroBlock, layout.scrollBlock),
  section: app(layout.column, gap[1.5], edge.bottom, place.padded),
  filterStrip: app(layout.column, layout.noShrink, gap[1.5], bg.sunken, edge.bottom, {
    paddingInline: "calc(var(--spacing) * 2.5)",
    paddingBlock: "calc(var(--spacing) * 2)",
  }),
  rowInspector: app(layout.column, gap[2], bg.sunken, {
    padding: "calc(var(--spacing) * 2.5)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
  }),
  // Compact editor-grade pill buttons for Network & Wallet switchers in the top bar.
  // Rich top-bar popover surface (Network & Wallet switchers).
  // Pact REPL empty state — compact, neutral, high-contrast in dark & light.
  // Neutral, readable REPL prompt & focus ring (overrides dark-blue `--primary`).
  // Pact REPL autocomplete input wrapper & floating suggestion menu.
  // Compact REPL shell wrapper with context strip + live signature bar.
  // Floating inline signature bar when caret is inside a function call `(fn ...`.
  // A dense form read as a property sheet: labels in one column, 12px.
  callForm: app(layout.column, gap[1], edge.bottom, place.padded, {
    "--arc-field-label-width": "7.5rem",
  }),
  row: app(layout.row, layout.minZero, gap[1], { alignItems: "center" }),
  fieldLabel: app(layout.noShrink, {
    display: "inline-flex",
    alignItems: "baseline",
    gap: "calc(var(--spacing) * 1)",
    inlineSize: "var(--arc-field-label-width, 7.5rem)",
    fontSize: "var(--text-xs)",
    color: "var(--muted-foreground)",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  }),
  chips: app(layout.row, layout.grow, {
    flexWrap: "wrap",
    gap: "calc(var(--spacing) * 1)",
    alignItems: "center",
  }),
  popover: app(layout.scrollBlock, {
    inlineSize: "20rem",
    maxBlockSize: "min(28rem, 70vh)",
  }),
};
