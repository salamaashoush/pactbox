import crosschainRepl from "./crosschain/crosschain.repl?raw";
import escrowPact from "./escrow/escrow.pact?raw";
import escrowRepl from "./escrow/escrow.repl?raw";
import midnightSecretCounterManifest from "./midnight-secret-counter/pact.toml?raw";
import midnightSecretCounterPact from "./midnight-secret-counter/secret-counter.pact?raw";
import shieldedTransferManifest from "./shielded-transfer/pact.toml?raw";
import shieldedTransferPact from "./shielded-transfer/shielded-transfer.pact?raw";
import tokenPact from "./token/token.pact?raw";
import tokenManifest from "./token/pact.toml?raw";
import tokenRepl from "./token/token.repl?raw";

import type { Files } from "../pact/protocol.ts";
import type { CompileTarget } from "../pact/target.ts";

export interface Example {
  id: string;
  title: string;
  description: string;
  /** The script Run and the tests start from, or the primary contract file. */
  entry: string;
  /** Compilation target automatically selected when this example is opened. */
  target?: CompileTarget;
  files: Files;
}

export const EXAMPLES: readonly Example[] = [
  {
    id: "token",
    title: "Token transfer",
    description:
      "A fungible token with keyset-guarded accounts and a managed TRANSFER capability, deployable as a project.",
    entry: "token.repl",
    files: { "pact.toml": tokenManifest, "token.pact": tokenPact, "token.repl": tokenRepl },
  },
  {
    id: "escrow",
    title: "Escrow defpact",
    description: "A two-step sale as a defpact, continued to completion and rolled back.",
    entry: "escrow.repl",
    files: { "escrow.pact": escrowPact, "escrow.repl": escrowRepl },
  },
  {
    id: "crosschain",
    title: "Cross-chain transfer",
    description: "coin moved from chain 0 to chain 1 of a three-chain network with an SPV proof.",
    entry: "crosschain.repl",
    files: { "crosschain.repl": crosschainRepl },
  },
  {
    id: "shielded-transfer",
    title: "Shielded transfer",
    description:
      "BN254 Groth16 Poseidon preimage proof with zk.witness, zk.disclose, and @model [(zk) (field-bits ...)] for Kadena ZK.",
    entry: "shielded-transfer.pact",
    target: "kadena-zk",
    files: {
      "pact.toml": shieldedTransferManifest,
      "shielded-transfer.pact": shieldedTransferPact,
    },
  },
  {
    id: "midnight-secret-counter",
    title: "Secret counter (Midnight)",
    description:
      "Midnight Moonproof IR v3 / ZKIR v3.2 contract with Counter ADT, nullifier-table Set, zk.witness, zk.transient-hash, zk.commit, zk.disclose, and zk.checkpoint.",
    entry: "secret-counter.pact",
    target: "midnight",
    files: {
      "pact.toml": midnightSecretCounterManifest,
      "secret-counter.pact": midnightSecretCounterPact,
    },
  },
];
