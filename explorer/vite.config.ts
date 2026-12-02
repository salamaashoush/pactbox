import { fileURLToPath } from "node:url";

import barq from "@barqjs/vite";
import { defineConfig, type Plugin, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
const BARQ_ROOT = fileURLToPath(new URL("../../barq", import.meta.url));

/**
 * Avoids running `barq-compiler`'s cross-module CSS folder over pre-compiled
 * runtime chunks under `barq/packages/core/dist/` (which contain circular JS
 * chunk imports and no Barq JSX/CSS).
 */
async function barqSafe(): Promise<PluginOption[]> {
  const raw: unknown = await (barq() as unknown as Promise<unknown>);
  const flat: Plugin[] = [];
  const walk = (item: unknown): void => {
    if (Array.isArray(item)) {
      for (const child of item) walk(child);
    } else if (item && typeof item === "object") {
      flat.push(item as Plugin);
    }
  };
  walk(raw);
  return flat.map((plugin) => {
    if (!plugin || plugin.name !== "barq-compiler" || !plugin.transform) return plugin;
    const orig = typeof plugin.transform === "function" ? plugin.transform : plugin.transform.handler;
    const wrapped = function (this: unknown, code: string, id: string, options?: unknown) {
      if (id.includes("/barq/packages/core/dist/") || id.includes("/node_modules/@barqjs/core/dist/")) {
        return null;
      }
      return (orig as (code: string, id: string, options?: unknown) => unknown).call(
        this,
        code,
        id,
        options,
      );
    };
    return {
      ...plugin,
      transform:
        typeof plugin.transform === "function"
          ? wrapped
          : { ...plugin.transform, handler: wrapped },
    };
  });
}

export default defineConfig(async () => ({
  base: "/explorer/",
  plugins: await barqSafe(),
  server: {
    port: 5174,
    fs: {
      allow: [REPO_ROOT, BARQ_ROOT],
    },
    proxy: {
      "/graphql": "http://127.0.0.1:1848",
      "/stats": "http://127.0.0.1:1848",
      "/info": "http://127.0.0.1:1848",
      "/chainweb": "http://127.0.0.1:1848",
    },
  },
  resolve: {
    dedupe: ["@barqjs/core", "@barqjs/css", "@barqjs/lucide", "@barqjs/web"],
  },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    cssCodeSplit: false,
    rollupOptions: {
      output: {
        entryFileNames: "assets/explorer.js",
        chunkFileNames: "assets/[name].js",
        assetFileNames: (info: { name?: string }) =>
          info.name?.endsWith(".css") ? "assets/explorer.css" : "assets/[name][extname]",
      },
    },
  },
}));
