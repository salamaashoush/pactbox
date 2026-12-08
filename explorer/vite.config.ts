import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import barq from "@barqjs/vite";
import { defineConfig, type Plugin, type PluginOption } from "vite";

const API_TARGET = process.env.EXPLORER_API_URL || "http://127.0.0.1:1848";

/**
 * Skips running `barq-compiler`'s transform over pre-compiled `@barqjs/core`
 * chunks under `node_modules`.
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
      if (id.includes("/node_modules/@barqjs/core/dist/")) {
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
 * If `@barqjs/vite` emits a separate `barq-atoms.css`, fold it into the single
 * embedded `assets/explorer.css` and remove its extra `<link>` from `index.html`.
 */
function oneStylesheet(): Plugin {
  return {
    name: "explorer:one-stylesheet",
    apply: "build",
    writeBundle(options) {
      const dir = options.dir ?? "dist";
      const atoms = join(dir, "assets", "barq-atoms.css");
      const sheet = join(dir, "assets", "explorer.css");
      if (existsSync(atoms) && existsSync(sheet)) {
        writeFileSync(sheet, readFileSync(sheet, "utf8") + readFileSync(atoms, "utf8"));
        rmSync(atoms);
      } else if (existsSync(atoms)) {
        rmSync(atoms);
      }
      const html = join(dir, "index.html");
      if (existsSync(html)) {
        writeFileSync(html, readFileSync(html, "utf8").replace(/\s*<link[^>]*barq-atoms\.css[^>]*>/, ""));
      }
    },
  };
}

export default defineConfig(async () => ({
  base: "/explorer/",
  plugins: [...(await barqSafe()), oneStylesheet()],
  server: {
    port: 5174,
    proxy: {
      "/graphql": { target: API_TARGET, ws: true },
      "/info": API_TARGET,
      "/chainweb": API_TARGET,
      "/txs": API_TARGET,
      "/stats": API_TARGET,
      "/dev": API_TARGET,
      "/make-blocks": API_TARGET,
    },
  },
  resolve: {
    dedupe: ["@barqjs/core", "@barqjs/web"],
  },
  build: {
    target: "es2022",
    outDir: "../crates/pactbox-chainweb-indexer/explorer",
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
