import { defineConfig } from "@rstest/core";
import { withPactbox } from "@pactbox/rstest/preset";

export default defineConfig({
  extends: withPactbox(),
});
