import starterExamples from "virtual:pact-toolbox/starter-examples";

import crosschainRepl from "./crosschain/crosschain.repl?raw";
import midnightSecretCounterManifest from "./midnight-secret-counter/pact.toml?raw";
import midnightSecretCounterPact from "./midnight-secret-counter/secret-counter.pact?raw";
import shieldedTransferManifest from "./shielded-transfer/pact.toml?raw";
import shieldedTransferPact from "./shielded-transfer/shielded-transfer.pact?raw";

import type { Files } from "../pact/protocol.ts";
import type { CompileTarget } from "../pact/target.ts";

export interface Example {
  id: string;
  title: string;
  description: string;
  /** The script Run and the tests start from, or the primary contract/UI file. */
  entry: string;
  /** Compilation target automatically selected when this example is opened. */
  target?: CompileTarget;
  files: Files;
}

const SNIPPET_EXAMPLES: readonly Example[] = [
  {
    id: "crosschain",
    title: "Cross-chain transfer",
    description: "coin moved from chain 0 to chain 19 of a 20-chain Petersen network with an SPV proof.",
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

export const EXAMPLES: readonly Example[] = [
  ...starterExamples.map((one) => ({
    id: one.id,
    title: one.title,
    description: one.description,
    entry: one.entry,
    files: { ...one.files },
  })),
  ...SNIPPET_EXAMPLES,
];
