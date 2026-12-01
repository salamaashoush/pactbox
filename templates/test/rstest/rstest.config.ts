import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest";

export default defineConfig({
  extends: withPactToolbox(),
});
