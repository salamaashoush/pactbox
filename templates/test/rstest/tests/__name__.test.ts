/// <reference types="@pact-toolbox/rstest/client" />
import { capability } from "@pact-toolbox/node";
import { expect, test } from "@pact-toolbox/rstest";

import { {{camel_name}} } from "../src/pact/index.js";

test("stores and reads a message", async ({ network, client, accounts }) => {
  const { alice } = accounts;
  const tx = {{camel_name}}
    .setMessage("greeting", "hello from rstest")
    .signer(alice.publicKey, [capability("coin.GAS")])
    .meta({ chainId: "0", sender: alice.account })
    .build(network);
  const sent = await client.send(alice.sign(tx));
  const results = await client.poll(sent);
  const result = results[sent[0]!.requestKey];
  expect(result).toSucceed();

  const read = await client.local(
    {{camel_name}}.getMessage("greeting").meta({ chainId: "0", sender: alice.account }).build(network),
  );
  expect(read).toSucceed();
  if (read.result.status === "success") {
    expect(read.result.data).toBe("hello from rstest");
  }
});
