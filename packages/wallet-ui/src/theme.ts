export type WalletThemePresetName = "default" | "midnight" | "kadena" | "emerald" | "violet" | "minimal";

export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});
export type WalletBase = "neutral" | "zinc" | "mist";
export type WalletAccent = "blue" | "emerald" | "violet" | "neutral";

/**
 * How the wallet UI looks: a preset name, or a preset with overrides. The
 * neutral palettes and accents are the few the presets name, so a page
 * carries no others.
 */
export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  /** Light, dark, or `"auto"` to follow the page and the system. */
  readonly mode?: WalletThemeMode;
  readonly base?: WalletBase;
  readonly accent?: WalletAccent;
  /** Any CSS colour, over `accent`. */
  readonly accentColor?: string;
  /** The text on `accentColor`. */
  readonly accentForeground?: string;
  /** `"none" | "sm" | "md" | "lg" | "full"` or a CSS length. */
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  /** For addresses and Pact. */
  readonly monoFontFamily?: string;
  /** Design tokens by name, without the leading `--`. */
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

/** The connect dialog's and account picker's words and pictures. */
export interface WalletUiBranding {
  /** In the connect dialog's heading: "Connect to Acme". */
  readonly appName?: string;
  /** Beside the app's name where a wallet asks to connect. */
  readonly appIcon?: string;
  /** @default "Connect a wallet" */
  readonly title?: string;
  readonly description?: string;
  /** @default "Connect wallet" */
  readonly connectLabel?: string;
  /** @default "Signatures are verified locally in Rust" */
  readonly disclaimer?: string;
  readonly learnMoreUrl?: string;
  /** The balance beside the account's name. @default true */
  readonly showBalance?: boolean;
  /** The network in the connect dialog's description. @default true */
  readonly showNetwork?: boolean;
  /** By wallet adapter `id`. */
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  /** Image URLs by wallet adapter `id`. */
  readonly walletIcons?: Readonly<Record<string, string>>;
}

const RADIUS: Readonly<Record<string, string>> = {
  none: "0rem",
  sm: "0.25rem",
  md: "0.5rem",
  lg: "0.75rem",
  full: "1rem",
};

export const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>> = {
  default: { preset: "default", mode: "auto", base: "neutral", accent: "blue", radius: "0.5rem", density: "compact" },
  midnight: {
    preset: "midnight",
    mode: "dark",
    base: "mist",
    accent: "blue",
    radius: "0.625rem",
    density: "compact",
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
    radius: "0.625rem",
    density: "compact",
  },
  emerald: { preset: "emerald", mode: "auto", base: "neutral", accent: "emerald", radius: "0.5rem", density: "compact" },
  violet: { preset: "violet", mode: "auto", base: "zinc", accent: "violet", radius: "0.625rem", density: "compact" },
  minimal: { preset: "minimal", mode: "auto", base: "neutral", accent: "neutral", radius: "0.375rem", density: "compact" },
};

export type ResolvedWalletTheme = WalletUiTheme &
  Required<Pick<WalletUiTheme, "mode" | "base" | "accent" | "radius" | "density">>;

/** A preset name or a partial theme, resolved over its preset into a whole theme. */
export function createWalletTheme(input?: WalletUiTheme | WalletThemePresetName): ResolvedWalletTheme {
  const partial = typeof input === "string" ? WALLET_THEME_PRESETS[input] : (input ?? {});
  const preset = WALLET_THEME_PRESETS[partial.preset ?? "default"];
  const radius = partial.radius ?? preset.radius ?? "0.5rem";
  return {
    ...preset,
    ...partial,
    mode: partial.mode ?? preset.mode ?? "auto",
    base: partial.base ?? preset.base ?? "neutral",
    accent: partial.accent ?? preset.accent ?? "blue",
    radius: RADIUS[radius] ?? radius,
    density: partial.density ?? preset.density ?? "compact",
    tokens: {
      light: { ...preset.tokens?.light, ...partial.tokens?.light },
      dark: { ...preset.tokens?.dark, ...partial.tokens?.dark },
    },
  };
}
