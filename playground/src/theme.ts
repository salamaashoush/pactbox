import { blueTheme, neutralTheme } from "@barqjs/arc";

/** An editor's chrome: the IDE scale, whose corners are its own. */
export const THEME = {
  base: neutralTheme,
  accent: blueTheme,
  scale: "ide",
} as const;
