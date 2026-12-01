import type { VirtualFsTree } from "@barqjs/arc-workbench";
import { clearChainState } from "./chain-store.ts";
import type { Files } from "./protocol.ts";

/** One persisted playground workspace stored in IndexedDB. */
export interface SavedProject {
  readonly id: string;
  readonly name: string;
  readonly template: string;
  readonly activeFile: string;
  readonly files: Files;
  readonly updatedAt: number;
}

const DB_NAME = "pact-playground-projects";
const STORE_NAME = "projects";
const LAST_KEY = "pact-playground:last-project";
const MAX_IMPORT_BYTES = 1024 * 1024 * 2; // 2 MiB per text file
const IGNORED_SEGMENTS = new Set(["node_modules", ".git", "dist", ".next", "target", ".pact"]);

// ---- CRC32 + Zero-Dependency ZIP Export / Import ----

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    c = CRC_TABLE[(c ^ bytes[i]!) & 0xff]! ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

/** Encodes a flat `path -> text` map into a standard PKZIP archive (store mode). */
export function encodeProjectZip(projectName: string, files: Files): Uint8Array {
  const encoder = new TextEncoder();
  const root = projectName.replace(/[^a-zA-Z0-9._-]+/g, "-").replace(/^-+|-+$/g, "") || "pact-project";
  const entries = Object.entries(files)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([path, text]) => {
      const nameBytes = encoder.encode(`${root}/${path.replace(/^\/+/, "")}`);
      const dataBytes = encoder.encode(text);
      return { nameBytes, dataBytes, crc: crc32(dataBytes) };
    });

  const localParts: Uint8Array[] = [];
  const centralParts: Uint8Array[] = [];
  let offset = 0;

  for (const entry of entries) {
    const local = new Uint8Array(30 + entry.nameBytes.length + entry.dataBytes.length);
    const lv = new DataView(local.buffer);
    lv.setUint32(0, 0x04034b50, true);
    lv.setUint16(4, 20, true);
    lv.setUint16(6, 0x0800, true); // UTF-8
    lv.setUint16(8, 0, true); // store
    lv.setUint32(14, entry.crc, true);
    lv.setUint32(18, entry.dataBytes.length, true);
    lv.setUint32(22, entry.dataBytes.length, true);
    lv.setUint16(26, entry.nameBytes.length, true);
    local.set(entry.nameBytes, 30);
    local.set(entry.dataBytes, 30 + entry.nameBytes.length);
    localParts.push(local);

    const central = new Uint8Array(46 + entry.nameBytes.length);
    const cv = new DataView(central.buffer);
    cv.setUint32(0, 0x02014b50, true);
    cv.setUint16(4, 20, true);
    cv.setUint16(6, 20, true);
    cv.setUint16(8, 0x0800, true);
    cv.setUint16(10, 0, true);
    cv.setUint32(16, entry.crc, true);
    cv.setUint32(20, entry.dataBytes.length, true);
    cv.setUint32(24, entry.dataBytes.length, true);
    cv.setUint16(28, entry.nameBytes.length, true);
    cv.setUint32(42, offset, true);
    central.set(entry.nameBytes, 46);
    centralParts.push(central);

    offset += local.length;
  }

  const centralSize = centralParts.reduce((sum, p) => sum + p.length, 0);
  const eocd = new Uint8Array(22);
  const ev = new DataView(eocd.buffer);
  ev.setUint32(0, 0x06054b50, true);
  ev.setUint16(8, entries.length, true);
  ev.setUint16(10, entries.length, true);
  ev.setUint32(12, centralSize, true);
  ev.setUint32(16, offset, true);

  const out = new Uint8Array(offset + centralSize + eocd.length);
  let cursor = 0;
  for (const part of localParts) {
    out.set(part, cursor);
    cursor += part.length;
  }
  for (const part of centralParts) {
    out.set(part, cursor);
    cursor += part.length;
  }
  out.set(eocd, cursor);
  return out;
}

/** Triggers a browser download of the workspace as `<projectName>.zip`. */
export function exportProjectZip(projectName: string, files: Files): void {
  const bytes = encodeProjectZip(projectName, files);
  const safeName = projectName.replace(/[^a-zA-Z0-9._-]+/g, "-").replace(/^-+|-+$/g, "") || "pact-project";
  const blob = new Blob([bytes.buffer as ArrayBuffer], { type: "application/zip" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${safeName}.zip`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function shouldIgnorePath(path: string): boolean {
  const parts = path.split("/").filter(Boolean);
  if (parts.length === 0) return true;
  if (parts.some((p) => IGNORED_SEGMENTS.has(p) || p === "__MACOSX" || p === ".DS_Store")) return true;
  return false;
}

function looksBinary(bytes: Uint8Array): boolean {
  const sample = Math.min(bytes.length, 512);
  for (let i = 0; i < sample; i++) {
    if (bytes[i] === 0) return true;
  }
  return false;
}

async function inflateRaw(compressed: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream === "undefined") {
    throw new Error("This browser does not support deflate decompression for ZIP files.");
  }
  const stream = new DecompressionStream("deflate-raw");
  const writer = stream.writable.getWriter();
  await writer.write(compressed as BufferSource);
  await writer.close();
  const buf = await new Response(stream.readable).arrayBuffer();
  return new Uint8Array(buf);
}

function stripCommonRoot(files: Files): Files {
  const paths = Object.keys(files);
  if (paths.length === 0) return files;
  const firstSlash = paths[0]!.indexOf("/");
  if (firstSlash === -1) return files;
  const prefix = paths[0]!.slice(0, firstSlash + 1);
  if (paths.every((p) => p.startsWith(prefix) && p.length > prefix.length)) {
    const stripped: Files = {};
    for (const [p, text] of Object.entries(files)) {
      stripped[p.slice(prefix.length)] = text;
    }
    return stripped;
  }
  return files;
}

/** Decodes a store or deflate-compressed PKZIP archive into a `Files` map. */
export async function importProjectZip(buffer: ArrayBuffer): Promise<Files> {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const decoder = new TextDecoder("utf-8", { fatal: false });

  // Locate End of Central Directory (EOCD)
  let eocdOffset = -1;
  const minOffset = Math.max(0, bytes.length - 65557);
  for (let i = bytes.length - 22; i >= minOffset; i--) {
    if (view.getUint32(i, true) === 0x06054b50) {
      eocdOffset = i;
      break;
    }
  }
  if (eocdOffset < 0) {
    throw new Error("Invalid ZIP archive (missing end-of-central-directory record).");
  }

  const totalEntries = view.getUint16(eocdOffset + 10, true);
  const centralOffset = view.getUint32(eocdOffset + 16, true);
  const files: Files = {};
  let cursor = centralOffset;

  for (let i = 0; i < totalEntries; i++) {
    if (cursor + 46 > bytes.length || view.getUint32(cursor, true) !== 0x02014b50) {
      throw new Error("Corrupted ZIP central directory.");
    }
    const method = view.getUint16(cursor + 10, true);
    const compressedSize = view.getUint32(cursor + 20, true);
    const uncompressedSize = view.getUint32(cursor + 24, true);
    const nameLen = view.getUint16(cursor + 28, true);
    const extraLen = view.getUint16(cursor + 30, true);
    const commentLen = view.getUint16(cursor + 32, true);
    const localHeaderOffset = view.getUint32(cursor + 42, true);
    const rawName = decoder.decode(bytes.subarray(cursor + 46, cursor + 46 + nameLen));
    cursor += 46 + nameLen + extraLen + commentLen;

    if (rawName.endsWith("/")) continue;
    const cleanPath = rawName.replace(/^\/+/, "");
    if (shouldIgnorePath(cleanPath) || uncompressedSize > MAX_IMPORT_BYTES) continue;

    if (localHeaderOffset + 30 > bytes.length || view.getUint32(localHeaderOffset, true) !== 0x04034b50) {
      continue;
    }
    const localNameLen = view.getUint16(localHeaderOffset + 26, true);
    const localExtraLen = view.getUint16(localHeaderOffset + 28, true);
    const dataStart = localHeaderOffset + 30 + localNameLen + localExtraLen;
    const rawData = bytes.subarray(dataStart, dataStart + compressedSize);

    let contentBytes: Uint8Array;
    if (method === 0) {
      contentBytes = rawData;
    } else if (method === 8) {
      contentBytes = await inflateRaw(rawData);
    } else {
      continue;
    }
    if (looksBinary(contentBytes)) continue;
    files[cleanPath] = decoder.decode(contentBytes);
  }

  const normalized = stripCommonRoot(files);
  if (Object.keys(normalized).length === 0) {
    throw new Error("No importable text files were found in that ZIP archive.");
  }
  return normalized;
}

/** Reads uploaded local files or a folder (`webkitdirectory`) into a `Files` map. */
export async function importLocalFiles(list: FileList | readonly File[]): Promise<Files> {
  const arr = Array.from(list);
  const files: Files = {};
  for (const file of arr) {
    if (file.name.toLowerCase().endsWith(".zip") && arr.length === 1) {
      return importProjectZip(await file.arrayBuffer());
    }
    const rel = ((file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name).replace(
      /^\/+/,
      "",
    );
    if (shouldIgnorePath(rel) || file.size > MAX_IMPORT_BYTES) continue;
    const buf = new Uint8Array(await file.arrayBuffer());
    if (looksBinary(buf)) continue;
    files[rel] = new TextDecoder("utf-8", { fatal: false }).decode(buf);
  }
  const normalized = stripCommonRoot(files);
  if (Object.keys(normalized).length === 0) {
    throw new Error("No importable text files were selected.");
  }
  return normalized;
}

/** Converts a flat `Files` record into a nested `VirtualFsTree` for `virtualFs(...)`. */
export function filesToTree(files: Files): VirtualFsTree {
  const root: Record<string, unknown> = {};
  for (const [path, text] of Object.entries(files)) {
    const parts = path.split("/").filter(Boolean);
    if (parts.length === 0) continue;
    let node = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts[i]!;
      const existing = node[seg];
      if (typeof existing !== "object" || existing === null) {
        const child: Record<string, unknown> = {};
        node[seg] = child;
        node = child;
      } else {
        node = existing as Record<string, unknown>;
      }
    }
    node[parts[parts.length - 1]!] = text;
  }
  return root as VirtualFsTree;
}

// ---- IndexedDB Multi-Project Store ----

function openDb(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") return Promise.resolve(null);
  return new Promise((resolve) => {
    try {
      const req = indexedDB.open(DB_NAME, 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME, { keyPath: "id" });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}

export async function listSavedProjects(): Promise<SavedProject[]> {
  const db = await openDb();
  if (!db) return [];
  return new Promise((resolve) => {
    const tx = db.transaction(STORE_NAME, "readonly");
    const req = tx.objectStore(STORE_NAME).getAll();
    req.onsuccess = () => {
      const items = (req.result as SavedProject[]).slice().sort((a, b) => b.updatedAt - a.updatedAt);
      resolve(items);
    };
    req.onerror = () => resolve([]);
  });
}

export async function loadSavedProject(id: string): Promise<SavedProject | undefined> {
  const db = await openDb();
  if (!db) return undefined;
  return new Promise((resolve) => {
    const tx = db.transaction(STORE_NAME, "readonly");
    const req = tx.objectStore(STORE_NAME).get(id);
    req.onsuccess = () => resolve(req.result as SavedProject | undefined);
    req.onerror = () => resolve(undefined);
  });
}

export async function saveProject(project: SavedProject): Promise<void> {
  const db = await openDb();
  if (!db) return;
  return new Promise((resolve) => {
    const tx = db.transaction(STORE_NAME, "readwrite");
    tx.objectStore(STORE_NAME).put(project);
    tx.oncomplete = () => resolve();
    tx.onerror = () => resolve();
  });
}

export async function deleteSavedProject(id: string): Promise<void> {
  void clearChainState(id);
  const db = await openDb();
  if (!db) return;
  return new Promise((resolve) => {
    const tx = db.transaction(STORE_NAME, "readwrite");
    tx.objectStore(STORE_NAME).delete(id);
    tx.oncomplete = () => resolve();
    tx.onerror = () => resolve();
  });
}

export function getLastProjectId(): string | null {
  try {
    return localStorage.getItem(LAST_KEY);
  } catch {
    return null;
  }
}

export function setLastProjectId(id: string | null): void {
  try {
    if (id === null) localStorage.removeItem(LAST_KEY);
    else localStorage.setItem(LAST_KEY, id);
  } catch {
    // ignore
  }
}
