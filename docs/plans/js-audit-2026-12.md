# JS layer audit, December 2026

An audit of the JavaScript and TypeScript that landed in the week before
2026-12-04 without review: `packages/*`, `playground/`, `explorer/`,
`editors/` and the TS-facing side of `kda-pact-bindings`. It checks the
code against `CLAUDE.md` and the decisions in `js-layer.md`,
`js-testing-and-bundlers.md`, `lsp-editors-and-playground.md` and
`../../playground/DESIGN.md`.

Method: searches for crypto, payload parsing, decimal arithmetic, aliases,
suppressions and network handling across about 50,000 lines, and a read
of every signing path. All four app templates (`pact new` with
react-vite, vanilla-vite, react-rsbuild and next, linked to the workspace
packages) were built for production with `PACT_NETWORK=testnet`. Each
output directory was scanned for the twelve development secrets, as hex
text and as raw bytes, and for dev wallet code. The react-vite template was also run under
`vite` against `pact dev` and driven in a browser: connect the dev wallet,
sign, send, read back, show the balance.

Line numbers are as of the audit; fixed items name their commit.

## High

1. Production bundles shipped the development wallet. Every template
   imported `DevWallet` and `injectDevWalletProvider` from app code
   (`templates/app/react-vite/src/App.tsx:2,11,27-32`, the same in
   react-rsbuild, next and vanilla-vite) and listed both packages as
   runtime dependencies. The react-vite build carried the dev wallet's
   controller, worker and 239 KB gzip wasm. `js-layer.md` decided the dev
   wallet is injected only into development builds by the bundler plugin.
   Fixed in `1891553`: the plugin's dev module mounts and announces the
   wallet, production gets an empty module, templates import no dev wallet
   code. Rsbuild and Next output now holds none of it; Vite output still
   emits the unreferenced worker and wasm files (Medium 1).

2. The dev wallet never worked in any template. `virtual:pact-toolbox/dev-wallet`
   exported public keys only (`packages/unplugin/src/virtual.ts:171-178`),
   which `holdDevAccounts` refuses, the failure was swallowed by `void`,
   Vite's injected script ran after the app module had read the global,
   and Vite pre-bundled `@pact-toolbox/wasm` and `@pact-toolbox/dev-wallet`
   away from their wasm files (the page rendered nothing). Fixed in
   `1891553`; verified end to end in a browser.

3. Three of four templates could not build. webpack and Rspack read
   `virtual:` as a URI scheme before aliases apply
   (`packages/unplugin/src/webpack-core.ts:201-202`, `rsbuild.ts:111-112,137-138`,
   `next.ts:121-122`), so Rsbuild and Next failed with
   `UnhandledSchemeError`; Vite refused the runtime's top-level await under
   its default targets; Next could not resolve generated code's `.js`
   specifiers and could not prerender without `@pact-toolbox/node`, and the
   Next template lacked `@types/node`. The adapter tests mock the compilers,
   which is how this passed `just unplugin-check`. Fixed in `9f86600`; all
   four templates build for production.

4. The runtime wasm carries a development secret, and the scan cannot see
   it. `@pact-toolbox/wasm` links `kda_chainweb_version::DEV_OPERATOR`
   (`crates/kda-chainweb-version/src/versions.rs:81-86`) through
   `funding()` (`:91-97`) and the accounts flow
   (`crates/kda-pact-accounts/src/fund.rs:163`), so every production app
   ships sender00's secret (`251a920c...`, found in all four template
   builds). The production scan skips `.wasm` and every binary asset
   (`packages/unplugin/src/scan.ts:9-22`) and only matches hex text, so it
   passes. The key is published and funds only development networks, but
   the guard meant to keep development keys out of production does not
   hold. Fixed in `0a9d23b`: funding names the operator by public key,
   its secret lives only in `kda-pact-network`'s genesis, and the
   runtime asks its signer. `589d36f`: the scan reads every file as
   bytes, hex in any case and raw. `just secrets-check` finds none of the
   ten genesis secrets in the built wasm or node addon (sender00's hex
   was in both before). `f73f4cb`: the scan also finds each key, as raw
   bytes or hex text, in base64 and base64url at all three byte
   alignments, which is how a bundler inlines a small asset as a data URL.

5. The playground turned on dev wallet signing for any custom network
   (`playground/src/App.tsx:2407-2410`), so a custom node reporting
   `testnet06` or another public id bypassed the opt-in `js-layer.md` 6.2
   requires. Fixed in `40fcb15`: the wallet switcher offers the confirmed
   opt-in for any non-local network.

## Medium

1. `@pact-toolbox/wallet-ui` is one entry. The connect dialog, account
   picker and approval dialogs ship with the dev wallet panel and all of
   barq and arc in one chunk (1.87 MB, 490 KB gzip in each template).
   `wallet-view.tsx:33-40` also imports `TESTNET` as a value from
   `@pact-toolbox/dev-wallet`, which pulls that module into production
   graphs, so Vite still emits the dev wallet's worker and wasm as
   unreferenced files. `js-layer.md` 9.2 wants the dev wallet and wallet UI
   as separate entries. The package also exports one file as both `.` and
   `./elements` (`packages/wallet-ui/build.mjs:119-120`), and its types are
   a hand-written copy of the source (`types/elements.d.ts`, 136 lines).
   Fixed in `c3d1e93`: `index.js` holds the connect dialog and account
   picker, `dev.js` the panel and its dialogs, each carrying its own
   stylesheet, and the declarations are emitted from source. A react-vite
   build for testnet06 went from 4.2 MB of assets to 1.7 MB with no dev
   wallet code, worker or wasm.

2. The playground has a second Chainweb client. `remoteCall` and
   `remoteDeploy` build route URLs (`playground/src/pact/remote.ts:266`),
   post `/local`, `/send` and `/poll` with raw `fetch` (`:271-338`) and run
   their own poll schedules (`:529-540`, `:673`), beside the runtime's
   `createClient`, `Call` machine and `pollWait`. Fixed: every runtime
   result carries `json`, the result as the node encodes it, which
   `shownResult` and the remote deploy read. Calls, sends and the deploy's
   `/local`, `/send` and `/poll` go through one paced client per node, and
   the deploy's poll waits come from Rust's `PollSchedule`. A preflight
   with signatures unchecked now carries a placeholder per missing
   signature in the runtime itself, as the in-process network already
   did. Only the genesis header read for journal keys still fetches
   directly.

3. The playground encodes quicksign in TypeScript. `toQuicksignWallet`
   parses quicksign requests and writes quicksign responses, outcome hashes
   included (`playground/src/pact/external-wallet.ts:46-71`), beside the
   codecs in `kda-pact-api`. Signatures are still verified twice in Rust
   (adapter and `verifyQuicksign`). Fixed: every sign request the session
   makes (`build`, `buildRemoteCall`, both deploys' `sign`) is a list of
   unsigned commands, and every answer a list of signed ones, checked in
   Rust against the command asked (`verifySigned`, `submit`,
   `deployAnswer`, `remoteDeployAnswer`). The playground signs through the
   `Wallet` interface, the dev wallet through `devWalletAdapter`, so
   `toQuicksignWallet` and `QuicksignWallet` are gone.

4. Three transports for one dev wallet. `@pact-toolbox/wallet-dev` holds
   a direct adapter (`index.ts`), a postMessage and BroadcastChannel bridge
   with sessions and its own client (`bridge.ts`, `client.ts`, 1,040
   lines), and a `window.kadena` provider over either
   (`provider.ts`, 418 lines), none of which `js-layer.md` describes. The
   provider also accepts Chainweaver's `cmdSigDatas` on a KIP-15 method
   (`provider.ts:76-85`). Fixed in `f459cd0`: the provider carries the
   sessions and approval hooks, the playground hands each same-origin
   preview its own, and the bridge, its client and `cmdSigDatas` went.
   `a939754` fixed the registry disconnecting a provider whose own second
   reconnect (React's development double effect) had superseded the
   first.

5. Duplicate wallet types and errors. `@pact-toolbox/wallet` redeclares
   the runtime's command, quicksign and keyset types as `WalletRuntime`
   (`packages/wallet/src/types.ts:1-60`) and defines its own `WalletError`
   and `SignatureError` (`:117-131`), bridged by `makeWalletError`. Fixed:
   `packages/wallet/src/types.ts` imports the runtime's command, quicksign,
   keyset and key types from `@pact-toolbox/wasm`, derives `WalletRuntime`
   and `KeyDescriptor` from them, drops the duplicate `SignatureError`
   class, and keeps only the unloaded-runtime fallback `WalletError`.

6. The explorer is custom widgets on 800 lines of custom CSS
   (`explorer/src/styles.ts`, `exp-*` classes across seven views), with arc
   used only for theme tokens, where arc has data tables, description
   lists, hash display, stat cards and empty states. Fees are computed in
   floating point (`explorer/src/api.ts:1253-1260`). Fixed in `86f448d`:
   the views are arc's, on the playground's theme, and fees multiply the
   decimal text exactly.

7. `wallet-ui` styles itself: 1,567 lines in `src/styles.ts` where arc has
   approval review, description list and hash display patterns. Fixed in
   `9810272`, which also turned on aria's shadow DOM support, without which
   arc buttons in the shadow root ignored real clicks.

8. Untested critical paths. No real Rsbuild, Rspack, webpack or Next build
   runs in CI (High 3 went unnoticed); `packages/react` and
   `packages/wallet-ui` tests exist but no `just` recipe runs them; the
   announced-provider adapter had no test (now covered in `62aad59`).
   `wallets-check` now builds `wallet-ui` and `react` and runs both
   suites; the `wallet-ui` build reads Vite and the barq compiler from
   `playground/node_modules`, which CI does not install. `94e5bea`:
   `just templates-check` scaffolds the four templates, builds each with
   its bundler (vanilla also with Rspack and webpack) against the
   workspace packages, and scans the output; CI runs it. Open: CI cannot
   build `wallet-ui` until barq resolves without the `link:` checkout.

9. Bundle size after the arc migrations. The explorer's `explorer.js`
   went from 194.6 KB (50.2 KB gzip) to 942 KB (259 KB gzip), plus 209 KB
   of CSS (7.4 KB before), all embedded in `pact`; `wallet-ui`'s shipped
   `index.js` was 1.18 MB (265 KB gzip). Measured from source maps: no
   duplicate barq copies, no development builds, icons imported one per
   file, and tree shaking works (an app using only `Text` is 97 KB). The
   size is what the components reach statically:

   - aria's table and grid list import drag and drop whether or not a
     collection is draggable: 126 KB of the explorer, 78 KB of it
     `dnd/strings.ts`, every locale's announcements.
   - `ArcProvider` always renders the toast stack, the `confirm()` host
     with its form fields and the modal host, and installs themes from a
     table of every palette: 101 KB (sonner 18 KB, themes 34 KB).
   - `messages.ts` is one English object holding every arc component's
     words: 46 KB, included by any component that reads it.
   - `DataTable` and `List` together account for 330 KB through aria's
     collections and selection; without them and `ArcProvider` the
     explorer is 456 KB.

   Fixed in `2eaaa1f`: the wallet-ui build substituted its stylesheet for
   each of the two mentions of `__PACT_WALLET_UI_CSS__`, so every module
   carried it twice; `index.js` is now 1.0 MB (237 KB gzip) and `dev.js`
   2.2 MB (from 2.48 MB). The explorer has no fix on this side short of
   dropping arc's collections. The rest needs barq: drag and drop reached
   only through `dragAndDropHooks` (React Aria's `useDragAndDrop` shape),
   its strings per locale, the provider's hosts opt-in or mounted on first
   use, palettes imported rather than looked up by name, and each
   component's English words in its own module. Together that is about
   300 KB of the explorer's 942 KB.

Fixed medium items:

- Announced providers signed for whatever network the commands named,
  received both quicksign spellings, and reported `development` when they
  did not say (`packages/wallet/src/discovery.ts:240-256`, `:229`).
  `62aad59`: `batchNetwork` reads each payload's network in Rust and
  refuses a mismatch, shared with Ecko.
- The bridge and the dev wallet controller parsed quicksign JSON in
  TypeScript to find networks and keys (`packages/wallet-dev/src/bridge.ts:115-133`,
  `packages/dev-wallet/src/controller.ts:92-111`). `171860d`: both read
  Rust's `review`.
- `useBalance` built `coin.get-balance` and guessed the decimal's shape
  (`packages/react/src/hooks.ts:254-266,310-321`). `86dd158`: reads the
  runtime's `accounts().details`.
- `decimal()` and `time()` validated Pact syntax with regular expressions
  and formatted dates in TypeScript (`packages/runtime/src/values.ts:50-80`).
  `becc58f`: both call Rust (`kda-pact-bindings` `decimal`, `time`).
- Aliases: adapters exported default and named plugins, rsbuild a third
  name `pactToolbox`, virtual modules default exports, and the test
  network `getNetwork()`. `9f86600`, `2c62de5`.

## Low

Costs are new or changed lines.

1. Composed Pact code in the playground: `literal()` writes Pact string
   literals with `JSON.stringify` (`playground/src/pact/modules.ts:54`),
   used to build balance reads (`App.tsx:494,513,2948,2980`). Fixed:
   `readOn` and `remoteRead` accept message `data`, all balance and
   keyset reads use `(read-string ...)` / `(read-msg ...)` with data,
   and `literal()` is removed.
2. Display arithmetic on balances in floating point:
   `wallet-ui/src/approval.tsx`, `wallet-view.tsx`, `WalletPicker.tsx`,
   and the vanilla template's `formatKda`. Fixed: `wallet-ui` and the
   playground format decimal text through arc's `<FormattedNumber>`, and
   `formatKda` is gone.
3. Limits repeated in TypeScript: the testnet06 faucet's 100 cap
   (`FaucetView.tsx`, removed) and `fund`'s default amount
   (`packages/runtime/src/accounts.ts:117`). Fixed: `FundSource::default_amount`
   in `kda-pact-accounts` supplies the default when `amount` is omitted,
   and `accounts.ts` passes no hardcoded amount.
4. Toolchain glue parses JSON text from Rust (`packages/toolchain/src/index.ts:448-455,557`).
   Fixed: `kda-pact-toolchain-node`'s `TestHost::handle`, `redeploy`, and
   `projectInfo` return structured `Js` values directly across N-API, and
   `packages/toolchain/src/index.ts` drops all `JSON.parse` calls on Rust
   outputs.
5. `providerToWallet` invents a `keys-all` keyset for providers that return
   one account (`packages/wallet/src/discovery.ts:157-175`); Magic reports
   an empty network id before connecting (`packages/wallet-magic/src/index.ts:190-198`).
   Fixed: `Account.keyset` is optional and `providerToWallet` only sets it
   when supplied by the provider; `magicWallet.network()` throws
   `WalletError` when disconnected.
6. The Zed extension downloads `pact` without checking `SHA256SUMS`
   (`editors/zed/src/pact.rs:98-122`), which `pactup` does. About 40 lines.
7. `explorer/dist/` is committed build output, included with
   `include_str!` by `crates/kda-pact-server/src/explorer.rs:13-15`; a
   `build.rs` or a release step would keep generated files out of git.
   Owner: kda-pact-server.
8. The react-vite and react-rsbuild templates carry identical `App.tsx`
   copies. Fixed: deduplicated into one shared
   `templates/app/react/src/App.tsx` in `scaffold.rs`.
9. Fifteen `as unknown as` casts, nearly all at wasm loader seams; none
   hides a type error found in this audit. No `any`, `@ts-ignore` or
   `@ts-expect-error` remains; the three `eslint-disable` comments went in
   `6813427`.

10. A `pact dev` started by the Vite plugin outlived its parent: after the
    `vite` process was gone, `node .../toolchain/bin/pact.mjs dev
    --parent-pid <vite>` kept running and ignored SIGTERM until killed.
    Node runs the CLI on its main thread, and Tokio's signal handler
    chained Node's one-shot handler, which re-raises into Tokio's: the
    thread spun in signal handlers and never reached the `--parent-pid`
    watch. The plugin's SIGTERM on Vite's exit started it. `f501cdb`:
    `run_cli` gives SIGINT and SIGTERM their default action for the call;
    `88e646f` tests both ways a Vite process ends.

## Decisions needed

1. The operator key in the runtime (High 4). Either the runtime's accounts
   flow takes the operator's key from its caller (the toolchain, `pact dev`
   and the dev module have it) and `@pact-toolbox/wasm` links no secret, or
   the operator funding stays a runtime feature and the scan learns to read
   wasm with sender00 exempted by name. The first touches
   `kda-pact-accounts` and `kda-chainweb-version` (about 150 lines); the
   scan fix then lands with it, since scanning wasm today fails every
   build.
2. The dev wallet's transports (Medium 4): keep the direct adapter and
   the `window.kadena` provider (what templates and preview iframes use)
   and fold the bridge into the provider, or document all three as
   intended. Folding is about 600 lines removed. Decided: folded.
3. Arc migration of the explorer and of wallet-ui's styles (Medium 6, 7):
   about 2,500 changed lines for the explorer and 1,200 for wallet-ui,
   largely deletions, against keeping them as they are. Decided:
   migrated.
4. Real bundler builds in CI (Medium 8): add `@rsbuild/core`,
   `@rspack/core`, `webpack` and `next` as dev dependencies of a test
   fixture and build each template on every change to `packages/unplugin`
   or `templates/` (about 2 minutes of CI), or keep the mocked adapter
   tests.
