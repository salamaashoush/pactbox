---
title: "Tutorial: Build a Marmalade v2 NFT Marketplace"
description: Build, test, and run a real Marmalade v2 NFT studio and fixed-price KDA marketplace with Git package locking, capability-guarded escrow, secondary royalties, Vitest integration tests, and React UI.
---

# Tutorial: Build a Marmalade v2 NFT Marketplace

Kadena's **Marmalade v2** (`marmalade-v2.*`) is an on-chain NFT standard built around composable token policies—non-fungible 1-of-1 enforcement, collections, immutable URIs, and creator royalties—without requiring you to write custom token ledgers from scratch.

In this hands-on tutorial, you will scaffold and ship a complete Marmalade v2 NFT Studio & fixed-price KDA marketplace. You will see how `pact` locks and verifies Git contract dependencies, wires namespace bindings across local and public networks, custodies listed NFTs using a keyless capability guard, tests every flow in both `.repl` and Vitest, and lets users mint and trade NFTs in a live React dApp.

## What You'll Build

```mermaid
flowchart TD
  Manifest["pact.toml ([dependencies] marmalade-v2)"] --> Lock["pact.lock (marmalade-v2 + marmalade-kip)"]
  Lock --> REPL["pact/nft_studio.repl (@marmalade-kip/ & @marmalade-v2/)"]
  Lock --> Dev["pact dev (2-Chain Chainweb + Marmalade v2 Pre-Installed)"]
  Contract["pact/nft_studio.pact"] --> Ledger["marmalade-v2.ledger (1-of-1 NFTs)"]
  Contract --> Col["marmalade-v2.collection-policy-v1"]
  Contract --> Escrow["c: MARKET_ESCROW Capability-Guarded Custody"]
  Dev --> Codegen["src/pact/ (nftStudio, ledger, collectionPolicyV1, coin)"]
  Codegen --> UI["React Studio & Marketplace UI + Vitest Suite"]
```

By the end of this tutorial, you will have:

1. A locked Git dependency on real **Marmalade v2** contracts and transitive `marmalade-kip` interfaces.
2. A marketplace contract (`nft_studio`) that creates collections, mints 1-of-1 non-fungible tokens, escrows listings in a keyless `c:` principal account, and settles atomic KDA swaps with automatic creator royalties on resales.
3. Passing `.repl` unit tests and Vitest end-to-end tests asserting `toSucceed()` and `toEmit(...)`.
4. A live React NFT gallery where Alice mints & lists an NFT and Bob buys it atomically in the browser.

## Prerequisites

- The `pact` CLI installed (`pact --version`) — see [Installation](/getting-started/installation).
- Node.js 20+ (or Bun / pnpm) and internet access on the first run to fetch the pinned Marmalade v2 Git tag.

:::tip Try it in the Browser Playground ↗
Want to explore Pact capability guards (`create-capability-guard` + `create-principal`) and atomic swaps interactively before scaffolding? Launch the [Browser Playground ↗](/playground/).
:::

---

## Step 1: Scaffold the Project & Inspect Dependency Locking

Scaffold a full-stack NFT marketplace project using the `nft` starter template:

```bash
pact new nft_studio --app --template nft --yes
cd nft_studio
```

During scaffolding, `pact new` automatically resolves the Git dependency in `pact.toml`, writes `pact.lock`, generates typed TypeScript bindings for your contract **and** the Marmalade v2 modules (`ledger`, `collectionPolicyV1`, `coin`, `nftStudio`), and installs npm packages.

Open `pact.toml`:

```toml
[project]
name = "nft_studio"
namespace = "nft_studio"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[dependencies]
marmalade-v2 = { git = "https://github.com/salamaashoush/marmalade", tag = "v2.0.0-pact.1", path = "pact" }

[codegen]
out = "src/pact"
runtime = "wasm"
modules = ["coin", "marmalade-v2.ledger", "marmalade-v2.collection-policy-v1"]

[test]
js = "vitest"

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
packages = ["marmalade-v2"]
namespace = "nft_studio"

[networks.local.signers]
deployer = { dev = "alice" }
```

Now inspect `pact.lock` beside `pact.toml`:

```toml
# Written by pact; edit pact.toml instead.
version = 1

[[package]]
name = "marmalade-kip"
version = "2.0.0"
source = "git+https://github.com/salamaashoush/marmalade#<40-char-commit>"
tag = "v2.0.0-pact.1"
member = "pact/kip"
checksum = "blake2b256:..."

[[package]]
name = "marmalade-v2"
version = "2.0.0"
source = "git+https://github.com/salamaashoush/marmalade#<40-char-commit>"
tag = "v2.0.0-pact.1"
member = "pact"
checksum = "blake2b256:..."
dependencies = ["marmalade-kip"]
```

**What just happened?**

- `marmalade-v2` is pinned to an immutable Git tag (`tag = "v2.0.0-pact.1"`) and monorepo subdirectory (`path = "pact"`). Floating branches are rejected so builds stay reproducible.
- `pact` cloned the repository into `$PACT_HOME/cache` without executing Git hooks or filters, resolved its transitive dependency (`marmalade-kip`), and pinned every tree's exact 40-character commit SHA and `blake2b256` checksum in `pact.lock`.
- If you ever need completely offline CI builds, run `pact vendor` to copy the verified checkout into `vendor/` so zero network calls are made during tests or deploys.

---

## Step 2: Understand Namespace Bindings Across Local & Public Networks

Look closely at `[networks.local]` in `pact.toml`:

```toml
[networks.local]
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
packages = ["marmalade-v2"]
namespace = "nft_studio"
```

When `pact dev` or Vitest starts your local 2-chain (`pair`) devnet:

1. Chainweb boots with `development` genesis (`coin`, `ns`, `sender00`–`sender09`) and the built-in prelude (`kip`, `util`, `faucet`).
2. Because `packages = ["marmalade-v2"]` is listed, `pact` installs `marmalade-kip` and `marmalade-v2` into their home namespaces (`kip` and `marmalade-v2`) automatically before deploying `nft_studio`.
3. When you later promote to `testnet06` or `mainnet01`, `marmalade-v2` is **already deployed on-chain**—so `pact deploy` validates your calls against the live `marmalade-v2` modules without trying to re-deploy Marmalade itself.

If you ever want to deploy a private copy of a dependency package into a custom namespace on a specific network (for example, testing a modified library under your own principal namespace), bind it explicitly under `[networks.<name>.bind]`:

```toml
# Optional: deploy a private copy of a package under a different namespace
[networks.local.bind]
marmalade-v2 = "my-custom-marmalade"
```

When a `[networks.<name>.bind]` entry is set, `pact` rewrites `(namespace ...)`, `(use ...)`, and qualified module references automatically at deploy time while keeping your `.pact` source clean. For this tutorial, keep the default home namespace `marmalade-v2` so your code matches `testnet06` and `mainnet01` verbatim.

---

## Step 3: Inspect the Marmalade v2 NFT & Escrow Contract

Open `pact/nft_studio.pact` and trace how it composes Marmalade v2 policies with an atomic fixed-price marketplace.

### 1. Concrete Policy Configuration & Deterministic IDs

Marmalade v2 tokens carry an immutable list of `module{kip.token-policy-v2}` policies. `nft_studio` configures every token as a 1-of-1 non-fungible asset bound to a collection with an immutable URI:

```pact
  (defconst NFT-POLICIES:object{marmalade-v2.util-v1.concrete-policy-bool}
    { 'non-fungible-policy: true
    , 'royalty-policy: false
    , 'collection-policy: true
    , 'guard-policy: false
    , 'non-updatable-uri-policy: true }
    @doc "Marmalade v2 policies applied to every NFT: 1-of-1 non-fungible, collection-bound, immutable URI.")

  (defun nft-policies:[module{kip.token-policy-v2}] ()
    @doc "Sorted Marmalade v2 policy list used for token creation."
    (sort (marmalade-v2.util-v1.create-policies NFT-POLICIES)))

  (defun preview-collection-id:string (name:string creator-guard:guard)
    @doc "Computes the deterministic Marmalade v2 collection id for NAME and CREATOR-GUARD."
    (marmalade-v2.collection-policy-v1.create-collection-id name creator-guard))

  (defun preview-token-id:string (uri:string creator-guard:guard)
    @doc "Computes the deterministic Marmalade v2 token id for URI and CREATOR-GUARD."
    (marmalade-v2.ledger.create-token-id
      { 'uri: uri
      , 'precision: 0
      , 'policies: (nft-policies) }
      creator-guard))
```

Notice `precision: 0`: combined with `non-fungible-policy: true`, Marmalade guarantees that at most `1.0` whole unit of `token-id` can ever exist on `marmalade-v2.ledger`.

### 2. Keyless Capability-Guarded Escrow

When a seller lists an NFT, `nft_studio` transfers the token on `marmalade-v2.ledger` into a per-token **capability-guarded principal account** (`c:...`). No private key exists for this escrow account—only code inside `nft_studio` that acquires `(MARKET_ESCROW token-id)` can move the NFT back out:

```pact
  (defcap MARKET_ESCROW:bool (token-id:string)
    @doc "Internal capability guarding the marketplace's Marmalade v2 escrow account for TOKEN-ID."
    true)

  (defun escrow-guard:guard (token-id:string)
    @doc "Capability guard protecting the marketplace's Marmalade v2 escrow account for TOKEN-ID."
    (create-capability-guard (MARKET_ESCROW token-id)))

  (defun escrow-account:string (token-id:string)
    @doc "Principal account that custodies TOKEN-ID on marmalade-v2.ledger while listed."
    (create-principal (escrow-guard token-id)))
```

### 3. Atomic KDA Purchase with Secondary Creator Royalties

Look at `quote-buy` and `buy-nft`:

```pact
  (defun quote-buy:object{buy-quote} (token-id:string buyer:string)
    @doc "Computes exact KDA seller payout and creator royalty for buying TOKEN-ID."
    (with-read nfts token-id
      { 'owner := seller
      , 'creator := creator
      , 'listed := listed
      , 'listed-price := price
      , 'royalty-rate := royalty-rate }
      (enforce listed "NFT is not listed for sale")
      (let* ( (royalty:decimal
                (if (and (!= creator seller) (!= creator buyer))
                  (floor (* price royalty-rate) (coin.precision))
                  0.0))
              (seller-payout:decimal (- price royalty)) )
        { 'token-id: token-id
        , 'seller: seller
        , 'creator: creator
        , 'price: price
        , 'royalty: royalty
        , 'seller-payout: seller-payout })))

  (defun buy-nft:string
    ( token-id:string
      buyer:string
      buyer-guard:guard )
    @doc "Atomically swaps KDA (paying creator royalty on secondary sales) for the escrowed Marmalade v2 NFT."
    (enforce (validate-principal buyer-guard buyer)
      "Buyer must match buyer-guard principal")
    (let ((q:object{buy-quote} (quote-buy token-id buyer)))
      (bind q
        { 'seller := seller
        , 'creator := creator
        , 'price := price
        , 'royalty := royalty
        , 'seller-payout := seller-payout }
        (enforce (!= buyer seller) "Seller cannot buy their own listing")
        (if (> royalty 0.0)
          (coin.transfer buyer creator royalty)
          "No royalty")
        (coin.transfer buyer seller seller-payout)
        (let ((escrow:string (escrow-account token-id)))
          (with-capability (MARKET_ESCROW token-id)
            (install-capability (marmalade-v2.ledger.TRANSFER token-id escrow buyer 1.0))
            (marmalade-v2.ledger.transfer-create token-id escrow buyer buyer-guard 1.0)))
        (update nfts token-id
          { 'owner: buyer
          , 'owner-guard: buyer-guard
          , 'listed: false
          , 'listed-price: 0.0 })
        (emit-event (NFT_SOLD token-id seller buyer price royalty))
        token-id)))
```

**What just happened?**

- On a **primary sale** (`seller = creator`), `royalty` is `0.0` and 100% of `price` goes to the creator.
- On every **secondary resale** (`seller != creator` and `buyer != creator`), `quote-buy` computes `(floor (* price royalty-rate) (coin.precision))` using exact Pact decimals so no KDA dust is ever rejected by `coin.enforce-unit`.
- Inside `buy-nft`, KDA transfers and the `marmalade-v2.ledger.transfer-create` from escrow happen in **one atomic transaction**: if either payment or NFT release fails, the entire transaction rolls back cleanly.

---

## Step 4: Run the `.repl` Suite with `@marmalade-kip/` & `@marmalade-v2/` Imports

Open `pact/nft_studio.repl`. Because `pact.lock` is present, the REPL resolves `@<package-name>/...` paths directly from the verified package cache—no brittle relative paths or vendored copies needed:

```pact
(env-chains 2 true)

;; Load Marmalade v2 dependencies onto chain 0 using the development genesis operator (sender00).
(begin-tx "Install Marmalade KIP interfaces")
(env-keys ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"])
(env-data { "ns": "kip", "upgrade": false })
(load "@marmalade-kip/token-policy-v2.pact")
(load "@marmalade-kip/updatable-uri-policy-v1.pact")
(load "@marmalade-kip/poly-fungible-v3.pact")
(commit-tx)

(begin-tx "Install Marmalade v2 contracts")
(env-keys ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"])
(env-data
  { "ns": "marmalade-v2"
  , "upgrade": false
  , "operator": { "keys": ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"], "pred": "keys-all" } })
(ns.write-registry "marmalade-v2" (read-keyset "operator") true)
(define-namespace "marmalade-v2" (read-keyset "operator") (read-keyset "operator"))
(namespace "marmalade-v2")
(define-keyset "marmalade-v2.marmalade-contract-admin" (read-keyset "operator"))
(load "@marmalade-v2/ledger/ledger.interface.pact")
(load "@marmalade-v2/ledger/ledger-v2.interface.pact")
(load "@marmalade-v2/policy-manager/sale.interface.pact")
(load "@marmalade-v2/policy-manager/policy-manager.pact")
(load "@marmalade-v2/ledger/ledger.pact")
(load "@marmalade-v2/marmalade-util/util-v1.pact")
(load "@marmalade-v2/concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/royalty-policy/royalty-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/collection-policy/collection-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact")
(load "@marmalade-v2/policy-manager/manager-init.pact")
(env-data { "ns": "marmalade-v2", "upgrade": true, "upgrade_version_1": true })
(load "@marmalade-v2/ledger/ledger.pact")
(load "@marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact")
(commit-tx)
```

Notice the three capabilities required when minting a collection-bound Marmalade v2 token (lines 85–99 of `pact/nft_studio.repl`):

1. `collection_id` passed in transaction message data (`env-data`) so `marmalade-v2.collection-policy-v1` binds the token to its collection.
2. Three scoped capabilities signed by the creator:
   - `(marmalade-v2.collection-policy-v1.TOKEN-COLLECTION cid tid1)`
   - `(marmalade-v2.ledger.CREATE-TOKEN tid1 alice-ks)`
   - `(marmalade-v2.ledger.MINT tid1 alice 1.0)`

Run the `.repl` suite now:

```bash
pact test --repl --gas-report
```

Expected output:

```text
pact/nft_studio.repl
  ✓ Install Marmalade KIP interfaces
  ✓ Install Marmalade v2 contracts
  ✓ Fund test accounts and deploy nft_studio
  ✓ Alice creates a Marmalade v2 collection
  ✓ Alice mints two NFTs and collection cap is enforced
  ✓ Alice lists Orb #1, Bob buys it (primary sale), then Bob resells to Carol with 10% royalty
  ✓ Listing cancellation and direct NFT transfer
```

**What just happened?**

Every single transaction executed against the **real** Marmalade v2 ledger and policy manager inside the Pact 5 VM—verifying collection max-size enforcement (`Orb #3` rejected when max size is `2`), primary sale (`10.0` KDA to Alice), secondary resale (`20.0` KDA split into `2.0` KDA creator royalty to Alice and `18.0` KDA to Bob), unauthorized cancellation rejection, and direct ledger transfers.

---

## Step 5: Test End-to-End in Vitest (`toSucceed` & `toEmit`)

Open `tests/nft_studio.test.ts` to see how the same flows look in TypeScript using the generated typed bindings (`coin`, `collectionPolicyV1`, `ledger`, `nftStudio`) and `@pact-toolbox/vitest`:

```ts
import { expect, test } from "@pact-toolbox/vitest";
import { compareDecimal, decimal, keyset } from "@pact-toolbox/wasm";

import { coin, collectionPolicyV1, ledger, nftStudio } from "../src/pact/index.js";
```

Look at the secondary-sale royalty test (creating a fresh third account `carol` dynamically with `accounts.create`):

```ts
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");
  const carol = await accounts.create("carol", { chain: CHAIN, fund: "100.0" });

  // ... Alice creates collection, mints Prism #1 with 10% royalty, sells to Bob for 10 KDA ...
  // ... Bob relists Prism #1 for 20 KDA ...

  const aliceBefore = await localRead(ctx, alice.account, coin.getBalance(alice.account));
  const resaleQuote = await localRead(ctx, carol.account, nftStudio.quoteBuy(tokenId, carol.account));
  expect(compareDecimal(resaleQuote.royalty, "2")).toBe(0);
  expect(compareDecimal(resaleQuote["seller-payout"], "18")).toBe(0);

  const resaleBuy = await runTx(
    ctx,
    carol,
    nftStudio.buyNft(tokenId, carol.account, carolGuard),
    [
      coin.cap.TRANSFER(carol.account, resaleQuote.creator, resaleQuote.royalty),
      coin.cap.TRANSFER(carol.account, resaleQuote.seller, resaleQuote["seller-payout"]),
    ],
  );
  expect(resaleBuy).toSucceed();
  expect(resaleBuy).toEmit(nftStudio.event.NFT_SOLD, [
    tokenId,
    bob.account,
    carol.account,
    decimal("20.0"),
    decimal("2.0"),
  ]);

  const carolNftBalance = await localRead(ctx, carol.account, ledger.getBalance(tokenId, carol.account));
  expect(compareDecimal(carolNftBalance, "1")).toBe(0);

  const aliceAfter = await localRead(ctx, alice.account, coin.getBalance(alice.account));
  expect(Number(aliceAfter) - Number(aliceBefore)).toBeCloseTo(2, 6);
```

Run the Vitest integration suite against a live, per-worker forked Chainweb network with Marmalade v2 pre-installed:

```bash
pact test --js
```

:::info Checking Typed Local Reads & Untyped Capabilities
- Every `client.local(...)` response is a discriminated union: narrow with `if (res.result.status === "success")` before reading `res.result.data`.
- Generated capability builders such as `ledger.cap.MINT(tokenId, alice.account, decimal("1.0"))` accept typed `Decimal` values directly. If you ever construct an untyped capability manually with `capability("marmalade-v2.ledger.MINT", [tokenId, alice.account, { decimal: "1.0" }])`, wrap Pact decimals as `{ decimal: "1.0" }` so JSON serialization preserves exact decimal precision.
:::

**What just happened?**

- `@pact-toolbox/vitest` booted a local `pair` Chainweb network with `marmalade-v2` and `nft_studio` deployed once, leased an isolated in-memory fork per test worker, and reverted snapshots cleanly between tests.
- `expect(resaleBuy).toEmit(nftStudio.event.NFT_SOLD, [...])` automatically resolved the active network's namespace bindings and matched every event argument with exact decimal semantics.

---

## Step 6: Launch `pact dev` & Mint, List, and Buy NFTs in React

Start the local devnet (with `marmalade-v2` and `nft_studio` auto-deployed) in terminal 1:

```bash
pact dev
```

Start the Vite dev server in terminal 2:

```bash
npm run dev
```

Open the React app in your browser and walk through the full marketplace lifecycle:

1. **Connect as Alice:** Click **Connect Wallet** → **Dev Wallet** → select **alice**.
2. **Create a Collection:** Open the **Collections** tab, enter `Genesis Orbs` with max supply `100`, and click **Create Collection**. Behind the scenes, `src/dapp/AppView.tsx` calls `nftStudio.previewCollectionId(trimmed, guard)` via `/local` so it can scope `collectionPolicyV1.cap.COLLECTION(...)` before asking the wallet to sign.
3. **Mint a 1-of-1 NFT:** Open the **Mint NFT** tab, choose `Genesis Orbs`, name it `Prism Orb #01`, pick an SVG artwork preset (or paste a custom URI), set Secondary Sale Royalty to `10%`, and click **Mint NFT**. `AppView.tsx` attaches `.data("collection_id", activeCollectionId)` and signs `TOKEN_COLLECTION`, `CREATE_TOKEN`, and `MINT` in one transaction.
4. **List for KDA:** Back in **Gallery & Market**, click **List for KDA** on `Prism Orb #01`, enter `10`, and click **Confirm List**. Approve `marmalade-v2.ledger.TRANSFER` to move the NFT into the keyless `c:` escrow account.
5. **Switch to Bob & Buy:** Open the **Dev Wallet** account switcher and switch to **bob**. Click **Buy for 10 KDA** on `Prism Orb #01`. `AppView.tsx` queries `nftStudio.quoteBuy(tokenId, bob)` via `/local`, attaches the exact `coin.cap.TRANSFER` capabilities, and settles the swap atomically!
6. **Test Secondary Royalties:** As **bob**, list `Prism Orb #01` for `20` KDA—now notice how the marketplace automatically computes and routes `2` KDA (`10%`) to Alice on the next resale.

**What just happened?**

- Your React UI called **zero custom backend APIs**. Every collection, NFT listing, royalty quote, and purchase ran directly against Chainweb via `@pact-toolbox/react` (`useLocalRead`, `useSendTransaction`, `useAccount`, `usePact`) and the TypeScript modules generated by `pact codegen`.

---

## Next Steps

- Learn about on-chain dependencies, `pact vendor`, and custom `[networks.<name>.bind]` mappings in [Packages & Marmalade v2](/pact-guide/packages-and-marmalade).
- Ready to deploy to `testnet06` or `mainnet01` (where Marmalade v2 is already live)? Read [Production Deployment](/pact-guide/deployment).
- Continue to the next tutorial: [Cross-Chain Escrow & SPV Proofs](/tutorials/cross-chain-escrow-and-spv).
