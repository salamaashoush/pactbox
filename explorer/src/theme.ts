import { blueTheme, neutralTheme } from "@barqjs/arc";

/** The playground's editor chrome, so the explorer it links to reads as the same tool. */
export const THEME = {
  base: neutralTheme,
  accent: blueTheme,
  radius: "0.375rem",
  tokens: { light: { "text-sm": "0.8125rem", "text-sm--line-height": "calc(1.125 / 0.8125)" } },
} as const;
