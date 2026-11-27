import { fileExplorerStyles } from "@barqjs/arc";
import { bg, edge, gap, layout, place } from "@barqjs/arc/style";
import { layer } from "@barqjs/css";

const app = layer("app");

/**
 * The playground's own layout, where arc has no pattern: the activity bar
 * and the side bar views it switches. Everything else is arc's.
 */
export const shell = {
  frame: app(layout.row, layout.minZero, gap[0], place.fill, { alignItems: "stretch" }),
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
  status: app(layout.noShrink, { display: "inline-flex", inlineSize: "8.5rem" }),
};

/** A side bar view's header, as the file explorer draws its own. */
export const viewHeader = fileExplorerStyles();
