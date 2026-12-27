import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const { instance } = await WebAssembly.instantiate(
  await readFile(new URL("add.wasm", import.meta.url)),
);
assert.equal((instance.exports.add as Function)(2, 3), 5);
