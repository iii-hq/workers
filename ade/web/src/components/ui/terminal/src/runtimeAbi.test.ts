import { readFile } from "node:fs/promises";
import { describe, expect, it } from "vitest";

type WasmFunction = (...args: number[]) => number;

describe("vendored libghostty-vt WebAssembly", () => {
  it("stays pinned to the canonical revision and size budget", async () => {
    const wasm = Uint8Array.from(
      await readFile(new URL("../vendor/ghostty-vt.wasm", import.meta.url)),
    );
    const provenance = await readFile(new URL("../PROVENANCE.md", import.meta.url), "utf8");
    const pinnedVersion = /Pinned revision: `([0-9a-f]{40})`/.exec(provenance)?.[1];
    expect(wasm.byteLength).toBeLessThan(800_000);

    const result = await WebAssembly.instantiate(wasm.buffer, {
      env: { log: () => {} },
    });
    const instance = result instanceof WebAssembly.Instance ? result : result.instance;
    const memory = instance.exports.memory as WebAssembly.Memory;
    const call = (name: string, ...args: number[]) =>
      (instance.exports[name] as WasmFunction)(...args);
    const out = call("ghostty_wasm_alloc", 8);
    expect(call("ghostty_build_info", 10, out)).toBe(0);
    const view = new DataView(memory.buffer, out, 8);
    const embeddedRevision = new TextDecoder().decode(
      new Uint8Array(memory.buffer, view.getUint32(0, true), view.getUint32(4, true)),
    );
    call("ghostty_wasm_free", out, 8);
    expect(embeddedRevision).toBe(pinnedVersion);
  });
});
