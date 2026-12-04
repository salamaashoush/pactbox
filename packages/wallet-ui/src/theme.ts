import { arcThemeCss } from "@barqjs/arc/theme";
import { findTheme, neutralTheme } from "@barqjs/arc";

export type WalletThemePresetName =
  | "default"
  | "midnight"
  | "kadena"
  | "emerald"
  | "violet"
  | "minimal";

export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});

/**
 * Full theming configuration for `@pact-toolbox/wallet-ui` components and
 * Shadow DOM mounts. Pass a preset name (`"midnight"`, `"kadena"`, `"emerald"`,
 * `"violet"`, `"minimal"`) or a fine-grained theme object.
 */
export interface WalletUiTheme {
  /** Named preset used as the starting point before applying overrides. */
  readonly preset?: WalletThemePresetName;
  /** Force light/dark or `"auto"` (default) to follow the host document / OS. */
  readonly mode?: WalletThemeMode;
  /** Neutral surface palette (`"neutral"`, `"zinc"`, `"slate"`, `"stone"`, `"gray"`). */
  readonly base?: string;
  /** Accent palette name (`"blue"`, `"emerald"`, `"violet"`, `"rose"`, `"amber"`, `"cyan"`, `"indigo"`, `"neutral"`). */
  readonly accent?: string;
  /** Custom primary accent color (any valid CSS color), overriding `accent`. */
  readonly accentColor?: string;
  /** Custom text color rendered on `accentColor` surfaces. */
  readonly accentForeground?: string;
  /** Surface style: `"solid"` (default) or `"glass"` (frosted translucent elevation). */
  readonly surface?: "solid" | "glass";
  /** Corner radius preset (`"none" | "sm" | "md" | "lg" | "full"`) or CSS length. */
  readonly radius?: WalletRadiusPreset;
  /** Spacing density (`"compact"` or `"comfortable"`). */
  readonly density?: "compact" | "comfortable";
  /** Custom UI sans-serif font stack. */
  readonly fontFamily?: string;
  /** Custom monospace font stack for addresses and Pact expressions. */
  readonly monoFontFamily?: string;
  /** Low-level CSS custom property overrides (without leading `--`). */
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

/**
 * Branding and copy customization shared by `ConnectDialog` and `AccountPicker`.
 */
export interface WalletUiBranding {
  /** Optional dApp name shown in the wallet connect modal header. */
  readonly appName?: string;
  /** Optional dApp logo URL shown beside `appName`. */
  readonly appIcon?: string;
  /** Custom modal heading (defaults to `"Connect a wallet"`). */
  readonly title?: string;
  /** Custom modal subtitle. */
  readonly description?: string;
  /** Custom disconnected trigger button label (defaults to `"Connect wallet"`). */
  readonly connectLabel?: string;
  /** Custom footer note (defaults to `"Signatures are verified locally in Rust"`). */
  readonly disclaimer?: string;
  /** Optional learn-more URL rendered in the modal footer. */
  readonly learnMoreUrl?: string;
  /** Connected trigger button shape (`"pill" | "rounded" | "minimal"`). */
  readonly triggerVariant?: "pill" | "rounded" | "minimal";
  /** Show the formatted balance chip on the connected trigger (defaults to `true`). */
  readonly showBalance?: boolean;
  /** Show the deterministic account avatar (defaults to `true`). */
  readonly showAvatar?: boolean;
  /** Show the network pill badge (defaults to `true`). */
  readonly showNetwork?: boolean;
  /** Per-wallet subtitle overrides keyed by wallet adapter `id`. */
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  /** Per-wallet icon URL overrides keyed by wallet adapter `id`. */
  readonly walletIcons?: Readonly<Record<string, string>>;
}

const RADIUS_MAP: Readonly<Record<string, string>> = {
  none: "0rem",
  sm: "0.25rem",
  md: "0.5rem",
  lg: "0.75rem",
  full: "1rem",
};

/** Built-in curated themes ready for one-line adoption in any Kadena dApp. */
export const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>> = {
  default: {
    preset: "default",
    mode: "auto",
    base: "neutral",
    accent: "blue",
    radius: "0.5rem",
    surface: "solid",
    density: "compact",
  },
  midnight: {
    preset: "midnight",
    mode: "dark",
    base: "mist",
    accent: "blue",
    radius: "0.625rem",
    surface: "glass",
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
    surface: "solid",
    density: "compact",
  },
  emerald: {
    preset: "emerald",
    mode: "auto",
    base: "neutral",
    accent: "emerald",
    radius: "0.5rem",
    surface: "solid",
    density: "compact",
  },
  violet: {
    preset: "violet",
    mode: "auto",
    base: "zinc",
    accent: "violet",
    radius: "0.625rem",
    surface: "glass",
    density: "compact",
  },
  minimal: {
    preset: "minimal",
    mode: "auto",
    base: "neutral",
    accent: "neutral",
    radius: "0.375rem",
    surface: "solid",
    density: "compact",
  },
};

/** Resolves a preset name or partial `WalletUiTheme` into a complete theme object. */
export function createWalletTheme(
  input?: WalletUiTheme | WalletThemePresetName,
): Required<Pick<WalletUiTheme, "mode" | "base" | "accent" | "radius" | "surface" | "density">> &
  WalletUiTheme {
  const partial: WalletUiTheme =
    typeof input === "string" ? (WALLET_THEME_PRESETS[input] ?? WALLET_THEME_PRESETS.default) : (input ?? {});
  const preset = WALLET_THEME_PRESETS[partial.preset ?? "default"] ?? WALLET_THEME_PRESETS.default;

  const rawRadius = partial.radius ?? preset.radius ?? "0.5rem";
  const resolvedRadius = RADIUS_MAP[rawRadius] ?? rawRadius;

  return {
    ...preset,
    ...partial,
    mode: partial.mode ?? preset.mode ?? "auto",
    base: partial.base ?? preset.base ?? "neutral",
    accent: partial.accent ?? preset.accent ?? "blue",
    radius: resolvedRadius,
    surface: partial.surface ?? preset.surface ?? "solid",
    density: partial.density ?? preset.density ?? "compact",
    tokens: {
      light: {
        ...preset.tokens?.light,
        ...partial.tokens?.light,
      },
      dark: {
        ...preset.tokens?.dark,
        ...partial.tokens?.dark,
      },
    },
  };
}

const VALID_BASES = new Set(["neutral", "stone", "zinc", "mauve", "olive", "mist", "taupe"]);
const VALID_ACCENTS = new Set([
  "amber",
  "blue",
  "cyan",
  "emerald",
  "fuchsia",
  "green",
  "indigo",
  "lime",
  "orange",
  "pink",
  "purple",
  "red",
  "rose",
  "sky",
  "teal",
  "violet",
  "yellow",
]);

const CSS_UNSAFE = /[{};\\<>]|\/\*|\*\/|@import|expression\s*\(|url\s*\(|[\r\n\0]/i;
const SAFE_TOKEN_NAME = /^[a-zA-Z0-9_-]+$/;
const SAFE_SCOPE = /^[a-zA-Z0-9_.,:#\-\s()[\]="']+$/;

function sanitizeCssValue(value: string | undefined): string | undefined {
  if (!value) return undefined;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 256 || CSS_UNSAFE.test(trimmed)) return undefined;
  return trimmed;
}

function sanitizeTokenMap(map: Readonly<Record<string, string>> | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  if (!map) return out;
  for (const [key, raw] of Object.entries(map)) {
    if (!SAFE_TOKEN_NAME.test(key)) continue;
    const clean = sanitizeCssValue(raw);
    if (clean !== undefined) out[key] = clean;
  }
  return out;
}

function sanitizeScope(scope: string): string {
  const trimmed = scope.trim();
  if (trimmed.length === 0 || CSS_UNSAFE.test(trimmed) || !SAFE_SCOPE.test(trimmed)) {
    return ":host, .pact-wallet-root";
  }
  return trimmed;
}

/**
 * Generates scoped Shadow DOM CSS for a resolved `WalletUiTheme`, including
 * Arc color tokens, custom accent/font overrides, glass surface rules, and
 * host-overridable `--pact-wallet-*` custom properties.
 */
export function buildWalletThemeCss(
  input?: WalletUiTheme | WalletThemePresetName,
  scope = ":host, .pact-wallet-root",
): string {
  const theme = createWalletTheme(input);
  const safeScope = sanitizeScope(scope);
  const safeRadius = sanitizeCssValue(theme.radius) ?? "0.5rem";
  const lightTokens: Record<string, string> = {
    "text-sm": "0.8125rem",
    "text-sm--line-height": "calc(1.125 / 0.8125)",
    ...sanitizeTokenMap(theme.tokens?.light),
  };
  const darkTokens: Record<string, string> = {
    ...sanitizeTokenMap(theme.tokens?.dark),
  };

  const accentColor = sanitizeCssValue(theme.accentColor);
  if (accentColor) {
    lightTokens.primary = accentColor;
    darkTokens.primary = accentColor;
    lightTokens.ring = accentColor;
    darkTokens.ring = accentColor;
  }
  const accentForeground = sanitizeCssValue(theme.accentForeground);
  if (accentForeground) {
    lightTokens["primary-foreground"] = accentForeground;
    darkTokens["primary-foreground"] = accentForeground;
  }
  const fontFamily = sanitizeCssValue(theme.fontFamily);
  if (fontFamily) {
    lightTokens["font-sans"] = fontFamily;
  }
  const monoFontFamily = sanitizeCssValue(theme.monoFontFamily);
  if (monoFontFamily) {
    lightTokens["font-mono"] = monoFontFamily;
  }

  // Named by the caller at run time, so every theme is bundled here.
  const resolvedBase = (VALID_BASES.has(theme.base) ? findTheme(theme.base) : undefined) ?? neutralTheme;
  const resolvedAccent = VALID_ACCENTS.has(theme.accent) ? findTheme(theme.accent) : undefined;

  const baseCss = arcThemeCss({
    base: resolvedBase,
    ...(resolvedAccent !== undefined ? { accent: resolvedAccent } : {}),
    radius: safeRadius,
    density: theme.density,
    tokens: { light: lightTokens, dark: darkTokens },
    scope: safeScope,
    dark: ".dark",
  });

  // Ensure derived radius/spacing tokens resolve on `:host` and `.pact-wallet-root`
  // inside Shadow DOM (where `:root` does not match `.pact-wallet-root`).
  const shadowVarsCss = `\n${safeScope} {
  --radius: ${safeRadius};
  --radius-xs: 0.125rem;
  --radius-sm: calc(var(--radius) * 0.6);
  --radius-md: calc(var(--radius) * 0.8);
  --radius-lg: var(--radius);
  --radius-xl: calc(var(--radius) * 1.4);
  --radius-2xl: calc(var(--radius) * 1.8);
}`;

  const glassCss =
    theme.surface === "glass"
      ? `\n.pact-wallet-root [role="dialog"], .pact-wallet-root [role="alertdialog"], .pact-wallet-root [data-slot="popover-content"] {
  background-color: color-mix(in oklab, var(--popover) 84%, transparent);
  backdrop-filter: blur(18px) saturate(160%);
  -webkit-backdrop-filter: blur(18px) saturate(160%);
}`
      : "";

  const hostVarsCss = `\n.pact-wallet-root {
  display: contents;
  font-family: var(--pact-wallet-font, var(--font-sans));
  color: var(--foreground);
  -webkit-font-smoothing: antialiased;
}`;

  return `${baseCss}${shadowVarsCss}${glassCss}${hostVarsCss}`;
}
