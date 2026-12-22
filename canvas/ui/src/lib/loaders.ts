/**
 * Lazy loaders for the two vendor bundles (`canvas/mermaid.js`,
 * `canvas/freeform.js`).
 *
 * The ADE worker serves every injected asset at `GET <base>/ui/<path>` and its
 * own loader resolves that URL against `document.baseURI` (the console
 * supports arbitrary subpath mounting) — these loaders do the same. `host` is
 * accepted for future host-provided resolution, but the current Host contract
 * only carries `host.path` as a plain string naming the CALLING script's own
 * asset path (checked against packages/console-ui/index.d.ts), so sibling
 * assets are resolved by URL.
 *
 * Both loaders memoize the in-flight promise (a failed load clears it so the
 * next call retries), and loadFreeform injects the excalidraw stylesheet into
 * the document exactly once, marked with data-iii-ui="canvas" so it is
 * attributable in the DOM.
 */

import type { Host } from '@iii-dev/console-ui'

import { type MermaidBundle, openMermaidFrame } from './mermaid-frame'

export const MERMAID_ASSET_PATH = 'canvas/mermaid.js'
export const FREEFORM_ASSET_PATH = 'canvas/freeform.js'

/** The named surface of the freeform vendor bundle (see ../../freeform-entry.ts). */
export interface FreeformBundle {
  CaptureUpdateAction: typeof import('@excalidraw/excalidraw').CaptureUpdateAction
  Excalidraw: typeof import('@excalidraw/excalidraw').Excalidraw
  convertMermaidToScene: typeof import('../freeform/convert').convertMermaidToScene
  convertToExcalidrawElements: typeof import('@excalidraw/excalidraw').convertToExcalidrawElements
  exportToBlob: typeof import('@excalidraw/excalidraw').exportToBlob
  exportToSvg: typeof import('@excalidraw/excalidraw').exportToSvg
  normalizeLink: typeof import('@excalidraw/excalidraw').normalizeLink
  parseMermaidToExcalidraw: typeof import('@excalidraw/mermaid-to-excalidraw').parseMermaidToExcalidraw
  serializeAsJSON: typeof import('@excalidraw/excalidraw').serializeAsJSON
  excalidrawCss: string
}

/**
 * Shared mermaid look for every canvas surface — the page preview and the
 * chat cards must render a diagram identically. Hand-drawn sketch look
 * with a fixed seed (re-renders never wobble) over the colorful redux
 * theme pair, curves smoothed. Security stays strict; parse errors are
 * ours to surface, not mermaid's bomb SVG.
 */
function mermaidInitConfig(theme: 'light' | 'dark') {
  return {
    startOnLoad: false,
    securityLevel: 'strict',
    suppressErrorRendering: true,
    deterministicIds: true,
    look: 'handDrawn',
    handDrawnSeed: 7,
    theme: theme === 'dark' ? 'redux-dark-color' : 'redux-color',
    // htmlLabels would render labels as <foreignObject>, which blanks out
    // when the SVG is rasterized through an <img> (the PNG export path)
    // and breaks the SVG in most non-browser viewers. Pure SVG text
    // everywhere.
    htmlLabels: false,
    flowchart: { curve: 'basis', htmlLabels: false },
    class: { htmlLabels: false },
  } as Parameters<MermaidBundle['mermaid']['initialize']>[0]
}

/** Export backgrounds per theme — fixed values, not live tokens: exporting
    a dark png from a light console must not sample light-theme vars. */
export const EXPORT_BG = { light: '#ffffff', dark: '#101014' } as const

/** Mermaid in the canvas look. It drops what the last diagram set for itself
    first: a colour Mermaid can't read in there would stop every later one. */
export function initMermaid(
  mermaid: MermaidBundle['mermaid'],
  theme: 'light' | 'dark',
): void {
  mermaid.mermaidAPI.globalReset()
  mermaid.initialize(mermaidInitConfig(theme))
}

/**
 * Mermaid takes its theme through one global initialize. Every canvas
 * surface (page pane, chat cards) shares this guard so a theme flip
 * re-initializes exactly once, wherever the next render happens.
 */
let initializedMermaidTheme: 'light' | 'dark' | null = null

export function initMermaidOnce(
  mermaid: MermaidBundle['mermaid'],
  theme: 'light' | 'dark',
): void {
  if (initializedMermaidTheme === theme) return
  initMermaid(mermaid, theme)
  initializedMermaidTheme = theme
}

/** Call after initializing mermaid off-theme (the export path). */
export function invalidateMermaidInit(): void {
  initializedMermaidTheme = null
}

/** Resolve a sibling asset URL the way the console's own loader does. */
function assetUrl(path: string): string {
  return new URL(`ui/${path}`, new URL('.', document.baseURI)).href
}

let mermaidLoad: Promise<MermaidBundle> | null = null

/** Open the mermaid vendor bundle in its own document, once. */
export function loadMermaid(): Promise<MermaidBundle> {
  mermaidLoad ??= openMermaidFrame(assetUrl(MERMAID_ASSET_PATH)).catch(
    (err) => {
      mermaidLoad = null
      throw err
    },
  )
  return mermaidLoad
}

const FREEFORM_CSS_MARKER = 'data-canvas-freeform-css'

/**
 * Put the excalidraw stylesheet in the document, exactly once.
 *
 * WHY it rides JS injection instead of a `style` asset: injected
 * style assets must scope every rule under `[data-iii-ui="canvas"]`, and
 * excalidraw's vendor sheet cannot be rewritten that way — so it ships as a
 * text export of the vendor bundle and lands here, tagged
 * `data-iii-ui="canvas"` per the portal-tagging rule (any DOM a worker puts
 * outside its wrapper must carry its scope attribute for attribution).
 */
function injectFreeformCss(css: string): void {
  if (document.head.querySelector(`style[${FREEFORM_CSS_MARKER}]`)) return
  const style = document.createElement('style')
  style.setAttribute('data-iii-ui', 'canvas')
  style.setAttribute(FREEFORM_CSS_MARKER, '')
  style.textContent = css
  document.head.appendChild(style)
}

let freeformLoad: Promise<FreeformBundle> | null = null

/** Import the freeform (excalidraw) vendor bundle, once, injecting its CSS. */
export function loadFreeform(_host: Host): Promise<FreeformBundle> {
  freeformLoad ??= import(/* @vite-ignore */ assetUrl(FREEFORM_ASSET_PATH)).then(
    (mod) => {
      const bundle = mod as unknown as FreeformBundle
      injectFreeformCss(bundle.excalidrawCss)
      return bundle
    },
    (err) => {
      freeformLoad = null
      throw err
    },
  )
  return freeformLoad
}
