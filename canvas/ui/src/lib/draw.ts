/**
 * A finished Mermaid diagram as a picture. The page shows it in an `<img>`,
 * so nothing in it is part of the page.
 *
 * It draws itself in, stroke by stroke with the text fading up after, by
 * animations written into the SVG: they end at the diagram's own look, so a
 * dotted edge gets its own dashes back. Shared by the page preview and the
 * chat cards.
 */

const MAX_ANIMATED_PATHS = 400
const STROKE_MS = 420
const STAGGER_MS = 14
const MAX_DELAY_MS = 900

const KEYFRAMES =
  '@keyframes cv-stroke{from{stroke-dasharray:var(--cv-length);stroke-dashoffset:var(--cv-length)}' +
  'to{stroke-dasharray:var(--cv-length);stroke-dashoffset:0}}@keyframes cv-fade{from{opacity:0}}'

/** Mermaid's output as a standalone SVG with a size of its own. */
export function displaySvg(output: string): string {
  // Read as HTML, which Mermaid's labels may be; written back as XML.
  const svg = new DOMParser().parseFromString(output, 'text/html').querySelector('svg')
  const box = (svg?.getAttribute('viewBox') ?? '')
    .trim()
    .split(/[\s,]+/)
    .map(Number)
  if (!svg || box.length !== 4 || !(box[2] > 0 && box[3] > 0)) {
    throw new Error('the diagram has no measurable size')
  }
  svg.setAttribute('width', String(box[2]))
  svg.setAttribute('height', String(box[3]))
  svg.style.removeProperty('max-width')
  if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    drawIn(svg)
  }
  return new XMLSerializer().serializeToString(svg)
}

function drawIn(svg: SVGSVGElement): void {
  const paths = svg.querySelectorAll('path')
  for (const [i, path] of [...paths].slice(0, MAX_ANIMATED_PATHS).entries()) {
    // An edge the diagram itself animates keeps its own animation.
    if (/edge-animation/.test(path.getAttribute('class') ?? '')) continue
    let length = 0
    try {
      length = path.getTotalLength()
    } catch {
      continue
    }
    if (!Number.isFinite(length) || length <= 0) continue
    const delay = Math.min(i * STAGGER_MS, MAX_DELAY_MS)
    path.style.setProperty('--cv-length', String(length))
    path.style.animation = `cv-stroke ${STROKE_MS}ms ease ${delay}ms backwards`
  }
  const labels = svg.querySelectorAll<SVGElement>('text, foreignObject, image')
  for (const [i, label] of labels.entries()) {
    const delay = Math.min(160 + i * 10, MAX_DELAY_MS)
    label.style.animation = `cv-fade 260ms ease ${delay}ms backwards`
  }
  const style = svg.ownerDocument.createElementNS(svg.namespaceURI, 'style')
  style.textContent = KEYFRAMES
  svg.append(style)
}

/** The address an `<img>` shows a standalone SVG from. */
export function svgUrl(svg: string): string {
  return `data:image/svg+xml,${encodeURIComponent(svg)}`
}
