import type { ReactNode } from "react";
import { PactDevWallet } from "@pact-toolbox/unplugin/next/dev-wallet";

export const metadata = {
  title: "{{name}}",
};

export default function RootLayout({ children }: { readonly children: ReactNode }) {
  return (
    <html lang="en">
      <body>
        {children}
        <PactDevWallet />
      </body>
    </html>
  );
}
