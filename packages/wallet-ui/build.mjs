// Builds `@pact-toolbox/wallet-ui` framework-agnostic Shadow DOM / Custom Elements
// bundle into `packages/wallet-ui/dist` so React, Next.js, Rsbuild, and Vanilla apps
// can import `@pact-toolbox/wallet-ui` or `@pact-toolbox/wallet-ui/elements` without
// needing a Barq compiler.

import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");
const playgroundNodeModules = join(repoRoot, "playground", "node_modules");

const cargo = readFileSync(join(repoRoot, "Cargo.toml"), "utf8");
const version = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo)[1];

const { build } = await import(pathToFileURL(join(playgroundNodeModules, "vite", "dist", "node", "index.js")).href);
const barqMod = await import(pathToFileURL(join(playgroundNodeModules, "@barqjs", "vite", "dist", "index.js")).href);
const barq = barqMod.default ?? barqMod.barq;

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });

const playgroundImporter = join(repoRoot, "playground", "src", "main.tsx");

function resolveFromPlayground() {
  return {
    name: "wallet-ui:resolve-from-playground",
    async resolveId(source, importer, opts) {
      if (!importer || source.startsWith(".") || source.startsWith("/") || source.startsWith("\0")) {
        return null;
      }
      if (source === "@pact-toolbox/dev-wallet" || source === "@pact-toolbox/wallet") {
        return null;
      }
      const direct = await this.resolve(source, importer, { ...opts, skipSelf: true });
      if (direct) return direct;
      return this.resolve(source, playgroundImporter, { ...opts, skipSelf: true });
    },
  };
}

await build({
  configFile: false,
  root: join(repoRoot, "playground"),
  plugins: [barq(), resolveFromPlayground()],
  build: {
    outDir: dist,
    emptyOutDir: true,
    target: "es2022",
    minify: true,
    cssCodeSplit: false,
    lib: {
      entry: join(here, "src", "elements.ts"),
      formats: ["es"],
      fileName: () => "elements.js",
      cssFileName: "styles",
    },
    rollupOptions: {
      external: ["@pact-toolbox/dev-wallet", "@pact-toolbox/wallet"],
    },
  },
});

// Embed the compiled CSS inside elements.js so Shadow DOM mounts are 100%
// self-contained in React, Next.js, Rsbuild, and Vanilla apps with zero CSS setup.
const compiledCss = readFileSync(join(dist, "styles.css"), "utf8");
const elementsPath = join(dist, "elements.js");
const elementsJs = readFileSync(elementsPath, "utf8");
writeFileSync(
  elementsPath,
  `globalThis.__PACT_WALLET_UI_CSS__ = ${JSON.stringify(compiledCss)};\n${elementsJs}`,
);

const dts = `import type { DevAccount, DevWallet, Review } from "@pact-toolbox/dev-wallet";
import type { WalletRegistry } from "@pact-toolbox/wallet";

export declare const FUND_AMOUNT: "20.0";

export type MountHandle<P> = (() => void) & {
  update(next: Partial<P>): void;
};

export interface WalletTransferRequest {
  readonly from: string;
  readonly fromKey: string;
  readonly to: string;
  readonly amount: string;
  readonly chain: number;
}

export type WalletThemePresetName = "default" | "midnight" | "kadena" | "emerald" | "violet" | "minimal";
export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});

export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  readonly mode?: WalletThemeMode;
  readonly base?: string;
  readonly accent?: string;
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly surface?: "solid" | "glass";
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  readonly monoFontFamily?: string;
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

export interface WalletUiBranding {
  readonly appName?: string;
  readonly appIcon?: string;
  readonly title?: string;
  readonly description?: string;
  readonly connectLabel?: string;
  readonly disclaimer?: string;
  readonly learnMoreUrl?: string;
  readonly triggerVariant?: "pill" | "rounded" | "minimal";
  readonly showBalance?: boolean;
  readonly showAvatar?: boolean;
  readonly showNetwork?: boolean;
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  readonly walletIcons?: Readonly<Record<string, string>>;
}

export declare const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>>;
export declare function createWalletTheme(input?: WalletUiTheme | WalletThemePresetName): WalletUiTheme;
export declare function buildWalletThemeCss(input?: WalletUiTheme | WalletThemePresetName, scope?: string): string;

export interface WalletViewProps {
  wallet: DevWallet;
  accounts: readonly DevAccount[];
  chains: readonly number[];
  chain: number;
  activeAccount?: string;
  onSelectAccount?: (name: string) => void;
  networkLabel?: string;
  balances: (accounts: readonly string[]) => Promise<ReadonlyMap<string, (string | null)[]>>;
  total: (values: readonly string[]) => Promise<string | null>;
  fund?: (account: string, key: string, chain: number) => Promise<void>;
  transfer?: (request: WalletTransferRequest) => Promise<void>;
  version: number;
}

export type ThemedWalletViewProps = WalletViewProps & {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
};

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly pairingUri?: string | null;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export interface AccountPickerProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly balance?: string;
  readonly pairingUri?: string | null;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export interface ConnectionApprovalRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly networkId: string;
  readonly accounts: readonly import("@pact-toolbox/wallet").Account[];
  readonly preferredAccount?: string;
}

export interface ExternalSigningRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly reviews: readonly Review[];
}

export interface ExternalSigningResult {
  readonly approved: boolean;
  readonly autoApprove: boolean;
}

export declare function approveSigning(reviews: readonly Review[]): Promise<boolean[]>;
export declare function approveExternalSigning(req: ExternalSigningRequest): Promise<ExternalSigningResult>;
export declare function requestConnection(req: ConnectionApprovalRequest): Promise<readonly import("@pact-toolbox/wallet").Account[] | null>;
export declare function requestUnlock(wallet: DevWallet, names: readonly string[]): Promise<boolean>;
export declare function mountDevWallet(container: HTMLElement | undefined, props: ThemedWalletViewProps): MountHandle<ThemedWalletViewProps>;
export declare function mountConnectDialog(container: HTMLElement | undefined, props: ConnectDialogProps): MountHandle<ConnectDialogProps>;
export declare function mountAccountPicker(container: HTMLElement | undefined, props: AccountPickerProps): MountHandle<AccountPickerProps>;
export declare function registerWalletElements(): void;
`;

writeFileSync(join(dist, "elements.d.ts"), dts);

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/wallet-ui",
      description:
        "Framework-agnostic Kadena wallet UI (connect dialog, account picker, signing approval, and dev wallet panel) in an isolated shadow root",
      version,
      type: "module",
      license: "BSD-3-Clause",
      exports: {
        ".": { types: "./elements.d.ts", default: "./elements.js" },
        "./elements": { types: "./elements.d.ts", default: "./elements.js" },
        "./styles.css": "./styles.css",
      },
      dependencies: {
        "@pact-toolbox/dev-wallet": `^${version}`,
        "@pact-toolbox/wallet": `^${version}`,
      },
    },
    null,
    2,
  )}\n`,
);
