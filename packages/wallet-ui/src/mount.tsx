import { ArcProvider } from "@barqjs/arc";
import { withPortalTarget } from "@barqjs/aria/overlays";
import { type Child, createEffect, createSignal } from "@barqjs/core";
import { mirrorDocumentStyles } from "@barqjs/css";
import { render } from "@barqjs/web";

import { AccountPicker, type AccountPickerProps } from "./account-picker.tsx";
import { ConnectDialog, type ConnectDialogProps } from "./connect-dialog.tsx";
import {
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiTheme,
  buildWalletThemeCss,
  createWalletTheme,
} from "./theme.ts";
import { WalletView, type WalletViewProps } from "./wallet-view.tsx";

/**
 * Handle returned by `mountAccountPicker`, `mountConnectDialog`, and
 * `mountDevWallet`. Call it directly to unmount, or call `.update(partial)`
 * to update props (including `theme`, `branding`, `balance`, and modal state)
 * reactively without tearing down the shadow root or closing open overlays.
 */
export type MountHandle<P> = (() => void) & {
  update(next: Partial<P>): void;
};

type ThemeInput = WalletUiTheme | WalletThemePresetName | undefined;

export type ThemedWalletViewProps = WalletViewProps & {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
};

function detectDark(doc: Document, win: Window | null): boolean {
  const el = doc.documentElement;
  if (el.classList.contains("dark") || el.dataset.theme === "dark") return true;
  if (el.classList.contains("light") || el.dataset.theme === "light") return false;
  return win?.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
}

function syncDarkMode(
  shell: HTMLElement,
  doc: Document,
  getMode: () => WalletThemeMode,
): { apply: () => void; stop: () => void } {
  const win = doc.defaultView;
  const apply = (): void => {
    const mode = getMode();
    const isDark = mode === "dark" ? true : mode === "light" ? false : detectDark(doc, win);
    shell.classList.toggle("dark", isDark);
  };
  apply();

  const cleanups: (() => void)[] = [];
  if (typeof MutationObserver !== "undefined") {
    const observer = new MutationObserver(apply);
    observer.observe(doc.documentElement, {
      attributes: true,
      attributeFilter: ["class", "data-theme"],
    });
    cleanups.push(() => observer.disconnect());
  }
  const mq = win?.matchMedia?.("(prefers-color-scheme: dark)");
  if (mq !== undefined) {
    mq.addEventListener("change", apply);
    cleanups.push(() => mq.removeEventListener("change", apply));
  }
  return {
    apply,
    stop: () => {
      for (const stop of cleanups) stop();
    },
  };
}

function mountInShadow<P extends { readonly theme?: ThemeInput }>(
  container: HTMLElement | undefined,
  initialProps: P,
  content: (props: () => P) => Child,
): MountHandle<P> {
  const created = container === undefined;
  const host = container ?? document.createElement("div");
  const doc = host.ownerDocument;
  if (created) doc.body.append(host);

  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });

  // Inject self-contained compiled CSS when present (prebuilt dist/elements.js),
  // otherwise mirror document styles (Vite dev / Barq host).
  const bundledCss = (globalThis as { __PACT_WALLET_UI_CSS__?: string }).__PACT_WALLET_UI_CSS__;
  let bundledStyleEl: HTMLStyleElement | undefined;
  let stopMirror: (() => void) | undefined;

  if (typeof bundledCss === "string" && bundledCss.length > 0) {
    bundledStyleEl = doc.createElement("style");
    bundledStyleEl.dataset.pactWalletUi = "styles";
    bundledStyleEl.textContent = bundledCss;
    root.append(bundledStyleEl);
  } else {
    stopMirror = mirrorDocumentStyles(root);
  }

  const themeStyleEl = doc.createElement("style");
  themeStyleEl.dataset.pactWalletUi = "theme";
  root.append(themeStyleEl);

  const shell = doc.createElement("div");
  shell.className = "pact-wallet-root";

  const view = doc.createElement("div");
  view.style.display = "contents";
  const overlays = doc.createElement("div");
  shell.append(view, overlays);
  root.append(shell);

  const [propsBox, setPropsBox] = createSignal<{ readonly current: P }>({ current: initialProps });
  const props = () => propsBox().current;

  let currentMode: WalletThemeMode = "auto";
  const darkSync = syncDarkMode(shell, doc, () => currentMode);

  function applyTheme(input: ThemeInput): void {
    const resolved = createWalletTheme(input);
    currentMode = resolved.mode;
    shell.dataset.density = resolved.density;
    shell.dataset.surface = resolved.surface;
    themeStyleEl.textContent = buildWalletThemeCss(resolved, ":host, .pact-wallet-root");
    darkSync.apply();
  }

  applyTheme(initialProps.theme);

  // The provider sits inside the portal target so confirm dialogs and toasts open inside the shadow root,
  // with `colorScheme={false}` so we never mutate the host app's `<html>` class or `<head>` theme.
  const dispose = render(
    () => {
      createEffect(
        () => props().theme,
        (nextTheme) => applyTheme(nextTheme),
      );
      return withPortalTarget(
        () => overlays,
        () => <ArcProvider colorScheme={false}>{content(props)}</ArcProvider>,
      ) as never;
    },
    view,
  );

  const unmount = (() => {
    dispose();
    darkSync.stop();
    stopMirror?.();
    bundledStyleEl?.remove();
    themeStyleEl.remove();
    shell.remove();
    if (created) host.remove();
  }) as MountHandle<P>;

  unmount.update = (next: Partial<P>): void => {
    setPropsBox((prev) => ({ current: { ...prev.current, ...next } }));
  };

  return unmount;
}

/**
 * Mounts the development wallet panel into `container`'s shadow root (or a
 * newly appended host element on `document.body` when omitted).
 */
export function mountDevWallet(
  container: HTMLElement | undefined,
  props: ThemedWalletViewProps,
): MountHandle<ThemedWalletViewProps> {
  return mountInShadow(container, props, (p) => (
    <WalletView
      wallet={p().wallet}
      accounts={p().accounts}
      chains={p().chains}
      chain={p().chain}
      activeAccount={p().activeAccount}
      onSelectAccount={p().onSelectAccount}
      networkLabel={p().networkLabel}
      balances={p().balances}
      total={p().total}
      fund={p().fund}
      transfer={p().transfer}
      version={p().version}
    />
  ));
}

/** Mounts the wallet connect dialog in an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountInShadow(container, props, (p) => (
    <ConnectDialog
      registry={p().registry}
      networkId={p().networkId}
      open={p().open}
      onOpenChange={p().onOpenChange}
      onConnected={p().onConnected}
      pairingUri={p().pairingUri}
      branding={p().branding}
      theme={p().theme}
    />
  ));
}

/** Mounts the account picker button and popover in an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps> {
  return mountInShadow(container, props, (p) => (
    <AccountPicker
      registry={p().registry}
      networkId={p().networkId}
      balance={p().balance}
      pairingUri={p().pairingUri}
      connectOpen={p().connectOpen}
      onConnectOpenChange={p().onConnectOpenChange}
      branding={p().branding}
      theme={p().theme}
    />
  ));
}

/**
 * Registers framework-agnostic Custom Elements (`<pact-dev-wallet>`,
 * `<pact-wallet-connect>`, `<pact-account-picker>`) so React, Vue, Svelte, or
 * plain HTML apps can drop them into markup and pass `props`.
 */
export function registerWalletElements(): void {
  if (typeof customElements === "undefined" || typeof HTMLElement === "undefined") return;

  function define<P extends { readonly theme?: ThemeInput }>(
    tag: string,
    mounter: (host: HTMLElement, props: P) => MountHandle<P>,
  ): void {
    if (customElements.get(tag) !== undefined) return;
    class WalletElement extends HTMLElement {
      #props: P | undefined;
      #handle: MountHandle<P> | undefined;

      get props(): P | undefined {
        return this.#props;
      }

      set props(value: P | undefined) {
        this.#props = value;
        if (value === undefined) {
          this.#handle?.();
          this.#handle = undefined;
        } else if (this.#handle !== undefined) {
          this.#handle.update(value);
        } else if (this.isConnected) {
          this.#handle = mounter(this, value);
        }
      }

      connectedCallback(): void {
        if (this.#handle === undefined && this.#props !== undefined) {
          this.#handle = mounter(this, this.#props);
        }
      }

      disconnectedCallback(): void {
        this.#handle?.();
        this.#handle = undefined;
      }
    }
    customElements.define(tag, WalletElement);
  }

  define<ThemedWalletViewProps>("pact-dev-wallet", mountDevWallet);
  define<ConnectDialogProps>("pact-wallet-connect", mountConnectDialog);
  define<AccountPickerProps>("pact-account-picker", mountAccountPicker);
}
