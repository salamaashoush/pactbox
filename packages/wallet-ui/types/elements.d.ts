import type { DevAccount, DevWallet, Review } from "@pact-toolbox/dev-wallet";
import type { Account, WalletRegistry } from "@pact-toolbox/wallet";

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
  readonly accounts: readonly Account[];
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
export declare function requestConnection(req: ConnectionApprovalRequest): Promise<readonly Account[] | null>;
export declare function requestUnlock(wallet: DevWallet, names: readonly string[]): Promise<boolean>;
export declare function mountDevWallet(
  container: HTMLElement | undefined,
  props: ThemedWalletViewProps,
): MountHandle<ThemedWalletViewProps>;
export declare function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps>;
export declare function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps>;
export declare function registerWalletElements(): void;
