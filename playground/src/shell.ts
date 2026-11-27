import { fileExplorerStyles } from "@barqjs/arc";
import { bg, edge, gap, layout, place } from "@barqjs/arc/style";
import { layer } from "@barqjs/css";

const app = layer("app");

/**
 * The playground's own layout, where arc has no pattern: the activity bar
 * and the side bar views it switches. Everything else is arc's.
 */
export const shell = {
  frame: app(layout.row, layout.minZero, gap[0], place.fill, {
    alignItems: "stretch",
  }),
  activity: app(layout.noShrink, bg.sunken, {
    alignSelf: "stretch",
    justifyContent: "flex-start",
    padding: "calc(var(--spacing) * 1)",
  }),
  panels: app(layout.grow, layout.minZero, edge.start),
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
  // A status column as wide as its longest word, so a row does not move as
  // its step goes from planned to sending to installed.
  status: app(layout.noShrink, {
    display: "inline-flex",
    inlineSize: "8.5rem",
  }),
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
    whiteSpace: "nowrap",
  }),
  chips: app(layout.row, layout.grow, {
    flexWrap: "wrap",
    gap: "calc(var(--spacing) * 1)",
    alignItems: "center",
  }),
  // A balance per chain: the chain, its balance, and its Fund button.
  // Under the row, in line with its title past the expand button.
  breakdown: app({
    display: "grid",
    flex: "1",
    gridTemplateColumns: "1fr auto auto",
    columnGap: "calc(var(--spacing) * 2)",
    alignItems: "center",
    paddingInlineStart: "calc(var(--spacing) * 9)",
  }),
  glyph: app({
    inlineSize: "0.75rem",
    blockSize: "0.75rem",
    color: "var(--muted-foreground)",
  }),
  popover: app(layout.scrollBlock, {
    inlineSize: "20rem",
    maxBlockSize: "min(28rem, 70vh)",
  }),
};

/** A side bar view's header, as the file explorer draws its own. */
export const viewHeader = fileExplorerStyles();
