/**
 * Vendor bundle entry: ALL of mermaid, self-contained (no externals — mermaid
 * never touches React), built by build.mjs into dist/mermaid.js and served as
 * the `canvas/mermaid.js` `script` asset. The mermaid→excalidraw converter
 * rides along, as it drives the same Mermaid.
 *
 * The console eagerly import()s every `script` asset and calls its
 * default export as setup(host), so the default export here is a no-op setup;
 * the real payload is the named exports, reached lazily through
 * src/lib/loaders.ts (loadMermaid), which runs this file in a document of
 * its own.
 */

import mermaid from 'mermaid'

export { parseMermaidToExcalidraw } from '@excalidraw/mermaid-to-excalidraw'
export { mermaid }

export default function setup(): void {}
