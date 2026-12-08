# Security Policy

## Scope

Security reports are welcomed across every layer of **PactBox**, including:

- **Consensus & Chainweb**: block/header validation, cut extension, SPV proofs, mempool acceptance, and RocksDB/EVM state transitions.
- **Pact 5 VM & Compiler**: capability enforcement, guard evaluation, gas accounting, arithmetic/decimal soundness, and formal verification soundness.
- **Cryptography & Signing**: Ed25519, WebAuthn, post-quantum SLH-DSA (`FIPS 205`), Blake2b/Blake2s, Poseidon/BN254 pairings, and Argon2id + XChaCha20-Poly1305 key sealing.
- **Wallets & Bundlers**: `@pactbox/dev-wallet` worker isolation and `mainnet01` signing gate, `@pactbox/wallet-ui` Shadow DOM isolation, and `@pactbox/unplugin` production secret scanning.

## Reporting a Vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Instead, please report privately via **GitHub Private Vulnerability Reporting**:

1. Navigate to the repository's **Security** tab on GitHub.
2. Select **Advisories** -> **Report a vulnerability**.
3. Include a clear description of the issue, affected crate(s) or package(s), reproduction steps or proof-of-concept, and expected impact.

## Response Targets

- **Acknowledgement**: within 48 hours.
- **Initial triage & severity assessment**: within 5 business days.
- **Coordinated disclosure**: we will work with reporters on a fix and release timeline before public advisory publication.

## Supported Versions

Security fixes are applied to the `main` branch and the latest tagged release.

## Independence & Trademarks

PactBox is an independent open-source project and is not affiliated with, endorsed by, or sponsored by Kadena LLC. "Kadena", "Chainweb", and "Pact" are trademarks of their respective owners and are used strictly to describe language, protocol, and network compatibility.
