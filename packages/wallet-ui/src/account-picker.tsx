import {
  Badge,
  Popover,
  PopoverAnchor,
  PopoverContent,
  Stack,
  Text,
} from "@barqjs/arc";
import { For, Show, createSignal, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { Account, WalletRegistry } from "@pact-toolbox/wallet";

import { ConnectDialog } from "./connect-dialog.tsx";
import { walletStyles } from "./styles.ts";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { AccountAvatar } from "./wallet-icons.tsx";

export interface AccountPickerProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  /** Optional formatted balance string for the active account (e.g. `"1,000.00 KDA"`). */
  readonly balance?: string;
  /** Optional WalletConnect pairing URI passed through to `ConnectDialog`. */
  readonly pairingUri?: string | null;
  /** Optional controlled open state for the embedded `ConnectDialog`. */
  readonly connectOpen?: boolean;
  /** Called whenever the embedded `ConnectDialog` opens or closes. */
  readonly onConnectOpenChange?: (open: boolean) => void;
  /** Optional branding, copy, trigger style, and per-wallet overrides. */
  readonly branding?: WalletUiBranding;
  /** Optional theme preset or custom token overrides (applied by `mountAccountPicker`). */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const short = (account: string): string =>
  account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

/**
 * Ecosystem-grade account button and connected-wallet popover over a
 * `WalletRegistry`: opens the `ConnectDialog` modal when disconnected; when
 * connected displays avatar, live balance, copyable address, account switcher,
 * Switch Wallet, and Disconnect.
 */
export function AccountPicker(props: AccountPickerProps) {
  const [activeWallet, setActiveWallet] = createSignal(props.registry.active);
  const [accounts, setAccounts] = createSignal<readonly Account[]>(props.registry.accounts);
  const [selected, setSelected] = createSignal<Account | null>(props.registry.account);
  const [network, setNetwork] = createSignal(props.registry.network);
  const [menuOpen, setMenuOpen] = createSignal(false);
  const [internalConnectOpen, setInternalConnectOpen] = createSignal(false);
  const [copiedAddr, setCopiedAddr] = createSignal<string | null>(null);

  function connectOpen(): boolean {
    return props.connectOpen ?? internalConnectOpen();
  }

  function setConnectOpen(next: boolean): void {
    setInternalConnectOpen(next);
    props.onConnectOpenChange?.(next);
  }

  function sync(): void {
    setActiveWallet(props.registry.active);
    setAccounts(props.registry.accounts);
    setSelected(props.registry.account);
    setNetwork(props.registry.network);
  }

  onSettled(() => {
    sync();
    return props.registry.onChange(sync);
  });

  function choose(account: Account): void {
    props.registry.selectAccount(account);
    setMenuOpen(false);
  }

  function copyAddress(accountName: string): void {
    void navigator.clipboard?.writeText(accountName).catch(() => {});
    setCopiedAddr(accountName);
    setTimeout(() => {
      if (copiedAddr() === accountName) setCopiedAddr(null);
    }, 1500);
  }

  function switchWallet(): void {
    setMenuOpen(false);
    setConnectOpen(true);
  }

  async function disconnect(): Promise<void> {
    setMenuOpen(false);
    await props.registry.disconnect();
  }

  function label(): string {
    const current = selected();
    if (current === null) return activeWallet()?.name ?? "Connected";
    return current.label ?? short(current.accountName);
  }

  function connectTriggerClass(): string {
    const variant = props.branding?.triggerVariant ?? "pill";
    if (variant === "rounded") return `${walletStyles.connectTrigger} ${walletStyles.connectTriggerRounded}`;
    if (variant === "minimal") return `${walletStyles.connectTrigger} ${walletStyles.connectTriggerMinimal}`;
    return walletStyles.connectTrigger;
  }

  function triggerClass(): string {
    const variant = props.branding?.triggerVariant ?? "pill";
    if (variant === "rounded") return `${walletStyles.pickerTrigger} ${walletStyles.pickerTriggerRounded}`;
    if (variant === "minimal") return `${walletStyles.pickerTrigger} ${walletStyles.pickerTriggerMinimal}`;
    return walletStyles.pickerTrigger;
  }

  return (
    <>
      <Show
        when={activeWallet() !== null}
        fallback={
          <button
            type="button"
            part="trigger"
            class={connectTriggerClass()}
            onClick={() => setConnectOpen(true)}
          >
            <WalletIcon size={15} aria-hidden="true" />
            <span>{props.branding?.connectLabel ?? "Connect wallet"}</span>
          </button>
        }
      >
        <Popover isOpen={menuOpen()} onOpenChange={setMenuOpen}>
          <PopoverAnchor>
            <button
              type="button"
              part="trigger"
              class={triggerClass()}
              onClick={() => setMenuOpen(!menuOpen())}
            >
              <Show when={props.branding?.showBalance !== false && props.balance}>
                {(bal) => <span class={walletStyles.pickerBalChip}>{bal()}</span>}
              </Show>
              <Show when={props.branding?.showAvatar !== false}>
                <AccountAvatar seed={selected()?.accountName ?? label()} label={label()} size={20} />
              </Show>
              <span>{label()}</span>
              <ChevronDown size={14} aria-hidden="true" />
            </button>
          </PopoverAnchor>
          <PopoverContent
            placement="bottom end"
            part="popover"
            class={walletStyles.pickerPopover}
            aria-label="Connected wallet accounts"
          >
            <Stack gap={2.5}>
              <div class={walletStyles.pickerHero}>
                <span class={walletStyles.walletTileLeft}>
                  <AccountAvatar seed={selected()?.accountName ?? label()} label={label()} size={32} />
                  <span class={walletStyles.walletTileText}>
                    <span class={walletStyles.walletTileName}>{label()}</span>
                    <span class={walletStyles.walletTileSub} title={selected()?.accountName ?? ""}>
                      {selected() ? short(selected()!.accountName) : (activeWallet()?.name ?? "Connected")}
                    </span>
                  </span>
                </span>
                <Stack gap={1}>
                  <Badge variant="secondary">{network()?.networkId || props.networkId}</Badge>
                  <Show when={selected()}>
                    {(acct) => (
                      <button
                        type="button"
                        aria-label={`Copy ${acct().accountName}`}
                        title="Copy address"
                        class={walletStyles.pickerIconBtn}
                        onClick={() => copyAddress(acct().accountName)}
                      >
                        {copiedAddr() === acct().accountName ? <Check size={14} /> : <Copy size={14} />}
                      </button>
                    )}
                  </Show>
                </Stack>
              </div>

              <Show when={props.balance}>
                {(bal) => (
                  <div style={{ display: "flex", "justify-content": "space-between", "align-items": "baseline", padding: "0 4px" }}>
                    <Text as="span" size="xs" color="muted">
                      Balance
                    </Text>
                    <Text as="span" size="sm" weight="semibold" numeric>
                      {bal()}
                    </Text>
                  </div>
                )}
              </Show>

              <Show when={accounts().length > 1}>
                <Stack gap={1}>
                  <span class={walletStyles.connectSectionLabel}>
                    {`${activeWallet()?.name ?? "Wallet"} accounts`}
                  </span>
                  <div class={walletStyles.pickerAcctList} role="list" aria-label="Accounts">
                    <For each={accounts()}>
                      {(a) => {
                        const isCurrent = () =>
                          selected()?.accountName === a.accountName &&
                          selected()?.networkId === a.networkId &&
                          selected()?.contract === a.contract;
                        return (
                          <button
                            type="button"
                            role="listitem"
                            class={
                              isCurrent()
                                ? `${walletStyles.pickerAcctRow} ${walletStyles.pickerAcctRowActive}`
                                : walletStyles.pickerAcctRow
                            }
                            onClick={() => choose(a)}
                          >
                            <span class={walletStyles.walletTileLeft}>
                              <AccountAvatar seed={a.accountName} label={a.label ?? a.accountName} size={24} />
                              <span class={walletStyles.walletTileText}>
                                <span class={walletStyles.walletTileName}>
                                  {a.label ?? short(a.accountName)}
                                </span>
                                <span class={walletStyles.walletTileSub} title={a.accountName}>
                                  {short(a.accountName)}
                                </span>
                              </span>
                            </span>
                            <Show when={isCurrent()}>
                              <Check size={14} class={walletStyles.activeGlyph} aria-label="active" />
                            </Show>
                          </button>
                        );
                      }}
                    </For>
                  </div>
                </Stack>
              </Show>

              <div class={walletStyles.pickerFooter}>
                <button
                  type="button"
                  class={walletStyles.pickerActionBtn}
                  onClick={switchWallet}
                >
                  <ArrowLeftRight size={13} aria-hidden="true" />
                  <span>Switch wallet</span>
                </button>
                <button
                  type="button"
                  class={`${walletStyles.pickerActionBtn} ${walletStyles.pickerActionGhost}`}
                  onClick={() => void disconnect()}
                >
                  <LogOut size={13} aria-hidden="true" />
                  <span>Disconnect</span>
                </button>
              </div>
            </Stack>
          </PopoverContent>
        </Popover>
      </Show>
      <ConnectDialog
        registry={props.registry}
        networkId={props.networkId}
        open={connectOpen()}
        onOpenChange={setConnectOpen}
        pairingUri={props.pairingUri}
        branding={props.branding}
        theme={props.theme}
      />
    </>
  );
}
