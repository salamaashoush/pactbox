import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginPactToolbox } from "@pact-toolbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginPactToolbox(), pluginReact()],
});
