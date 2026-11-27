// Marmalade's ledger through its own module and through the poly-fungible
// interface it implements.

import { decimal } from "@pact-toolbox/client";
import { ledger, polyFungibleV3 } from "./index";

const amount = decimal("1.0");
ledger.transfer("t:token", "k:alice", "k:bob", amount);
ledger.cap.TRANSFER("t:token", "k:alice", "k:bob", amount).managed satisfies "amount";
polyFungibleV3.at(ledger.ref).getBalance("t:token", "k:alice");
ledger.pact.sale("t:token", "k:alice", amount, 3600n);
// @ts-expect-error a timeout is an integer
ledger.pact.sale("t:token", "k:alice", amount, 3600);
