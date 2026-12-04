import { ArcProvider } from "@barqjs/arc";
import { enableShadowDOM } from "@barqjs/aria";
import { withPortalTarget } from "@barqjs/aria/overlays";
import { type Child, createEffect, createSignal } from "@barqjs/core";
import { mirrorDocumentStyles } from "@barqjs/css";
import { render } from "@barqjs/web";

import {
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiTheme,
  buildWalletThemeCss,
  createWalletTheme,
} from "./theme.ts";
import type { MountHandle } from "./types.ts";

declare const __PACT_WALLET_UI_CSS__: string | undefined;

type ThemeInput = WalletUiTheme | WalletThemePresetName | undefined;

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

export function mountInShadow<P extends { readonly theme?: ThemeInput }>(
  container: HTMLElement | undefined,
  initialProps: P,
  content: (props: () => P) => Child,
): MountHandle<P> {
  const created = container === undefined;
  const host = container ?? document.createElement("div");
  const doc = host.ownerDocument;
  if (created) doc.body.append(host);

  enableShadowDOM();
  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });

  // The package's own build replaces this identifier with its compiled
  // stylesheet; under a barq host it is undefined and the document's styles
  // are mirrored instead.
  const bundledCss = typeof __PACT_WALLET_UI_CSS__ === "string" ? __PACT_WALLET_UI_CSS__ : undefined;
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

export function defineWalletElement<P extends { readonly theme?: ThemeInput }>(
  tag: string,
  mounter: (host: HTMLElement, props: P) => MountHandle<P>,
): void {
  if (typeof customElements === "undefined" || customElements.get(tag) !== undefined) return;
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
