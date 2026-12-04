import { blueTheme, neutralTheme } from "@barqjs/arc";

/** An editor's chrome: small corners and the IDE's type scale. */
export const THEME = {
  base: neutralTheme,
  accent: blueTheme,
  radius: "0.375rem",
  scale: "ide",
} as const;
