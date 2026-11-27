import { fileExplorerStyles } from "@barqjs/arc";
import { layout } from "@barqjs/arc/style";
import { layer } from "@barqjs/css";

const ui = layer("wallet-ui");

/** Compact editor-grade theme tokens for standalone shadow-root mounts. */
export const WALLET_THEME = {
  base: "neutral",
  accent: "blue",
  radius: "0.375rem",
  tokens: { light: { "text-sm": "0.8125rem", "text-sm--line-height": "calc(1.125 / 0.8125)" } },
} as const;

export const walletStyles = {
  scroll: ui(layout.grow, layout.minZeroBlock, layout.scrollBlock),
  breakdown: ui({
    display: "grid",
    flex: "1",
    gridTemplateColumns: "1fr auto auto",
    columnGap: "calc(var(--spacing) * 2)",
    alignItems: "center",
    paddingInlineStart: "calc(var(--spacing) * 9)",
  }),
  glyph: ui({
    inlineSize: "0.75rem",
    blockSize: "0.75rem",
    color: "var(--muted-foreground)",
  }),
  popover: ui(layout.scrollBlock, {
    inlineSize: "20rem",
    maxBlockSize: "min(28rem, 70vh)",
  }),
  batchItem: ui({
    padding: "calc(var(--spacing) * 2)",
    borderRadius: "var(--radius)",
    border: "1px solid var(--border)",
  }),
};

export const walletHeader = fileExplorerStyles();
