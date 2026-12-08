import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginPactbox } from "@pactbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginPactbox(), pluginReact()],
});
