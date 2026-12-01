import { expect, test } from "@pact-toolbox/vitest";

import { {{camel_name}} } from "../src/pact/index.js";

test("stores and reads a message", async ({ client, accounts }) => {
  const { alice } = accounts;
  const result = await client.submitAndPoll(
    {{camel_name}}
      .setMessage("greeting", "hello from vitest")
      .meta({ chainId: "0", sender: alice.account })
      .sign(alice.signer),
  );
  expect(result).toSucceed();
  expect(await client.read({{camel_name}}.getMessage("greeting"), { chainId: "0" })).toBe("hello from vitest");
});
