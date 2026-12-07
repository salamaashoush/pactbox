#!/usr/bin/env node
/**
 * Serves the `@barqjs/arc-playground/origin` bundle on its own local origin
 * (default `http://127.0.0.1:4174`) so a built Playground hosted on
 * `http://localhost:4173/playground/` can run live dApp previews with full
 * origin isolation.
 */
import { servePreviewOrigin } from "@barqjs/arc-playground/origin";

const host = process.env.PREVIEW_ORIGIN_HOST ?? "127.0.0.1";
const port = Number(process.env.PREVIEW_ORIGIN_PORT ?? "4174");

const server = await servePreviewOrigin({ host, port });
console.log(`Playground preview origin listening on ${server.origin}`);

const stop = () => {
  void server.close().finally(() => process.exit(0));
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
