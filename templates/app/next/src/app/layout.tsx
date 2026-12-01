/// <reference types="@pact-toolbox/unplugin/client" />
import type { ReactNode } from "react";
import { PactDevWallet } from "@pact-toolbox/unplugin/next/dev-wallet";

export const metadata = {
  title: "{{name}}",
};

export default function RootLayout({ children }: { readonly children: ReactNode }) {
  return (
    <html lang="en">
      <body style={{ margin: 0, background: "#0b0f17" }}>
        {children}
        <PactDevWallet />
      </body>
    </html>
  );
}
