/**
 * VENDOR-BUNDLE-ONLY module: build.mjs puts it in the place of
 * `@excalidraw/mermaid-to-excalidraw`, for excalidraw (Mermaid text pasted on
 * a board, its Mermaid dialog) and for ./convert. The real one runs with
 * Mermaid, in Mermaid's own document.
 */

import type { parseMermaidToExcalidraw as parse } from '@excalidraw/mermaid-to-excalidraw'

import { loadMermaid } from '../lib/loaders'

export const parseMermaidToExcalidraw: typeof parse = async (...args) =>
  (await loadMermaid()).parseMermaidToExcalidraw(...args)
