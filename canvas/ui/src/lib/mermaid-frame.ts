/**
 * Mermaid in a hidden document of its own, whose policy lets nothing but the
 * worker's own Mermaid bundle and `data:` through. A worker's page can't
 * import from the ADE, so this is a small copy of
 * ade/web/src/lib/mermaid-frame.ts: change both.
 *
 * Only here: no DNS lookups ahead of a click. Firefox does one for a link in
 * an HTML label, which a diagram can turn on here and not in the ADE.
 */

import type { parseMermaidToExcalidraw } from '@excalidraw/mermaid-to-excalidraw'
import type mermaid from 'mermaid'

/** The named surface of the mermaid vendor bundle (see ../../mermaid-entry.ts). */
export interface MermaidBundle {
  mermaid: typeof mermaid
  parseMermaidToExcalidraw: typeof parseMermaidToExcalidraw
}

const policy = (nonce: string) =>
  `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data:; font-src data:`

/** Open the document and hand over the bundle at `url`, as it runs in there.
    What it draws and measures with is that document, not the page. */
export function openMermaidFrame(url: string): Promise<MermaidBundle> {
  const nonce = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('')
  const script = document.createElement('script')
  script.type = 'module'
  script.setAttribute('nonce', nonce)
  script.textContent = `import * as bundle from ${JSON.stringify(url)}; window.bundle = bundle`
  const frame = document.createElement('iframe')
  frame.srcdoc = `<!doctype html><meta http-equiv="x-dns-prefetch-control" content="off"><meta http-equiv="Content-Security-Policy" content="${policy(nonce)}">${script.outerHTML}`
  frame.setAttribute('data-iii-ui', 'canvas')
  frame.setAttribute('aria-hidden', 'true')
  frame.tabIndex = -1
  frame.className = 'cv-mermaid-frame'
  return new Promise((resolve, reject) => {
    frame.onload = () => {
      const inside = frame.contentWindow as (Window & { bundle?: MermaidBundle }) | null
      if (inside?.bundle) {
        resolve(inside.bundle)
        return
      }
      frame.remove()
      reject(new Error('Mermaid did not load.'))
    }
    document.body.append(frame)
  })
}
