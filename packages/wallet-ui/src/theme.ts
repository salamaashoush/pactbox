export type WalletThemePresetName = "default" | "midnight" | "kadena" | "emerald" | "violet" | "minimal";

export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});
export type WalletBase = "neutral" | "zinc" | "mist";
export type WalletAccent = "blue" | "emerald" | "violet" | "neutral";

/**
 * A preset name's starting point with overrides. The palettes are the few
 * the presets name, so a page carries no others.
 */
export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  /** Light, dark, or `"auto"` to follow the page and the system. */
  readonly mode?: WalletThemeMode;
  readonly base?: WalletBase;
  readonly accent?: WalletAccent;
  /** Any CSS colour, over `accent`. */
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  /** For addresses and Pact. */
  readonly monoFontFamily?: string;
  /** For amounts, where a brand sets its figures in a face of their own. */
  readonly numericFontFamily?: string;
  /** Design tokens by name, without the leading `--`. */
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

/** The connect dialog's and the wallet button's words and pictures. */
export interface WalletUiBranding {
  /** In the connect dialog's heading: "Connect to Acme". */
  readonly appName?: string;
  /** Beside the app's name in the connect dialog's heading. */
  readonly appIcon?: string;
  /** @default "Connect a wallet" */
  readonly title?: string;
  readonly description?: string;
  /** @default "Connect wallet" */
  readonly connectLabel?: string;
  readonly disclaimer?: string;
  readonly learnMoreUrl?: string;
  /** The KDA balance beside the account's name. @default true */
  readonly showBalance?: boolean;
  /** The network in the connect dialog's description. @default true */
  readonly showNetwork?: boolean;
  /** By wallet adapter `id`. */
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  /** Image URLs by wallet adapter `id`. */
  readonly walletIcons?: Readonly<Record<string, string>>;
}

export const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>> = {
  default: { preset: "default", mode: "auto", base: "neutral", accent: "blue", radius: "lg", density: "comfortable" },
  midnight: {
    preset: "midnight",
    mode: "dark",
    base: "mist",
    accent: "blue",
    radius: "lg",
    density: "comfortable",
    tokens: {
      dark: {
        background: "#090d16",
        popover: "#0f1624",
        card: "#0f1624",
        border: "#1f2a3d",
        muted: "#151e30",
        secondary: "#151e30",
        accent: "#1c2840",
      },
    },
  },
  kadena: {
    preset: "kadena",
    mode: "auto",
    base: "zinc",
    accent: "emerald",
    accentColor: "#10b981",
    accentForeground: "#ffffff",
    radius: "lg",
    density: "comfortable",
  },
  emerald: { preset: "emerald", mode: "auto", base: "neutral", accent: "emerald", radius: "lg", density: "comfortable" },
  violet: { preset: "violet", mode: "auto", base: "zinc", accent: "violet", radius: "lg", density: "comfortable" },
  minimal: { preset: "minimal", mode: "auto", base: "neutral", accent: "neutral", radius: "md", density: "comfortable" },
};

export type ResolvedWalletTheme = WalletUiTheme &
  Required<Pick<WalletUiTheme, "preset" | "mode" | "base" | "accent" | "radius" | "density">>;

/** A preset name or a partial theme, resolved over its preset into a whole theme. */
export function createWalletTheme(input?: WalletUiTheme | WalletThemePresetName): ResolvedWalletTheme {
  const partial = typeof input === "string" ? WALLET_THEME_PRESETS[input] : (input ?? {});
  const preset = WALLET_THEME_PRESETS[partial.preset ?? "default"];
  return {
    ...preset,
    ...partial,
    preset: partial.preset ?? "default",
    mode: partial.mode ?? preset.mode ?? "auto",
    base: partial.base ?? preset.base ?? "neutral",
    accent: partial.accent ?? preset.accent ?? "blue",
    radius: partial.radius ?? preset.radius ?? "lg",
    density: partial.density ?? preset.density ?? "comfortable",
    tokens: {
      light: { ...preset.tokens?.light, ...partial.tokens?.light },
      dark: { ...preset.tokens?.dark, ...partial.tokens?.dark },
    },
  };
}
