import { ArcProvider } from "@barqjs/arc";
import { withPortalTarget } from "@barqjs/aria/overlays";
import { mirrorDocumentStyles } from "@barqjs/css";
import { render } from "@barqjs/web";

import { WalletView, type WalletViewProps } from "../views/WalletView.tsx";
import { THEME } from "../theme.ts";

/**
 * The development wallet mounted into `host`'s own shadow root, so it works
 * inside a page of any framework without sharing the page's styles: its
 * classes and tokens are mirrored in, and its dialogs open inside the root.
 * Returns what unmounts it.
 */
export function mountDevWallet(host: HTMLElement, props: WalletViewProps): () => void {
  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });
  const stopStyles = mirrorDocumentStyles(root);
  const view = document.createElement("div");
  const overlays = document.createElement("div");
  root.append(view, overlays);
  // The provider inside the target: its confirm and toasts open in the root too.
  const dispose = render(
    () =>
      withPortalTarget(
        () => overlays,
        () => (
          <ArcProvider theme={THEME} density="compact">
            <WalletView {...props} />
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
  };
}
