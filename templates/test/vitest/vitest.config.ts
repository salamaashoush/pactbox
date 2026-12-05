import { pactToolbox } from "@pact-toolbox/vitest/plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [pactToolbox()],
});
