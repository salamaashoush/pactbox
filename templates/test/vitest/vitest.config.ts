import { pactbox } from "@pactbox/vitest/plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [pactbox()],
});
