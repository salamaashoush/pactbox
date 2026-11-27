// An application's use of generated modules: what must type-check, and,
// under `@ts-expect-error`, what must not.

import {
  decimal,
  network,
  resolveRef,
  time,
  type BoundModRef,
  type ManagedCapability,
  type ModRef,
  type PactDecimal,
} from "@pact-toolbox/wasm";
import { coin, escrow, fungibleV2, guards } from "./index";
import type { Deal } from "./escrow";

const amount: PactDecimal = decimal("1.5");

coin.transfer("k:alice", "k:bob", amount);
// @ts-expect-error a decimal is never a JavaScript number
coin.transfer("k:alice", "k:bob", 1.5);
// @ts-expect-error nor a plain string
coin.transfer("k:alice", "k:bob", "1.5");

const precision: bigint | undefined = coin.precision().result;
const balance: PactDecimal | undefined = coin.getBalance("k:alice").result;

escrow.echoUnits(9007199254740993n);
// @ts-expect-error an integer is a bigint, never a number
escrow.echoUnits(10);

const transfer: ManagedCapability<"amount"> = coin.cap.TRANSFER("k:alice", "k:bob", amount);
coin.cap.GAS();
coin.event.TRANSFER.match([]).map(([sender, receiver, moved]) => [sender, receiver, moved satisfies PactDecimal]);

const crosschain = coin.pact.transferCrosschain("k:alice", "k:bob", { keys: ["k"], pred: "keys-all" }, "1", amount);

const fungible: ModRef<"fungible-v2"> = coin.ref;
fungibleV2.at(coin.ref).transfer("k:alice", "k:bob", amount);
// @ts-expect-error escrow implements no interface
fungibleV2.at(escrow.ref);
const boundEscrow: BoundModRef<never> = escrow.ref;
// @ts-expect-error a bound ref has no concrete refName until resolved against a network
void boundEscrow.refName;
const resolvedEscrow: ModRef<never> = resolveRef(escrow.ref, network("testnet06", { bindings: { app: "n_abc" } }));

guards.afterDate(time(new Date(0)));
const minimum: bigint = coin.constants.MINIMUM_PRECISION;
const fee: PactDecimal = escrow.constants.FEE;

declare const deal: Deal;
const units: bigint = deal.units;
const token: ModRef<"fungible-v2"> = deal.token;
escrow.openDeal(
  "id",
  "buyer",
  "seller",
  deal.amount,
  units,
  deal.deadline,
  deal.guard,
  ["tag"],
  { note: "text", nested: { count: 1n } },
  token,
);
escrow.pact.settle("id", fee);

export const used = [precision, balance, transfer, crosschain, fungible, minimum, boundEscrow, resolvedEscrow];
