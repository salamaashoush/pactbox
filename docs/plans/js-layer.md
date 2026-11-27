# The JS layer: codegen, client, wallets and bundler plugins

What a JavaScript or TypeScript application uses to talk to Pact: types
generated from contracts, a client that builds, signs and sends commands,
wallets, a development wallet, bundler plugins, and the playground's use of
all of them against real networks. It refines the app side of
`ecosystem-tools.md` (sections 2 and 4) and section 5 of
`project-and-deploy.md`; where they disagree, this document is newer and
says so. Nothing here is built yet.

Rules in force: Rust does the work once, and TypeScript exists only where
code must run in a JavaScript host, as thin layers over `kda-pact-wasm` or
the native addon. No command building, canonical JSON, hashing, signing or
signature checking in TypeScript. No aliases: one name per operation. The
`@pact-toolbox/*` names stay; the Vite and Next adapters stay; Magic is an
optional package; every other bundler adapter and wallet is kept only if
it is tested and works.

## 1. Prior art

Paths are relative to `../kadena-refs`. pact-toolbox is at `823a06c`
(`salamaashoush/pact-toolbox`). kadena.js is kda-community's at `ca2b5fb`,
a shallow clone whose package versions match npm: the fork has published
nothing new, and its one real change is default hosts on
`chainweb-community.org`. KIPs are kda-community's at `b0323c1`; SpireKey
is `kadena-community/spirekey` at `91fa217`, last changed 2025-04-02.
Chainweaver, kda-tool, pact-5 and chainweb-node are as cloned there.

### 1.1 pact-toolbox

26 packages and two crates; the app-side packages hold about 23,600 lines
of TypeScript, plus the 6,700-line `pact-transformer` napi addon. Who uses
what: `transaction` is imported by nearly everything, generated code
included; the two examples (`examples/todo-mvc-vite`,
`examples/todo-mvc-nextjs`) and the app template use the unplugin,
`transaction`, `wallet-adapters` and `wallet-ui`; `runtime`, `script`,
`network`, `docker` and `prelude` are Node-only orchestration that
`ecosystem-tools.md` already replaces with `pact dev` and `pact deploy`.
`transaction` depends on `wallet-adapters`, `wallet-ui` (Lit) and, through
them, `dev-wallet`, so importing the builder pulls in UI code.

Codegen (`crates/pact-transformer`, tree-sitter-pact 0.0.10 from crates.io;
prebuilds declared for eight triples, none committed):

- It walks top-level `module` nodes only (`parser.rs:82-93`): interfaces
  are skipped and `defpact` is never matched (`parser.rs:134-170`), so
  defpacts vanish.
- `defcap`s are parsed and never emitted; there are no capability
  builders and no event types.
- Types (`src/types.rs:4-59`): `integer` and `decimal` both become
  `number`, `time` becomes `Date`, `guard` and `keyset` become `object`,
  `module{i}` becomes `Record<string, i>`, a missing type becomes `any`.
- Calls are Pact source built by interpolation
  (`code_generator.rs:494-541`): ``execution(`(free.todos.create-todo
  ${JSON.stringify(id)} ...)`)``. A decimal `1.0` is written `1`, which
  Pact reads as an integer, so the call fails; an integer above 2^53 loses
  precision; a `Date` becomes a JSON string, not a time.
- Names disagree: schema fields are camelCased in the `.d.ts`
  (`:573-574`) while Pact returns kebab-case keys, and parameters are
  emitted raw in JS (`account-name` is not an identifier) but camelCased in
  the declarations.
- The unplugin writes `<file>.pact.d.ts` beside each source and deploys
  the contract as a side effect of the bundler's transform
  (`unplugin/src/plugin/factory.ts:94-192`).

Builder and client:

- The nonce is `` `pact-toolbox:nonce:${Date.now()}` ``
  (`transaction/src/utils.ts:220`), assigned after `withNonce`, so
  `withNonce` does nothing, and every per-chain copy built in one
  millisecond shares a nonce, hence a request key, and the mempool drops
  all but one.
- `meta` aliases the global network config (`utils.ts:201`); the
  multi-chain dispatcher maps one mutable command over chains
  (`dispatcher.ts:22-23`), so on the signing path every copy carries the
  last chain id, and all copies go to one chain's URL
  (`network.ts:36,82`).
- `sigs` is `Array.from({length})`, so the quicksign adapters read
  `sig.pubKey` of `undefined` and throw (`ecko/wallet.ts:101`,
  `chainweaver/wallet.ts:108`, `walletconnect/wallet.ts:314`);
  `finalizeTransaction` drops unsigned entries
  (`signers/src/utils.ts:92`), misaligning signatures with signers.
- Two serialisers: the builder hashes `fastStableStringify` output, the
  signers `JSON.stringify` output, and the keypair and dev wallets reparse
  and re-sign, so the signed text need not be the text that was shown.
- URLs: the client's own factories end in `/pact/api/v1`
  (`chainweb-client/src/index.ts:44,57,69`) and `buildApiUrl` appends
  `/api/v1` again (`client.ts:385-388`), giving `.../pact/api/v1/api/v1/send`;
  `getCut`, `/info` and the health check append to the per-chain Pact path
  (`client.ts:249,273,289`). Polling is a fixed 5 s for 60 attempts; no
  SPV; `local` never sends `preflight` or `signatureVerification`.
- `@pact-toolbox/crypto` patches `globalThis.crypto.subtle` on import
  (`crypto/src/index.ts:1-2`).

Wallets and keys:

- `wallet-core` (`src/types.ts:40-62`) has `connect`, `getAccount`,
  `getNetwork`, `disconnect`, `sign(tx | tx[])`; balances are `number`.
- Chainweaver detection calls `GET /v1/status`, which Chainweaver does not
  serve (`chainweaver/desktop/src/Desktop/WalletApi.hs:43-44,73-74`);
  Zelcore's `isInstalled` is always true and its `/v1/sign` body is a
  spread command, not a signing request (`zelcore/wallet.ts:27,166-170`).
- The dev wallet (Lit, 8,700 lines) keeps private keys in plaintext in
  IndexedDB and `localStorage`, and writes the selected account with its
  private key to `localStorage` (`connect-screen.ts:292-301`). Approval is
  a global `document` `CustomEvent` any script can dispatch
  (`wallet.ts:324-349`), and a batch is approved by showing its first
  transaction only (`wallet.ts:194`).
- Webpack, Rspack and esbuild builds inline the devnet secret keys into
  production bundles: `getSerializableMultiNetworkConfig` is called
  without options and `isDev` defaults to true (`unplugin/.../factory.ts:258,315`,
  `config/src/utils.ts:257`).
- The app template imports `@pact-toolbox/client`, which does not exist
  (`create-pact-toolbox-app/templates/default/src/api/api.ts:1`).

### 1.2 kadena.js

npm monthly downloads at the time of reading: `@kadena/client` 3.9k,
`cryptography-utils` 5.4k, `pactjs-generator` and `pactjs-cli` about 900
each, `client-utils` 560, the wallet adapters 50 to 355, `spirekey-sdk`
189. The client is the API people know.

- Builder (`libs/client/src/createTransactionBuilder/createTransactionBuilder.ts:107-231`):
  `Pact.builder.execution(code)` or `.continuation({pactId, step,
  rollback, data, proof})`, then `addSigner(pubKey, withCap => [...])`,
  `addVerifier`, `addData`, `addKeyset`, `setMeta({chainId, senderAccount,
  gasLimit, gasPrice, ttl, creationTime})`, `setNonce`, `setNetworkId`,
  `createTransaction()`. Signers with one key merge their capability lists
  (`patchCommand.ts:68-82`). The nonce is `` `kjs:nonce:${Date.now()}` ``
  (`composePactCommand.ts:34-58`), with the same collision.
- `createTransaction` hashes `JSON.stringify(cmd)` in builder call order;
  `IUnsignedCommand` is `{cmd, hash, sigs: ({pubKey, sig?} | undefined)[]}`
  and `ICommand` `{cmd, hash, sigs: {sig}[]}` (`libs/types/src/PactCommand.ts:217-230`).
- `createClient(hostUrl | ({chainId, networkId}) => url)`
  (`client/client.ts:312-504`): `local(cmd, {preflight,
  signatureVerification})`, `submit`, `pollStatus`, `getStatus`, `listen`,
  `pollCreateSpv`, `createSpv`, plus `preflight`, `dirtyRead` and
  `signatureVerification` as aliases of `local`'s flags. Errors are
  `new Error("CODE")` strings. `addSignatures` places signatures by public
  key; `isSignedTransaction`; `createSignWithKeypair`,
  `createSignWithChainweaver`, `createSignWithEckoWallet`,
  `createSignWithWalletConnect`.
- `Pact.modules.coin.transfer(...)` builds source text through
  `parseAsPactValue` (`utils/parseAsPactValue.ts:13-53`), which writes
  strings as `"${input}"` without escaping: an injection the Rust side must
  not repeat. Values are `{decimal: string}` and `{int: string}` objects; a
  plain `number` throws.
- `pactjs-generator` (a hand-written parser over a `moo` lexer) emits a
  `.d.ts` that augments `IPactModules`; `decimal` and `integer` become the
  `{decimal}` and `{int}` objects, `guard` and modrefs `PactReference`,
  schemas `object` (unexpanded, per a TODO), `keyset` `any`. Capabilities a
  function reaches are found by scanning its body for `with-capability`,
  which misses capabilities passed by variable.
- `@kadena/cryptography-utils`: blakejs and tweetnacl; `hash` is unpadded
  base64url Blake2b-256 of the UTF-8 text.
- `wallet-adapter-core` (`src/types.ts:122-221`): `IAdapter` with
  `connect`, `getAccounts`, `getActiveNetwork`, `signTransaction` (through
  quicksign) and `signCommand` (sign v1), over `kadena_*` JSON-RPC names
  (`kadena_getAccount_v1`, `kadena_getAccounts_v2`, `kadena_getNetwork_v1`,
  `kadena_quicksign_v1`, ...), events `kadena_accountChanged` and
  `kadena_networkChanged`. Responses are checked with `outcome.hash ===
  tx.hash` before merging (`utils/sign.ts:255-275`).
- The new Chainweaver and Magic adapters reparse `cmd` and stringify it
  again (`ChainweaverAdapter.ts:208`, `MagicAdapter.ts:221`): a command
  whose text does not survive `JSON.stringify(JSON.parse(cmd))` changes
  hash in their hands.
- `apps/dev-wallet` (the web Chainweaver): keys under PBKDF2-SHA256
  (310,000 iterations) and AES-GCM-256 (`libs/hd-wallet/src/utils/crypto.ts:19-110`);
  its postMessage API answers `GET_STATUS` and `GET_ACCOUNTS` to any origin
  once unlocked (`modules/communication/communication.provider.tsx:235-293`);
  capabilities are shown as raw `(name args)`.

### 1.3 Wallet protocols

- Quicksign (KIP-15, `KIPs/kip-0015.md`, Draft): request `{"commandSigDatas":
  [{"cmd": "<payload text>", "sigs": [{"pubKey": "<hex>", "sig": null}]}]}`;
  response `{"responses": [{"commandSigData": {...}, "outcome":
  {"result": "success", "hash"} | {"result": "failure", "msg"} |
  {"result": "noSig"}}]}` or `{"error": {"type": "reject" | "emptyList" |
  "other", "msg"?}}`. The KIP says the hash is Blake2s (`:128`); Pact uses
  Blake2b-256 (`pact-5/pact/Pact/Core/Hash.hs:123-124`). Chainweaver's HTTP
  server parses `cmdSigDatas`, not `commandSigDatas`
  (`kda-tool/src/Kadena/SigningApi.hs:76-80`, which kadena.js matches in
  `signWithChainweaver.ts:31`); Ecko and WalletConnect use the KIP's
  spelling. kda-tool encodes the outcome hash through `J.encode`, probably
  quoting it (`SigningTypes.hs:93-94`), so the outcome hash is never
  trusted: the hash is recomputed from `cmd`.
- Sign v1 (Chainweaver's `SigningRequest`, `SigningApi.hs:23-61`): `{code,
  data?, caps: [{role, description, cap: {name, args}}], nonce?, chainId?,
  gasLimit?, ttl?, sender?, extraSigners?}`, answered with `{body:
  Command, chainId}`. The wallet builds the command itself, so it chooses
  the nonce, meta and signers; there is no `gasPrice` or `networkId` field,
  though dapps send them.
- Chainweaver desktop (`chainweaver/desktop/src/Desktop/WalletApi.hs`):
  port 9467, `POST /v1/sign` and `POST /v1/quicksign` only, lax CORS, one
  request at a time, errors (a cancel included) as HTTP 409 with a text
  body; quicksign refuses commands for another network
  (`frontend/src/Frontend/UI/Dialogs/Signing.hs:230-247`) and answers an
  empty list with `emptyList`. Zelcore serves `POST /v1/accounts
  {"asset":"kadena"}` and `/v1/sign` on the same port and has no quicksign.
- Ecko: `window.kadena.request({method, ...})`, detected by `isKadena` or
  the `kadena#initialized` event; `kda_connect`, `kda_checkStatus`,
  `kda_requestAccount`, `kda_getNetwork`, `kda_disconnect`,
  `kda_requestSign {data: {networkId, signingCmd}}` and
  `kda_requestQuickSign {data: {networkId, commandSigDatas}}` answering
  `{status, responses}` (older versions `quickSignData`); events
  `res_accountChange`, `res_checkStatus`, `res_disconnect`
  (`ecko-dex-ui/src/contexts/KaddexWalletContext.js`,
  `kadena.js/.../wallet-adapter-ecko/src/EckoAdapter.ts:413-470`).
- WalletConnect v2 (KIP-17, Final): namespace `kadena`, chains
  `kadena:<networkId>`, accounts `kadena:<networkId>:<public key>`,
  methods `kadena_getAccounts_v1`, `kadena_sign_v1`, `kadena_quicksign_v1`
  (a failure inside `result`, not a JSON-RPC error), no standard events.
  KIP-37 to 40 (Deployed) add `kadena_getAccount_v1`,
  `kadena_getAccounts_v2` (`{accountName, networkId, contract, keyset,
  existsOnChains}`), `kadena_getNetwork_v1` and `kadena_getNetworks_v1`.
- SpireKey (KIP-30 draft, `spirekey/docs/KIP-0030/KIP-0030.md`): a popup
  at `https://chainweaver.kadena.io/connect#networkId=..&chainId=..` and
  `/sign#accounts=<json>&transactions=<json>` (`sdk/src/functions/*Factory.ts`),
  answering by `postMessage({source: "kadena-spirekey", name, payload},
  "*")`; the SDK checks `source`, never the origin
  (`sdk/src/functions/events.ts:21-22`). The WebAuthn challenge is the
  command hash; the signature is the text of `{signature,
  authenticatorData, clientDataJSON}`, all three in standard base64
  (`spirekey/src/utils/getSignature.ts:9-31`), while Pact decodes
  `clientDataJSON` as base64url (`pact-5/pact-request-api/Pact/Core/Command/Crypto.hs:203-208`).
  The account is an `r:` principal over a keyset ref holding the
  `WEBAUTHN-<hex COSE key>` and an Ed25519 key (KIP-23). The hosted
  wallet belongs to a company that no longer runs it, and the community
  fork has not moved since April 2025.
- enKrypt: `window.enkrypt.providers.kadena`, `kda_signTransaction` signs
  `blake2(data)` (`enKrypt/packages/extension/src/providers/kadena/ui/kda-sign-message.vue:95-106`).
  MetaMask snap: the adapter targets the third-party
  `npm:@mindsend/kadena-snap`, and its quicksign signs only the first
  command (`wallet-adapter-metamask-snap/src/SnapAdapter.ts:272-289`).
- Pact's side (`Command/Types.hs:192-242`): the hash is checked against
  the `cmd` text received, never a re-serialisation; `sigs` align with
  `signers` by position; a WebAuthn signer needs `scheme: "WebAuthn"`, the
  `WEBAUTHN-` prefix is optional. `kda-pact-api` and `kda-pact-crypto`
  already implement all of it (`Command::verify`, `verify_user_sig`,
  `verify_webauthn`, `sign_webauthn_ed25519` for tests).
- chainweb-node's service API sends CORS headers for simple requests
  (`chainweb-node/src/Chainweb/RestAPI.hs:174-207`), so a browser can call
  it directly with `content-type: application/json` and no custom header.
  `Retry-After` and rate-limit headers are not CORS-safelisted, so a
  browser cannot read them unless a gateway exposes them.

### 1.4 What carries over

The API surface people know is `@kadena/client`'s: `createClient` with
`local`, `submit`, `pollStatus`, `listen` and `pollCreateSpv`; the builder
verbs `execution`, `continuation`, `addSigner`, `addData`, `addKeyset`,
`setMeta`, `setNonce`, `setNetworkId`, `createTransaction`; the `{cmd,
hash, sigs}` command objects; `addSignatures` and `isSignedTransaction`.
The JS layer keeps those names and shapes (section 4.4) except
`setNetworkId`, which becomes `setNetwork` because a network here carries
namespace bindings (3.5), drops the aliases
(`preflight`, `dirtyRead`, `signatureVerification` as methods, `send`,
`getPoll`), and replaces `Pact.modules` and `pactjs-generator` with
generated code. Wallet-side, quicksign is the one signing primitive every
maintained wallet speaks.

## 2. Shape of the layer

Rust owners (new code marked):

- `kda-pact-api`: wire types, command building, hashing, signature data,
  quicksign request and response encoding (new), and a `vm` feature
  (new, default on) gating `CommandResult::from_tx_result` and
  `failure`, the only uses of `kda-pact-vm`, so the client builds without
  the VM.
- `kda-chainweb-sync`: the Pact routes as a sans-I/O call (new, 4.3), the
  `Pacer` over a caller's clock, and a `native` feature (default on)
  holding ureq, rustls, peers and P2P, so the routes build for wasm.
- `kda-chainweb-version`: each network's service API URL beside its
  bootstrap peers (new data), so the CLI and the JS layer share one list.
- `kda-pact-typecheck`: the module interface model (new, 3.1).
- `kda-pact-codegen` (new crate): the TypeScript emitter, for contracts
  and for the client's wire types.
- `kda-pact-project`: the keystore record split from its directory (new,
  6.1); `Request::Sign` carrying every chain of a step (5.4).
- `kda-pact-wasm`: two builds of one crate. The `client` module, always
  built, is the client's surface (4.1); the `playground` feature (on for
  the playground) adds today's REPL, LSP, network and deploy, plus
  codegen and the remote driver. The playground uses the client module for
  remote networks, so there is one client in both artifacts.
- `kda-pact-node` (new, napi-rs): codegen, project loading, plan and
  deploy for Node tools.

Artifacts: `@pact-toolbox/client` ships the client wasm;
`@pact-toolbox/pact-wasm` the playground wasm (`ecosystem-tools.md`
section 3 named it); `@pact-toolbox/node` the addon.

Two boundary rules. Values cross as `JsValue` built by Rust (objects,
arrays, `BigInt`), never as JSON text that TypeScript parses, because
`JSON.parse` turns `{"int": 9007199254740993}` into a rounded number.
(The playground's existing functions return JSON text with values as Pact
shows them, which loses nothing, and stay as they are.) Every structure that does I/O (the deploy engine already, the node call
from now on) is a state machine without I/O in Rust, and each host drives
it: ureq and `thread::sleep` natively, `fetch` and `setTimeout` in
JavaScript. A TypeScript driver is a loop of a few dozen lines with no
decisions in it.

Measured sizes, to set the budget (section 9.2): a scratch `cdylib` over
`kda-pact-api` (request building, signing, sig data, verifying, result
decoding), built for `wasm32-unknown-unknown` at `opt-level = "z"`, fat
LTO, before `wasm-opt` and without wasm-bindgen glue, is 965 KB, 327 KB
gzipped; `kda-pact-crypto` alone (Ed25519, Blake2b, Argon2id,
XChaCha20-Poly1305, WebAuthn) is 262 KB, 110 KB gzipped. Today's
playground wasm is 4.6 MB, 1.77 MB gzipped.

## 3. Codegen

### 3.1 The module interface

Three partial copies of "what a module offers" exist today:
`kda-pact-project`'s `surface` (declared types, for the breaking-change
check), `kda-pact-wasm`'s `surface()` (the LSP outline plus inferred types,
for module pages) and its `param_types` and `cap_types` (for call forms).
Codegen would be a fourth. Instead one model, `ModuleInterface`, goes in
`kda-pact-typecheck`, which sees both the lowered IR and the inferred
`Signature`s. All four users read it. It holds:

- The module or interface name, hash, governance, `implements` and
  imports.
- Per `defun`: name, parameters with the declared type and the inferred
  one where inference fixed it (`Signature::params`), result likewise,
  docs.
- Per `defcap`: parameters, result, `@event`, `@managed` (auto, or the
  managed parameter's index and the manager), docs.
- Per `defpact`: parameters, result, the number of steps and which have a
  rollback.
- Schemas with their fields, tables with their schemas, and every
  `defconst` with its type and, when it is a literal, its value.
- For an interface, the same over its declarations.

Docs are not in the IR today; the model reads them from the parsed
source beside the lowered module (`kda-pact-syntax`'s tree), not from the
LSP's outline, so codegen does not depend on the LSP.
The breaking-change check compares the declared halves only, as now.

### 3.2 Type mapping

Each Pact type has one TypeScript type and one runtime representation, the
same for arguments and results. Values are converted by Rust in both
directions (4.7), so the generated code holds types, never conversions.

- `integer`: `bigint`.
- `decimal`: `PactDecimal`, a branded string in Pact's own decimal text
  (`"1.5"`, `"100.0"`), made by `decimal(x)` from a string or bigint,
  which Rust validates. No JavaScript number is accepted for a decimal or
  an integer; a literal number in a typed position is a type error.
- `bool`, `string`: `boolean`, `string`. `unit`: `null`.
- `time`: `PactTime`, a branded string in Pact's format with microseconds
  when present (`"2024-01-01T00:00:00.123456Z"`), made by `time(Date |
  string)`. `Date` is not the representation because it holds
  milliseconds and Pact holds microseconds.
- `guard` and `keyset` (one type after lowering,
  `kda-pact-ir/src/lower/desugar.rs:463`): `Guard`, the union of `KeySet
  {keys, pred}`, `KeySetRef {keysetref: {ns, ksn}}`, `UserGuard {fun,
  args}`, `CapabilityGuard {cgName, cgArgs, cgPactId}`, `ModuleGuard` and
  `DefPactGuard`, in Pact's JSON field names, which are what results show
  and what wallets print.
- `object{s}`: a generated interface per schema, fields named exactly as
  in Pact (`"balance"`, `"account-name"` quoted), each field's type mapped
  the same way; `object` without a schema: `{ readonly [field: string]:
  PactValue }`.
- `[T]`: `readonly T[]`; `list` without a type: `readonly PactValue[]`.
- `module{i1, i2}`: `ModRef<"i1" | "i2">`, a branded `{refName, refSpec}`
  whose phantom is an object type with one key per interface, so a
  reference implementing more interfaces is assignable where fewer are
  asked for. Each generated module that implements interfaces exports its
  own reference (`coin.ref`).
- `table{s}`: row type only; a table is never an argument.
- `*`, or a parameter neither declared nor fixed by inference:
  `PactValue`. Without a static type a branded string cannot be told from
  a string, so in these positions a decimal and a time take Pact's own
  JSON forms, `{decimal: "1.5"}` and `{time: "..."}` (4.7).
- An inferred type is used where none is declared, and the generated doc
  comment says `@inferred`; codegen with `--declared-only` refuses to use
  them, for libraries that publish their generated code.

### 3.3 Calls, capabilities, defpacts and events

The generated code passes the call to the client as data: the module
descriptor (3.4), the function name and the argument values. Rust then
writes the code and the message data: `(<ns>.<module>.<fn> (read-msg
"a0") (read-msg "a1"))`, each argument in message data in Pact's JSON for
its declared type. Code is never built by string interpolation, in
TypeScript or in Rust. Where `read-msg` would not give the declared type
from Pact's JSON (a case the per-type round-trip tests find), the builder
uses the native reader for that type (`read-integer`, `read-decimal`,
`read-keyset`); each type's encoding is pinned by a test that runs the
call in `kda-pact-vm` and compares the value the function received.

What is generated per module:

- Functions: a typed call per `defun`, returning the transaction builder
  (4.4) with the execution set: `coin.getBalance("k:..")`. Pact names
  become camelCase (`get-balance` to `getBalance`), the Pact name kept in
  the doc comment; two Pact names that camelCase to one identifier are a
  codegen error naming both.
- Capabilities: `coin.cap.TRANSFER(sender, receiver, amount)` returns a
  typed `Capability` for `addSigner`; names keep Pact's case, hyphens
  becoming underscores (`TRANSFER_XCHAIN`). A managed capability's type
  says which parameter is managed, so the approval dialog can show the
  amount a signature allows.
- Defpacts: `coin.pact.transferCrosschain(...)` starts the pact;
  `client.continuation` (4.4) continues it with a step number typed by the
  pact's step count, and `rollback` allowed only for steps that have one.
  Yields are dynamic and stay `PactValue`.
- Events: `coin.event.TRANSFER` with a typed `match(result.events)` that
  returns the typed parameters of each matching event, decoded in Rust.
- Schemas and tables: interfaces; constants with a literal value: typed
  exports.
- Interfaces (`fungible-v2`): the declarations' types plus `at(modref)`,
  which addresses any implementing module through the interface's types:
  `fungibleV2.at(coin.ref).transfer(...)` writes `(coin.transfer ...)`.

### 3.4 Output layout

`pact codegen` writes TypeScript source, one file per module, into the
directory `[codegen] out` names (default `src/pact`), mirroring the home
namespace: `src/pact/todos.ts` for the project's `app.todos`,
`src/pact/deps/coin.ts` for dependencies listed in `[codegen] modules`,
and an `index.ts` re-exporting each. `[codegen]` is a new manifest table
(`out`, `modules`), added by `kda-pact-project`'s `manifest.rs`. Files are
TypeScript so `tsc` checks them and editors see them without a plugin; a
JavaScript project compiles them like its own code.

A generated file, for a project module `app.todos`:

```ts
import { defineModule, type PactDecimal, type Guard } from "@pact-toolbox/client";

export interface Todo {
  readonly id: string;
  readonly title: string;
  readonly completed: boolean;
}

/** `app.todos` */
export const todos = defineModule<{
  functions: {
    /** `create-todo` */
    createTodo(id: string, title: string): string;
    /** `read-todos` */
    readTodos(): readonly Todo[];
  };
  capabilities: {
    /** `@event` */
    CREATED(id: string): void;
  };
}>("<descriptor>");
```

The descriptor string is the module interface in a compact form Rust
reads back (names, parameter types, namespace binding); the type argument
is what TypeScript checks against. `defineModule` is a few lines of
TypeScript that turn property access into calls on the client, so
generated code is types plus one constant.

### 3.5 Names across networks

A project module's namespace differs by network (`app` locally, a
principal `n_...` on testnet, `packages-design.md` section 5), and a bound
dependency's too. So the descriptor never holds a fixed namespace for
those: it says `home` for the project's modules, the package and its
declared namespace for bound dependencies, and a literal namespace only
for modules whose name is the same everywhere (`coin`, `ns`). The
client's network configuration carries the bindings (home namespace and
package bindings) for the network it talks to, and Rust resolves the name
when it writes the code. The bindings come from `.pact/dev.json` for the
local network and from the manifest and the deploy journal for real ones,
read through the addon by the bundler plugin (section 8) or passed by the
application.

### 3.6 Surfaces

- `pact codegen [--out DIR] [--check] [--declared-only]`: loads the
  project as `pact check` does (packages included), writes the files, and
  with `--check` writes nothing and fails if they are out of date, for CI.
  Type errors are reported with file, line and column, and stop
  generation of the module that has them.
- `kda-pact-node`'s `codegen(root)` returns the same files as a map, for
  the bundler plugins.
- `Playground.codegen(module)` in the playground wasm, shown as a
  TypeScript tab on a module page.

### 3.7 Tests

Golden files per construct, each passing `tsc --strict`. For each type, a
value made in TypeScript goes through the client into a call run by
`kda-pact-vm` and comes back unchanged, integers beyond 2^63 and decimals
with 30 places included. The generated `coin`, `ns`, `fungible-v2` and
marmalade-v2 modules compile, and their capability builders produce the
capabilities the real contracts check.

## 4. `@pact-toolbox/client`

### 4.1 What runs in Rust

The client wasm (`kda-pact-wasm`'s `client` module) exposes:

- `buildCommand(spec, nowMicros)`: an exec or a continuation with its
  data, signers (public key, scheme, address, capabilities), verifiers,
  meta, network id and nonce, into `{cmd, hash, sigs}` with a `null` per
  signer, through `kda-pact-api`'s `Payload` encoder. Generated calls
  arrive here as descriptor, function and arguments (3.3).
- `addSignatures(command, sigs)`: each signature checked against its
  signer (`verify_user_sig`, Ed25519 or WebAuthn) before it is placed by
  public key; a signature that does not verify is an error naming the key.
- `isSignedTransaction(command)`: every signer has a signature.
- `signWithKey(command, secret)` for the keypair signer and the dev
  wallet, the only place a secret enters the client.
- `sigData` and `combineSigs`: `pact request --unsigned`'s signature data in
  and out (`SigData`, `add_sigs`, `combine_sigs`), for offline signing
  between a browser and the CLI.
- `quicksignRequest(commands, dialect)` and `quicksignResponse(json)`: the
  quicksign encoding in both spellings (`commandSigDatas` and
  Chainweaver's `cmdSigDatas`), and the decoding of `responses` (and
  Ecko's older `quickSignData`), signatures verified as above, outcome
  hashes ignored.
- `decodePayload(cmd)`: the payload as values, for approval dialogs.
- `decodeResult(text)` and the call machine of 4.3.
- `keygen()`, `publicKey(secret)`, `hash(text)`, and the keystore record
  functions of 6.1.

### 4.2 Building a command

- Nonce: a nonce given with `setNonce` is used verbatim. Otherwise Rust
  writes the creation time and 72 random bits (`random_bytes`, which reads
  `crypto.getRandomValues` in a browser), so two commands built in one
  instant differ. This fixes both builders' collisions (1.1, 1.2).
- Creation time: the host's clock, passed in; Chainweb accepts a creation
  time up to 95 seconds past the parent block's (`kda-chainweb-pact`
  `validate.rs`, `LENIENT_SLOP`), which absorbs ordinary skew. TTL 900
  seconds by default, at most two days (`MAX_TTL`).
- Defaults: gas limit 2,500 and price 10^-8 as in kadena.js; a preflight
  (`local` with `preflight`) is how an application sizes the limit.
- Text that survives JavaScript: a command's text must be the text that
  is hashed, signed and sent, and some wallets reparse and restringify it
  (1.2). The client's encoder therefore writes payloads in a form where
  `JSON.stringify(JSON.parse(cmd)) === cmd`: compact, decimals in message
  data as `{"decimal": "..."}`, the gas price as JavaScript prints that
  number, and message data keys that look like array indices refused
  (JavaScript reorders them). `kda-pact-api`'s reference encoding stays
  for `pact request` and the deploy engine; the client mode is an option
  on the same encoder, tested by round-tripping every test payload through
  `JSON.parse` and `JSON.stringify` in Node.

### 4.3 One client, two transports

`NodeApi::call` today sends, reads the rate headers, sleeps and retries
inside one blocking function (`kda-chainweb-sync/src/rest.rs:131-190`). It
becomes a state machine, `Call`, built from a route (`send`, `local` with
its query flags, `poll`, `listen`, `spv`, `spv2`, `cut`, `info`): `next(now)`
returns `Wait(ms)`, `Fetch {method, url, body}` or `Done(result)`;
`answer(status, headers, body)` feeds it. The `Pacer` takes the caller's
monotonic milliseconds instead of `Instant`, which `wasm32-unknown-unknown`
lacks. `NodeApi` drives `Call` with ureq; the client's `fetch` driver drives
the same `Call`:

```ts
for (let step = call.next(now()); ; step = call.next(now())) {
  if (step.kind === "wait") await sleep(step.ms, signal);
  else if (step.kind === "fetch") call.answer(await send(step, signal));
  else return step.result;
}
```

`listen` is one long request with an `AbortSignal`. `pollStatus` follows a
poll schedule kept in Rust beside `Call` (one second, doubling to 16,
until a result, the command's TTL or the caller's limit), which the
deploy driver shares; it polls every 100 ms today
(`kda-pact-project/src/driver.rs:41`), right for a local network and too
fast for a public one. A browser sees no rate
headers (1.3), so its pacer measures, as `Pacer` already does without
them. Routes are built from a base URL, a network id and a chain id,
`<url>/chainweb/0.0/<network>/chain/<chain>/pact/api/v1/<route>`, in one
Rust function, which is the URL bug's fix; a custom host function as in
kadena.js is accepted (`createClient((chainId, networkId) => url)`).

### 4.4 The TypeScript API

```ts
import { createClient, decimal, network } from "@pact-toolbox/client";
import { coin } from "./pact/deps/coin";

const mainnet = network("mainnet01");
const client = createClient(mainnet);
const read = await client.local(
  coin.getBalance("k:5b4c...").setMeta({ chainId: "1" }).setNetwork(mainnet).createTransaction(),
  { signatureVerification: false },
);

const tx = coin
  .transfer("k:5b4c...", "k:9d1e...", decimal("1.5"))
  .addSigner("5b4c...", [coin.cap.TRANSFER("k:5b4c...", "k:9d1e...", decimal("1.5")), coin.cap.GAS()])
  .setMeta({ chainId: "1", senderAccount: "k:5b4c..." })
  .setNetwork(mainnet)
  .createTransaction();
const signed = await wallet.sign([tx]);
const result = await client.pollStatus(await client.submit(signed));
```

- One builder: `execution(code)` for hand-written code and the generated
  calls return the same `TransactionBuilder`, which accumulates a plain
  spec (no JSON) and hands it to `buildCommand` in `createTransaction`.
  Verbs as in kadena.js: `addSigner(publicKey | {publicKey, scheme},
  caps)`, `addVerifier`, `addData`, `addKeyset`, `setMeta`, `setNonce`,
  `setNetwork`; `continuation({pactId, step, rollback, data, proof})`.
  `addSigner` takes the capability list itself rather than a callback,
  since generated capabilities are typed values. `createTransaction`
  without a network is an error, since the namespace of a project module
  cannot be resolved without one.
- `network(id, {url?, bindings?})` describes a network once; the plugin's
  virtual module (section 8) exports the manifest's networks already
  described. The same object goes to `setNetwork` and `createClient`.
- `createClient(network | hostFunction)`: `local(cmd,
  {preflight, signatureVerification})`, `submit(cmd | cmd[])` returning
  descriptors `{requestKey, chainId, networkId}`, `pollStatus(descriptors,
  {signal, onPoll})`, `getStatus`, `listen`, `pollCreateSpv(descriptor,
  targetChain)`, and `cut()`. One method per route; flags are options.
- Results: `{requestKey, result: {status: "success", data} | {status:
  "failure", error}, gas, events, continuation, metaData}` with `data` and
  event parameters as section 3.2's values, typed by the call that made
  the command when it came from generated code.
- A network id known to `kda-chainweb-version` (`mainnet01`, `testnet06`
  once it is defined there, `development`) takes its service URL from that
  crate; any other id needs an explicit `url`.

### 4.5 Errors

Each error is a class that keeps the node's or the wallet's own text.
Rust returns tagged variants; the TypeScript layer maps each tag to its
class and adds nothing.

- `PactFailure`: the command ran and failed. Type, message, origin
  function and line, gas, events. Carried in results; thrown only by
  helpers that return a value.
- `CommandRefused`: the node refused the command before running it
  (validation, a bad signature, an expired TTL), with the node's message.
- `HttpError`: any other status, with URL and body.
- `Throttled`: still refused for rate after the call's attempts.
- `NetworkError`: `fetch` itself failed.
- `Timeout`: no result within the TTL or the caller's limit.
- `SignatureError`: a signature that does not verify, naming the key.
- `WalletError`: rejected, not installed or on the wrong network, with the
  wallet's text.

### 4.6 Wire types

`kda-pact-api`'s JSON is written by hand-written encoders, not serde, in
the reference's field order. Each wire type (`Command`, `Payload`,
`ExecMsg`, `ContMsg`, `PublicMeta`, `Signer`, `SigCapability`,
`Verifier`, `UserSig`, `CommandResult`, `PactEvent`, `OnChainError`, the
SPV bodies and the quicksign types) gains a shape beside its encoder: a
static description of its JSON (fields, optionality, nested shapes). A
test encodes representative values of each type and checks the JSON
against its shape, so the description cannot drift from the encoder, and
`kda-pact-codegen` emits `wire.d.ts` from the shapes. The client's API
types (4.4) are written in terms of those generated types.

### 4.7 Values across the boundary

The wasm side converts `JsValue` to `PactValue` given the expected Pact
type, and `PactValue` to `JsValue` with `BigInt` for integers. Where the
type is known (generated calls, results of generated calls, capability
arguments), a branded string is read as that type. Where it is not
(`PactValue` positions, `addData`, results of hand-written code), strings
are strings, `bigint` is an integer, and decimals and times take Pact's
own JSON forms, `{decimal: "1.5"}` and `{time: "..."}`, in both
directions. The branded form exists only where the static type says what
the string is. JavaScript numbers are refused everywhere, since a number
cannot say whether it is an integer or a decimal.

## 5. Wallets

### 5.1 The interface

```ts
interface Wallet {
  readonly id: string;
  readonly name: string;
  readonly icon?: string;
  readonly kind: "injected" | "local" | "remote" | "embedded";
  detect(): Promise<boolean>;
  connect(network: string): Promise<readonly Account[]>;
  disconnect(): Promise<void>;
  accounts(): Promise<readonly Account[]>;
  network(): Promise<NetworkInfo>;
  sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]>;
  on(event: "accounts" | "network" | "disconnect", listener: () => void): () => void;
}
```

`Account` is KIP-37's `{accountName, networkId, contract, keyset,
existsOnChains}` plus the public keys the wallet signs with; `NetworkInfo`
is KIP-39's. `sign` has quicksign's meaning: the wallet adds signatures to
commands it did not build, and returns them with whatever it signed; a
command it declined comes back as it went. The adapter does no checking:
the client's `quicksignResponse` and `addSignatures` (4.1) verify every
returned signature against the command's hash and its signer before it is
used, and recompute the hash from the text.

Sign v1 (the wallet builds the command) is not in the interface. It lets
the wallet choose the nonce, meta and signers, so the command signed is not
the command the application built and previewed, and the deploy engine
cannot journal a command before it exists. Every wallet below except
Zelcore has quicksign.

### 5.2 Adapters

In `@pact-toolbox/wallet`, with no dependencies beyond the client:

- Ecko: `window.kadena`, detected by `isKadena` or `kadena#initialized`;
  `kda_connect`, `kda_requestAccount`, `kda_getNetwork`,
  `kda_requestQuickSign` with `commandSigDatas`; `res_accountChange` as the
  `accounts` event.
- Chainweaver desktop: `http://127.0.0.1:9467/v1/quicksign` with
  `cmdSigDatas`; detected by posting an empty list and reading
  `emptyList`, which prompts nothing (there is no status route); 409 bodies
  become `WalletError` with the text; one request at a time, as the
  server allows.
- Keypair: a secret in memory, for Node scripts and tests, signing through
  `signWithKey`.
- SpireKey: the popup protocol of 1.3, with the origin of every message
  checked against the configured host, `clientDataJSON` normalised to
  base64url by Rust before the signature enters the command, and
  `r:` accounts reported with their keyset. Kept only if a SpireKey host is
  still running when phase 5 starts (decision 11.6).

Optional packages, each with its third-party SDK as a peer dependency:

- `@pact-toolbox/wallet-walletconnect`: `@walletconnect/sign-client`,
  namespace `kadena`, `kadena_quicksign_v1` with `commandSigDatas`,
  accounts from `kadena_getAccounts_v1` and KIP-38 where offered.
- `@pact-toolbox/wallet-magic`: `magic-sdk` and `@magic-ext/kadena`,
  `signTransactionWithSpireKey` per command.

Not ported: Zelcore (sign v1 only, and its detection always succeeds),
MetaMask snap (a third-party snap that signs one command of a batch),
enKrypt (signs a hash it computes from arbitrary data; possible later
through a hash-signing path, but no user has asked). The interface also
fits the web Chainweaver's postMessage protocol (`GET_ACCOUNTS`,
`SIGN_REQUEST` with an unsigned command); whether to add it depends on
whether `wallet.kadena.io` still runs.

A headless `WalletRegistry` in the same package detects the adapters,
remembers the last choice per origin, and reconnects. The connect dialog
is UI and lives in `@pact-toolbox/wallet-ui` (6.4).

### 5.3 Verifying what a wallet returns

The same rule as external signers (`project-and-deploy.md` 4.6): nothing a
signer returns is trusted. Rust recomputes the hash from `cmd`, checks
that `cmd` is the text that was asked for, verifies each signature
against its signer's scheme and key, and refuses a response that adds a
signer, changes the text or signs for a key it was not asked for.

### 5.4 Deploy signing through wallets

The engine asks for signatures with `Request::Sign {step, chain, hash,
payload, keys}` (`kda-pact-project/src/engine.rs:48-86`). In JavaScript
the driver (the addon in Node, the playground wasm in the browser) maps
each key to the wallet account that holds it, sends the payload as an
unsigned command through `wallet.sign`, verifies the result as in 5.3 and
answers `Response::Signed`. A key no connected wallet holds stops the plan
before anything is sent, naming the key and signer, as a missing keystore
key does.

A step runs on every chain of the network, so a 20-chain deploy would
prompt 20 times. `Request::Sign` therefore carries every chain's command of
one step at once (`items: Vec<SignItem>`), which quicksign signs in one
approval; the native driver signs them one by one as now. This is the one
engine change the JS layer needs.

Offline signing in the browser is the CLI's format: the playground writes
the pending signature data (`pact request --unsigned`'s YAML) for
download, and reads back the signed copy or the `pact combine-sigs`
output.

## 6. The development wallet

### 6.1 Keys

The keystore format of `project-and-deploy.md` 4.3 (Argon2id, then
XChaCha20-Poly1305 with the name, scheme and public key as associated
data) is split in `kda-pact-project`: a `KeyRecord` with `seal` and `open`
over a passphrase, which builds for wasm, and the directory store, which
stays native. The dev wallet stores the same records in IndexedDB, one
per key, so `pact key export` and the dev wallet's import read each
other's files with no conversion. TypeScript stores and fetches opaque
records; Rust seals, opens and signs.

Argon2id at 64 MiB grows the wasm memory by 64 MiB, which a wasm instance
never returns. The dev wallet therefore unlocks inside a dedicated worker
that holds the open keys and signs; locking terminates the worker, which
frees the memory and the keys. Unlocking takes about a second; it happens
once per session.

Development accounts (`sender00` to `sender09` and the project's derived
accounts, 4.1 of the deploy plan) are public by construction and are not
sealed; the dev wallet reads them from `.pact/dev.json` through the
plugin's virtual module, in development builds only.

### 6.2 Network gating

The gate is in Rust, on the payload being signed, not in the UI: the
signing function reads the command's network id and refuses mainnet
(`mainnet01`) always, refuses any network other than the local one unless
the user enabled it for this origin, and refuses a development account's
key on any network other than the local one. Defaults: local on, testnet
off until switched on in settings, mainnet not offered. The dev wallet is
a development tool; same-origin scripts can drive it, which is why its
boundary is the network gate rather than the origin.

### 6.3 Approval

On the local network a development account signs without a prompt, the
way the playground's local network does, with a line in the wallet's log.
Every other signature opens the approval dialog. It shows what
`decodePayload` (Rust) reads from the command:

- Network, chain, sender and gas payer, and gas limit times price as the
  maximum fee.
- The code, and the message data as Pact values.
- Per signer, each capability with its arguments as Pact shows them, the
  managed amount named for managed capabilities (3.3), and an unscoped
  signature marked as able to authorise anything in the transaction.
- For a batch, every command, with one decision for all or each.

Approval is a call inside the wallet's own module, never a DOM event.

### 6.4 UI

barq and arc, as the playground. The dev wallet and the connect dialog
are one UI package, `@pact-toolbox/wallet-ui`, mounted into a shadow root
the package creates, so they work inside a React, Vue or plain page
without sharing its styles or framework; `mount(container?)` is the whole
API. The dev wallet is a panel (accounts, balances per chain, the log, the
approval dialog, settings for networks and imported keys); the playground
embeds the same components directly. `ui-shared` and the Lit code go.

## 7. Playground integration

Builds on `playground/DESIGN.md` phases 2, 5 and 6.

- Network selector, in the status bar and the Deploy and run view: Local
  (the in-browser network), testnet, mainnet01, and custom (a URL; the id
  and chain graph come from the node's `/info`). Each real network's URL
  comes from `kda-chainweb-version`. kda-community's hosts serve testnet06
  (`chainweb-node/src/Chainweb/Version/Testnet06.hs`, version code 8;
  `kadena.js/.../client/utils/utils.ts:47-78`), which
  `kda-chainweb-version` does not define; testnet04 is defined there but
  no longer served by the community hosts. Adding testnet06 is a
  prerequisite for a working testnet entry (decision 11.11).
- Read-only browsing of real chains: the Modules view runs `(list-modules)`
  and `(describe-module)` through the client's `local`, unsigned, with
  signature verification off. A module page's surface comes from 3.1's
  model over the code the chain returns; the check host fetches the
  modules that code uses before analysing it (analysis is synchronous, so
  the fetch happens first), and caches every module by hash in IndexedDB.
  Table rows cannot be read through `/local` on a real chain (`Module
  admin is necessary`), so the rows tab says so and offers the indexer's
  GraphQL when the network has one configured.
- Calls on real networks: Read is `local`; Send goes through the selected
  wallet; the simulation is a preflight with the signers' public keys.
- Deploy to real networks: the engine's remote driver, compiled into the
  playground wasm, uses the client's `Call` for its `Local`, `Send` and
  `Poll` requests and the wallet for `Sign` (5.4). The manifest's
  `namespace` is required for real networks, as in the CLI; mainnet adds
  a confirmation that names the network and the fee ceiling.
- Journals: the local network's journal stays in session storage. A real
  network's journal is kept in IndexedDB per workspace, network id and
  genesis hash, in exactly `deployments/<network>/journal.jsonl`'s format,
  and is exported as that file (and imported from it), so a deploy started
  in the playground resumes from the CLI and the reverse. A workspace
  export includes its journals.

## 8. Bundler plugins

`@pact-toolbox/unplugin`, with Vite and Next first.

- Generated files on disk, not virtual `.pact` imports: the plugin keeps
  `[codegen] out` current through the addon's `codegen`, so `tsc`, editors
  and every bundler see ordinary TypeScript, and Next (webpack or
  Turbopack) needs no loader. `import todos from "./todos.pact"` from
  pact-toolbox is migrated by a codemod (9.3). Decision 11.1 holds the
  alternative.
- Development: the plugin attaches to a running `pact dev` (endpoint in
  `.pact/dev.json` answering) or starts one, and stops what it started.
  Deployment is `pact dev`'s alone; the transform deploys nothing.
- Network configuration: a virtual module, `virtual:pact-toolbox/network`,
  exports the networks the manifest names with their URLs and bindings
  (3.5), and, in development builds only, the local network's dev
  accounts. A production build gets no dev accounts and no local network
  unless asked, and never a real secret: the manifest cannot hold one,
  and the only secrets in `.pact/dev.json` are the local network's
  published development keys.
- Hot reload: `pact dev` redeploys on save (`kda-pact-cli/src/dev.rs`). It
  gains a `revision` in `.pact/dev.json`, incremented after each redeploy,
  with each module's hash and the last redeploy's error. The plugin
  regenerates code when a `.pact` file changes (milliseconds, through the
  addon), and when the revision moves it sends a `pact:deployed` HMR event
  with the changed modules; `onDeployed(callback)` in the client's dev
  helper lets an application refetch. A failed redeploy shows in Vite's
  error overlay with its file and line.
- Vite: `pactToolbox()` with `configureServer` for the process and the
  watcher. Next: `withPactToolbox(nextConfig)` starts the process in
  development and supplies the virtual module through webpack and
  Turbopack resolve aliases. The other adapters (webpack, Rspack, Rsbuild,
  esbuild, Rollup) come from unplugin for almost nothing once generation is
  on disk; each is kept if its example test passes (`ecosystem-tools.md`
  section 6).

## 9. Packaging and migration

### 9.1 Packages

- `@pact-toolbox/client`: TypeScript plus the client wasm; ESM only;
  `exports` with `browser` and `node` conditions; the wasm loaded with
  `new URL("./client_bg.wasm", import.meta.url)` in browsers and read from
  disk in Node; works in Node 22 and later, Bun, Deno and workers.
- `@pact-toolbox/wallet`, `@pact-toolbox/wallet-walletconnect`,
  `@pact-toolbox/wallet-magic`, `@pact-toolbox/wallet-ui`.
- `@pact-toolbox/unplugin`.
- `@pact-toolbox/node`: the napi addon, with one package per target as
  napi-rs publishes them (`@pact-toolbox/node-darwin-arm64`,
  `-darwin-x64`, `-linux-x64-gnu`, `-linux-arm64-gnu`,
  `-win32-x64-msvc`), the five targets of the `pact` release
  (`editors/README.md`), as optional dependencies chosen by `os` and
  `cpu`. Built in the release workflow beside `pact`, same version.
- `@pact-toolbox/pact-wasm`: the playground wasm, for embedding the
  REPL, checker and in-browser network elsewhere.
- `@pact-toolbox/test`: the Vitest helper over `pact dev --ephemeral
  --port 0`. `create-pact-toolbox-app`: a wrapper over `pact new`.

Every package releases with `pact`, at its version, from the kadena-rs
release workflow.

### 9.2 Size budget

The client wasm must stay under 300 KB gzipped after `wasm-opt -Oz`,
checked in CI, which fails above it and prints the size on every build;
the measurement in section 2 (327 KB before `wasm-opt`, with the VM
linked) says the budget is reachable once the `vm` feature is off. The
TypeScript of `@pact-toolbox/client` stays under 15 KB gzipped. The dev
wallet and wallet UI are separate entry points and never load in an
application that does not import them.

### 9.3 Migration

- `pact migrate` (`ecosystem-tools.md` phase 5) also writes `[codegen]`
  from the old unplugin options.
- A codemod (`npx @pact-toolbox/unplugin migrate`) rewrites `.pact`
  imports to the generated modules, `execution(...)`/`continuation(...)`
  from `@pact-toolbox/transaction` to the client, and wallet imports to
  `@pact-toolbox/wallet`.
- Final releases of the replaced packages print their replacement on
  import. `transaction`, `chainweb-client`, `signers`, `crypto` and
  `types` become `client`. `wallet-core` and `wallet-adapters` become
  `wallet`. `dev-wallet`, `ui-shared` and `wallet-ui` become `wallet-ui`.
  `pact-transformer` becomes `node`, and `kda` becomes the generated
  `coin` and `ns` modules. `runtime`, `script`, `network`, `docker`,
  `prelude`, `config`, `fabricator`, `init`, `node-utils` and `utils` are
  replaced by `pact` commands, as `ecosystem-tools.md` section 2 decided.
- Done when the two pact-toolbox examples and the app template migrate
  with the tools alone and run on `pact dev`.

## 10. Phases

Costs are new code, tests included, at this repository's density; days
are one person's.

1. Wasm-ready core (2 days, about 1,300 lines). `kda-pact-api`'s `vm`
   feature, the client encoding mode and quicksign types;
   `kda-chainweb-sync`'s `Call` and clock-driven `Pacer` behind the
   `native` split, `NodeApi` driving `Call` with no behaviour change;
   network URLs in `kda-chainweb-version`. Done: `just ready` passes,
   `NodeApi` tests unchanged, the client crates build for wasm32.
2. Client (4 days, about 1,200 lines of Rust and 1,100 of TypeScript).
   The `client` module, value conversion, wire shapes and `wire.d.ts`,
   the builder, `createClient` with the fetch driver, errors. Done:
   signatures and hashes match `kda-pact-api` on shared vectors; a
   command built in Node is accepted by `pact dev` and by testnet with
   `local`; every payload survives a JavaScript round trip; size under
   budget.
3. Codegen (5 days, about 2,800 lines). The interface model with the
   wasm surface and the breaking check moved onto it, `kda-pact-codegen`,
   `pact codegen`, `[codegen]`. Done: goldens pass `tsc --strict`;
   integer and decimal round trips beyond 2^63; the generated `coin`
   transfers on `pact dev`.
4. Addon and plugins (4 days, about 900 lines of Rust and 900 of
   TypeScript, plus the prebuild workflow). `kda-pact-node`, the Vite and
   Next adapters, `pact dev`'s revision, HMR. Done: both examples run with
   regeneration and redeploy on save; prebuilds install on the five
   targets.
5. Wallets (5 days, about 1,800 lines of TypeScript and 300 of Rust).
   The interface, registry, Ecko, Chainweaver, keypair, SpireKey if kept,
   WalletConnect, Magic; the batched `Sign`; the JS deploy driver. Done:
   each adapter signs a transfer on testnet by hand, recorded in the PR;
   a deploy to testnet signed through Ecko with one approval for all
   chains.
6. Dev wallet (5 days, about 400 lines of Rust and 1,800 of TypeScript).
   `KeyRecord`, the worker, gating, the barq and arc UI and approval
   dialog. Done: no secret outside a sealed record or the worker; mainnet
   refused by Rust; a key exported by `pact key export` imports and signs.
7. Playground on real networks (5 days, about 500 lines of Rust and 1,200
   of TypeScript; overlaps `playground/DESIGN.md` phase 6). Selector,
   remote browsing with the module cache, deploy through wallets, journals
   in IndexedDB with export. Done: browse mainnet's `coin`, deploy the
   todo example to testnet from the playground, resume it with `pact
   deploy`.
8. Packaging and migration (3 days, about 600 lines). Release workflow
   for npm, size check, codemod, deprecation releases. Done: section 9.3's
   criterion.

About 15,000 lines and 33 working days, of which phases 1 to 4 (15 days)
make the client and codegen usable on their own.

Prerequisites outside this plan: testnet06 in `kda-chainweb-version` for
phases 5 and 7; the public `salamaashoush/kadena-rs` release workflow
(`ecosystem-tools.md` phase 0) for publishing.

## 11. Decisions for the user

1. Generated TypeScript files on disk (this design) or virtual `.pact`
   imports as pact-toolbox has them. Files on disk need no plugin for
   `tsc`, editors or Next; virtual imports keep pact-toolbox's import
   style but need a declaration file per contract and a loader per
   bundler.
2. The native addon or a `pact` subprocess for the plugins. The addon is
   what `ecosystem-tools.md` decided and is faster per save; spawning
   `pact codegen --json` needs no prebuilds for five targets and no
   second binary to keep in step, at about 20 ms a call.
3. Keep `@kadena/client`'s verbs and command shapes (this design) or a
   fresh API. Keeping them makes migration from kadena.js mostly imports;
   the cost is names such as `senderAccount` that are not ours.
4. camelCase function names in generated code (this design) or Pact's own
   names as quoted properties (`coin["get-balance"]`).
5. Drop sign v1 and with it Zelcore (this design), or carry a second
   signing path for wallets without quicksign.
6. SpireKey and the web Chainweaver adapters only if a host still runs
   them, or not at all.
7. The dev wallet's UI on barq and arc (a 0.2 pre-release, shared with the
   playground) inside a shadow root, or plain custom elements with no
   framework.
8. Whether the dev wallet may hold testnet keys at all (opt-in per origin
   in this design), or stays local-only and leaves testnet to real
   wallets.
9. The engine's batched `Sign` (one approval per step across chains), a
   change to `kda-pact-project`'s engine.
10. Deploys from browser applications other than the playground: this
    design keeps the engine in the addon and the playground wasm only, so
    `@pact-toolbox/client` stays small.
11. Which testnet the tools target: add testnet06 to
    `kda-chainweb-version` and offer it, keep testnet04, or both.

## Decisions (user, 2026-11-27)

- Generated TypeScript is written to files on disk.
- Bundler plugins call Rust codegen through the native addon
  (`kda-pact-node`, napi-rs).
- The JS client gets a fresh API rather than @kadena/client's names and
  shapes.
- Generated function names are camelCase; the Pact name stays in
  metadata and errors.
- Sign v1 and the Zelcore adapter are dropped; only quicksign wallets.
- SpireKey and web Chainweaver adapters are kept only if a host still
  runs them (tested; otherwise dropped).
- The dev wallet UI is barq and arc in a shadow root.
- The dev wallet holds local keys by default; testnet keys only after an
  explicit opt-in with a warning; mainnet is refused in Rust.
- The deploy engine batches signing per step: one wallet approval covers
  every chain of a step.
- Browser apps other than the playground get the deploy engine only as a
  separate opt-in package; the app client stays under its size budget.
- Tooling targets testnet06, which kda-chainweb-version gains (graph,
  forks, genesis checked against chainweb-node); testnet04 stays as a
  historical definition.
- Packaging (user, 2026-11-27): one package per runtime, each carrying
  its own tree-shakable TypeScript glue (ESM, `sideEffects: false`).
  `@pact-toolbox/wasm` is universal (browser, Node, Bun, Deno, workers)
  with subpath entries: `/client` loads only the client wasm (budget
  300 KB gzip), `/full` loads the full wasm (REPL, checker, network, LSP,
  deploy engine); each wasm file loads only when its entry is imported.
  `@pact-toolbox/node` is the napi addon with its TypeScript glue; its
  per-platform binaries stay in napi-rs's optional platform packages, so
  users install only `@pact-toolbox/node`. There are no separate
  `@pact-toolbox/client` or `@pact-toolbox/pact-wasm` packages.
- Same API surface on both runtimes (user, 2026-11-27):
  `@pact-toolbox/node` exposes the whole API natively through napi
  (client, codegen, checker, network, deploy) for Node and Bun, never
  going through wasm; `@pact-toolbox/wasm` exposes the identical API for
  browsers and other runtimes. The surface is defined once in a Rust
  bindings crate (plain Rust functions and types); `kda-pact-wasm`
  (wasm-bindgen) and `kda-pact-node` (napi-rs) are thin adapters with no
  logic. One set of TypeScript types is generated from the Rust
  definitions and exported identically by both packages, and one
  contract test suite runs against both.
- Runtime and toolchain are separate (user, 2026-11-27), after
  surveying esbuild/esbuild-wasm, swc, lightningcss, tree-sitter, Biome,
  oxc (whose wasm build drifted to 0.60.0 against 0.160.0 native), Prisma,
  Sui and viem. Four packages in two pairs, each pair one API surface:
  runtime (apps' dependency): `@pact-toolbox/node` (napi) and
  `@pact-toolbox/wasm` (browsers, workers, Deno): commands, hashing,
  signing, quicksign and wallet signing, the Chainweb client, value
  encoding, descriptor calls for generated code; no compiler.
  Toolchain (devDependency): `@pact-toolbox/toolchain` (napi) and
  `@pact-toolbox/toolchain-wasm`: compiler and type checker, REPL, LSP,
  formatter, codegen, the in-process network, the deploy engine (the
  verifier is native only). Both pairs are defined once in Rust, released
  at one version with `pact`, checked by one contract suite per pair; the
  runtime never depends on the toolchain. This replaces the `/client` and
  `/full` entries above.
- Wallet packages (user, 2026-11-27): `@pact-toolbox/wallet` is the
  wallet-agnostic API (one `Wallet` interface: connect, accounts, network
  switch, events, one quicksign `sign`; an adapter registry with
  detection; every returned signature verified in Rust through the
  runtime package). Adapters are separate packages so apps install only
  what they use: `wallet-ecko`, `wallet-walletconnect`, `wallet-spirekey`
  and `wallet-chainweaver` (kept only if hosted), `wallet-magic`
  (optional), `wallet-dev`. `@pact-toolbox/wallet-ui` holds
  framework-agnostic web components built with barq and arc in a shadow
  root: connect dialog, account picker, signing approval listing each
  signature's capabilities. `@pact-toolbox/dev-wallet` is a standalone
  widget for apps, separate from the playground: keys in the Rust
  keystore through the runtime package (no compiler), encrypted in
  IndexedDB, the project's dev accounts by default, testnet opt-in,
  mainnet refused in Rust, injected only into dev builds by the bundler
  plugin so it can never reach a production bundle. The playground uses
  the same widget.
- Runtime size (user, 2026-11-27): the runtime builds drop WebAuthn
  P-384/P-521 verification (a kda-pact-crypto feature, on wherever the VM
  is, so nodes keep full parity) to meet the 300 KB gzip budget.
- Accounts toolkit (user, 2026-11-27): one Rust module driven by the Call
  state machine: balance, details and exists across chains; create,
  transfer, transfer-create; cross-chain transfer with automatic SPV
  continuation paid by kadena-xchain-gas; network-aware fund (local
  operator, testnet06 faucet gas station, or a named account). Exposed
  as `pact account ...`, runtime helpers, toolchain test helpers and the
  playground wallet's Fund.
- Runtime size (user, 2026-11-27): curve25519-dalek's precomputed tables
  are a kda-pact-crypto feature (`precomputed-tables`), on wherever the
  VM is; runtime builds sign Ed25519 more slowly with identical results.
  The runtime wasm is 277.6 KB gzip.
- Bound module refs (user, 2026-11-27): modules in bound namespaces export
  a lazy `BoundModRef<I>` via `.ref` that works directly in generated
  calls, capabilities, message data and `iface.at(ref)`, resolved by Rust
  at `.build(network)` against `network.bindings`, plus an explicit
  `resolveRef(ref, network)` helper returning a concrete `ModRef<I>`.
- Keystore and dev-wallet wasm budget (user, 2026-11-27): keep
  `@pact-toolbox/wasm` under the 300 KB gzip budget (`307,200` bytes).
  Because `KeyRecord` (`unicode-normalization` NFKC + Argon2id +
  XChaCha20-Poly1305) plus `DevWallet` measured 368.2 KB gzip in the
  runtime wasm, `KeyRecord` lives in `kda-pact-api` (shared with
  `kda-pact-project::keystore`), `DevWallet` lives in
  `kda-pact-bindings::wallet`, and `@pact-toolbox/dev-wallet` ships its
  own zero-compiler wasm (`kda-pact-dev-wallet-wasm`, 229.8 KB gzip) so
  production apps never pay for dev-wallet crypto.
- Wallet adapters (user, 2026-11-27): SpireKey and web Chainweaver
  adapters are dropped. Ship `@pact-toolbox/wallet` (interface, registry,
  keypair signer, Rust verification helpers) plus separate packages
  `@pact-toolbox/wallet-ecko`, `@pact-toolbox/wallet-chainweaver`
  (desktop `127.0.0.1:9467/v1/quicksign`),
  `@pact-toolbox/wallet-walletconnect`, `@pact-toolbox/wallet-magic`,
  `@pact-toolbox/wallet-dev`, `@pact-toolbox/wallet-ui` (barq + arc in a
  shadow root) and standalone `@pact-toolbox/dev-wallet`.
