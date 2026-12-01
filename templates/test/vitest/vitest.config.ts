import { pactToolbox } from "@pact-toolbox/vitest";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [pactToolbox()],
});
