import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest/preset";

export default defineConfig({
  extends: withPactToolbox(),
});
