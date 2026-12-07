# `@pact-toolbox/wasm` & `@pact-toolbox/node`

Rust-backed Pact 5 command builder, signing & quicksign codecs, account flows, and Chainweb HTTP client built from one shared TypeScript surface.

- **`@pact-toolbox/wasm`** — WebAssembly build (297 KB / `297,356` B gzipped with SIMD128, under the 307,200-byte budget) for browsers, Web Workers, and Deno. Verifies Ed25519, WebAuthn, and post-quantum SLH-DSA signatures; signs Ed25519 keys (never signs SLH-DSA in the browser).
- **`@pact-toolbox/node`** — Native NAPI-RS addon for Node.js and Bun with full Ed25519 and post-quantum SLH-DSA signing.

## Installation

```bash
# Browser, Web Workers, Deno
npm install @pact-toolbox/wasm
# or: bun add @pact-toolbox/wasm  |  pnpm add @pact-toolbox/wasm

# Node.js / Bun (native addon, includes SLH-DSA signing)
npm install @pact-toolbox/node
# or: bun add @pact-toolbox/node  |  pnpm add @pact-toolbox/node
```

## Quick Start

```ts
import {
  capability,
  createClient,
  decimal,
  exec,
  keygen,
  network,
  signWithKey,
} from "@pact-toolbox/wasm"; // or "@pact-toolbox/node"

const net = network("testnet06");
const client = createClient(net);
const keys = keygen();

const unsigned = exec(`(coin.get-balance "${keys.account}")`)
  .meta({ chainId: "0", sender: keys.account, gasLimit: 2_500 })
  .signer(keys.publicKey, [capability("coin.GAS")])
  .build(net);

const res = await client.local(unsigned);
if (res.result.status === "success") {
  console.log("Balance:", res.result.data);
}

// Sign & submit a write command
const transfer = exec(`(coin.transfer "${keys.account}" "k:..." 1.0)`)
  .meta({ chainId: "0", sender: keys.account, gasLimit: 2_500 })
  .signer(keys.publicKey, [
    capability("coin.GAS"),
    capability("coin.TRANSFER", keys.account, "k:...", { decimal: decimal("1.0") }),
  ])
  .build(net);

const signed = signWithKey(transfer, keys.secretKey);
const [descriptor] = await client.send(signed);
const receipt = await client.listen(descriptor);
```

## Key Exports

| Category | Exports |
|---|---|
| **Network & Client** | `network`, `serviceUrl`, `createClient`, `onDeployed` |
| **Transactions & Modules** | `Transaction`, `exec`, `cont`, `capability`, `defineModule`, `defineInterface` |
| **Signing & Quicksign** | `keygen`, `keyPair`, `publicKey`, `signWithKey`, `addSignatures`, `combineSigs`, `hash`, `isSigned`, `decodePayload`, `sigData`, `readSigData`, `quicksignRequest`, `quicksignResponse` |
| **Account Flows** | `accounts` (balances, funding, transfers, cross-chain completion) |
| **Values & Formatting** | `decimal`, `compareDecimal`, `formatDecimal`, `keyset`, `keysetRef`, `time`, `timeFromNow`, `parseTime`, `resolveRef`, `shortenAccount` |
| **Errors** | `PactToolboxError`, `PactFailure`, `CommandRefused`, `SignatureError`, `WalletError`, `NetworkError`, `HttpError`, `Timeout`, `Throttled`, `ValueError` |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/runtime.md`](../../site/docs/sdk/runtime.md)
- **Related:** [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/react`](../react/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`
