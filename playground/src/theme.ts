import { blueTheme, neutralTheme } from "@barqjs/arc";

/** An editor's chrome: small corners and 13px interface text, as an IDE sets them. */
export const THEME = {
  base: neutralTheme,
  accent: blueTheme,
  radius: "0.375rem",
  tokens: { light: { "text-sm": "0.8125rem", "text-sm--line-height": "calc(1.125 / 0.8125)" } },
} as const;
