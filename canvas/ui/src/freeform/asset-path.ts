/**
 * VENDOR-BUNDLE-ONLY module — imported FIRST by freeform-entry.ts, never from
 * any page.js code path.
 *
 * Excalidraw reads its fonts at runtime from `window.EXCALIDRAW_ASSET_PATH`.
 * They are files of this worker: build.mjs copies them out of the installed
 * excalidraw, the binary carries them (src/ui.rs) and the ADE hands them out
 * at `<base>/ui-files/canvas/…`. A font that is missing there is the
 * system's: drawing, saving and exporting keep working.
 *
 * The import-order placement matters: ES module bodies run depth-first in
 * import order, so this assignment lands before the excalidraw module body
 * evaluates — the path is set however early the library chooses to read it.
 *
 * `EXCALIDRAW_ASSET_PATH` is a page-global shared by every excalidraw copy on
 * the page; this assignment is unconditional so OUR bundle's hashes win at our
 * load time.
 */

/** Where the worker's copy of excalidraw's files is, from the ADE's base (build.mjs). */
declare const EXCALIDRAW_FILES: string

declare global {
  interface Window {
    EXCALIDRAW_ASSET_PATH?: string | string[]
  }
}

window.EXCALIDRAW_ASSET_PATH = new URL(EXCALIDRAW_FILES, new URL('.', document.baseURI)).href

export {}
