import { pactToolbox } from "@pact-toolbox/unplugin/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [pactToolbox()],
});
