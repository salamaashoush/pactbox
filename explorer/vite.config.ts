import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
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

/**
 * `pact`'s server embeds exactly `explorer.js` and `explorer.css`
 * (`pactbox-server`'s `explorer.rs`), so barq's atoms sheet, which it emits
 * as a file of its own to link last, is appended to the one stylesheet and
 * its link dropped. Appending keeps the atoms after the module rules.
 */
function oneStylesheet(): Plugin {
  return {
    name: "explorer:one-stylesheet",
    apply: "build",
    writeBundle(options) {
      const dir = options.dir ?? "dist";
      const atoms = join(dir, "assets", "barq-atoms.css");
      const sheet = join(dir, "assets", "explorer.css");
      writeFileSync(sheet, readFileSync(sheet, "utf8") + readFileSync(atoms, "utf8"));
      rmSync(atoms);
      const html = join(dir, "index.html");
      writeFileSync(html, readFileSync(html, "utf8").replace(/\s*<link[^>]*barq-atoms\.css[^>]*>/, ""));
    },
  };
}

export default defineConfig(async () => ({
  base: "/explorer/",
  plugins: [...(await barqSafe()), oneStylesheet()],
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
    dedupe: ["@barqjs/arc", "@barqjs/aria", "@barqjs/core", "@barqjs/css", "@barqjs/lucide", "@barqjs/web"],
  },
  build: {
    target: "es2022",
    outDir: "../crates/pactbox-server/explorer",
    emptyOutDir: true,
    cssCodeSplit: false,
    rollupOptions: {
      output: {
        entryFileNames: "assets/explorer.js",
        chunkFileNames: "assets/[name].js",
        assetFileNames: (info: { name?: string }) =>
          info.name === "barq-atoms.css"
            ? "assets/barq-atoms.css"
            : info.name?.endsWith(".css")
              ? "assets/explorer.css"
              : "assets/[name][extname]",
      },
    },
  },
}));
