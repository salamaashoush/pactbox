import { emeraldTheme, neutralTheme } from "@barqjs/arc";

/** An editor's chrome: the IDE scale, whose corners are its own. */
export const THEME = {
  base: neutralTheme,
  accent: emeraldTheme,
  scale: "ide",
} as const;
