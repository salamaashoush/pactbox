import { ArcProvider } from "@barqjs/arc";
import { withPortalTarget } from "@barqjs/aria/overlays";
import type { Child } from "@barqjs/core";
import { mirrorDocumentStyles } from "@barqjs/css";
import { render } from "@barqjs/web";

import { AccountPicker, type AccountPickerProps } from "./account-picker.tsx";
import { ConnectDialog, type ConnectDialogProps } from "./connect-dialog.tsx";
import { WALLET_THEME } from "./styles.ts";
import { WalletView, type WalletViewProps } from "./wallet-view.tsx";

function mountInShadow(container: HTMLElement | undefined, content: () => Child): () => void {
  const created = container === undefined;
  const host = container ?? document.createElement("div");
  if (created) document.body.append(host);
  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });
  const stopStyles = mirrorDocumentStyles(root);
  const view = document.createElement("div");
  const overlays = document.createElement("div");
  root.append(view, overlays);
  // The provider sits inside the portal target so confirm dialogs and toasts open inside the shadow root.
  const dispose = render(
    () =>
      withPortalTarget(
        () => overlays,
        () => (
          <ArcProvider theme={WALLET_THEME} density="compact">
            {content()}
          </ArcProvider>
        ),
      ) as never,
    view,
  );
  return () => {
    dispose();
    stopStyles();
    view.remove();
    overlays.remove();
    if (created) host.remove();
  };
}

/**
 * Mounts the development wallet panel into `container`'s shadow root (or a
 * newly appended host element on `document.body` when omitted). Returns the
 * unmount callback.
 */
export function mountDevWallet(
  container: HTMLElement | undefined,
  props: WalletViewProps,
): () => void {
  return mountInShadow(container, () => <WalletView {...props} />);
}

/** Mounts the wallet connect dialog in an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): () => void {
  return mountInShadow(container, () => <ConnectDialog {...props} />);
}

/** Mounts the account picker button and popover in an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): () => void {
  return mountInShadow(container, () => <AccountPicker {...props} />);
}

/**
 * Registers framework-agnostic Custom Elements (`<pact-dev-wallet>`,
 * `<pact-wallet-connect>`, `<pact-account-picker>`) so React, Vue, Svelte, or
 * plain HTML apps can drop them into markup and pass `props`.
 */
export function registerWalletElements(): void {
  if (typeof customElements === "undefined" || typeof HTMLElement === "undefined") return;

  function define<P>(tag: string, mounter: (host: HTMLElement, props: P) => () => void): void {
    if (customElements.get(tag) !== undefined) return;
    class WalletElement extends HTMLElement {
      #props: P | undefined;
      #unmount: (() => void) | undefined;

      get props(): P | undefined {
        return this.#props;
      }

      set props(value: P | undefined) {
        this.#props = value;
        this.#remount();
      }

      connectedCallback(): void {
        this.#remount();
      }

      disconnectedCallback(): void {
        this.#unmount?.();
        this.#unmount = undefined;
      }

      #remount(): void {
        this.#unmount?.();
        this.#unmount = undefined;
        if (this.isConnected && this.#props !== undefined) {
          this.#unmount = mounter(this, this.#props);
        }
      }
    }
    customElements.define(tag, WalletElement);
  }

  define<WalletViewProps>("pact-dev-wallet", mountDevWallet);
  define<ConnectDialogProps>("pact-wallet-connect", mountConnectDialog);
  define<AccountPickerProps>("pact-account-picker", mountAccountPicker);
}
