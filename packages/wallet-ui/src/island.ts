import {
  type IslandOptions,
  type IslandScheme,
  blueTheme,
  emeraldTheme,
  mistTheme,
  neutralTheme,
  violetTheme,
  zincTheme,
} from "@barqjs/arc";
import type { ArcThemeSelection } from "@barqjs/arc/theme";

import {
  type ResolvedWalletTheme,
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiTheme,
  createWalletTheme,
} from "./theme.ts";

declare const __PACT_WALLET_UI_CSS__: string | undefined;

const BASES = { neutral: neutralTheme, zinc: zincTheme, mist: mistTheme } as const;
const ACCENTS = { blue: blueTheme, emerald: emeraldTheme, violet: violetTheme, neutral: undefined } as const;
const SCHEMES: Readonly<Record<WalletThemeMode, IslandScheme>> = {
  auto: "host",
  light: "light",
  dark: "dark",
};

function arcTheme(theme: ResolvedWalletTheme): ArcThemeSelection {
  const light: Record<string, string> = { ...theme.tokens?.light };
  const dark: Record<string, string> = { ...theme.tokens?.dark };
  for (const tokens of [light, dark]) {
    if (theme.accentColor !== undefined) {
      tokens.primary = theme.accentColor;
      tokens.ring = theme.accentColor;
    }
    if (theme.accentForeground !== undefined) tokens["primary-foreground"] = theme.accentForeground;
  }
  const accent = ACCENTS[theme.accent];
  return {
    base: BASES[theme.base],
    ...(accent === undefined ? {} : { accent }),
    radius: theme.radius,
    density: theme.density,
    fonts: {
      ...(theme.fontFamily === undefined ? {} : { sans: theme.fontFamily }),
      ...(theme.monoFontFamily === undefined ? {} : { mono: theme.monoFontFamily }),
    },
    tokens: { light, dark },
  };
}

/**
 * The package's own build defines `__PACT_WALLET_UI_CSS__` as its compiled
 * stylesheet, for pages without barq's styles; under a barq page it is
 * undefined and the island mirrors the page's styles.
 */
export function walletIsland<P extends { readonly theme?: WalletUiTheme | WalletThemePresetName }>(): IslandOptions<P> {
  return {
    ...(typeof __PACT_WALLET_UI_CSS__ === "string" ? { styles: __PACT_WALLET_UI_CSS__ } : {}),
    theme: (props) => arcTheme(createWalletTheme(props.theme)),
    scheme: (props) => SCHEMES[createWalletTheme(props.theme).mode],
  };
}
