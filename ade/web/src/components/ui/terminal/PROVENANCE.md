# Provenance of the vendored terminal engine

The shared terminal runs the Ghostty VT engine, as T3 Code does. These bytes are
pinned so that anyone can rebuild the same ones and compare.

## libghostty-vt (the WASM)

- Upstream: the Ghostty project, C ABI crate `libghostty-vt`.
- Pinned revision: `573c4a21e02311ae87844af26b6a7a179f82858e`.
- Toolchain: Zig 0.17.0.
- Built by T3's `apps/web/scripts/build-libghostty-wasm.sh` from `native/libghostty-vt`
  (the pin and the build recipe live there, upstream).
- Vendored files and their SHA-256:
  - `vendor/ghostty-vt.wasm` — `db55deece96c55d7f97ec52bdb929fda843ff15ff1ad42b29b662b67b67e611b`
  - `vendor/ghostty-write-pty.wasm` — `5e94c2a7dc393cab0b43be85db31a81bf2d4a3aeebb656cadf779db8447f565d`

To rebuild: check out the pinned revision, install Zig 0.17.0, run the build
script, and the two `.wasm` files must hash to the values above. If T3 or the
Ghostty project publishes a built artifact, compare against these.

## The adapter

`src/` is T3 Code's `packages/terminal-ghostty/src` at commit
`65724f4a03df1a436826866855f44e2f082834e8` (https://github.com/pingdotgg/t3code),
with the tests from `apps/web/src/terminal/ghostty` and
`apps/web/src/terminal-links.test.ts`. To bring in later changes, merge them file
by file with that commit as the base (`git merge-file`), and write the new commit
here. What differs:

- `runtime.ts` and `surface.ts` take the function that loads the WebAssembly as an
  option (`loadAsset`); T3 imports it by URL. The font comes from `../vendor`.
- `zoom.ts`, beside `src/`, is the zoom detection from T3's app
  (`apps/web/src/terminal/ghostty/host.ts`), which its surface asks its host for.
- `src/shared/` holds what the adapter needs from T3's `@t3tools/shared`.
- `surface.ts` doesn't read the clipboard on the paste shortcut.
- `surface.ts` has `pressKey` and `commitComposition`, for the keys beside a phone's keyboard (`TouchKeys.tsx`).
- `surface.ts` marks what a resting finger is on (`beginTouchMark`), and more as it moves; T3's only
  scrolls and taps. It tells of the mark as the finger lifts (`onTouchMark`), for `TouchCopy.tsx`, and
  the next tap only takes it away. In `extendSelectionTo` a link it began with stays marked whole.
- `surface.ts` has an `onScroll` option, called when the viewport moves by its own
  scrolling, so that a page can show "jump to latest" without polling.
- `surface.ts` shrinks a full-screen program's screen only once the size has settled.
- `surface.ts` starts a terminal that has no size yet at 80 by 24.
- `renderer.ts` clips a row's text once, not each run of one style.
- A few comments differ, and the test of the paste shortcut is shorter.
- ES2023's `toReversed` is written out, and ES2024's `Promise.withResolvers` in the
  tests. T3's tests that need its app or a real browser are skipped or marked `todo`.

## The font

`vendor/SymbolsNerdFontMono-Regular.woff2` — Symbols Nerd Font, MIT, see
`vendor/SymbolsNerdFont-LICENSE`.
