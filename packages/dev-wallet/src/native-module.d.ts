// What `#native` resolves to: lazy wasm loader so main-thread imports never
// instantiate Argon2id wasm outside the dedicated worker.
export declare function loadNative(): Promise<typeof import("./native.js")>;
