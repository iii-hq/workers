import type { Theme } from '@/hooks/use-theme'

const MAX_CACHED_DIAGRAMS = 64
/** Drawn, by source. The colours are written in on the way out, so a theme
 * switch draws nothing again that is still in here. */
const drawings = new Map<string, string>()
const pending = new Map<string, Promise<string>>()
let nextDiagramId = 0

async function draw(source: string): Promise<string> {
  // The parser goes through a long gap once per character in it, and it runs
  // on the page's own thread: 49,000 empty lines held the page for seconds.
  if (/\s{1000}/.test(source)) throw new Error('Too much empty space.')
  // Loaded with the first diagram; each diagram type brings its own files.
  const { renderAsync } = await import('pele/lazy')
  const { svg } = await renderAsync(source, {
    responsive: false,
    padding: 16,
    fontFamily: 'sans-serif',
    idPrefix: `ade-diagram-${++nextDiagramId}`,
    links: false,
    images: false,
    limit: 50_000,
    maxEdges: 500,
  })
  return svg
}

const COLORS = {
  bg: '--color-bg',
  fg: '--color-ink',
  muted: '--color-ink-faint',
  line: '--color-ink-faint',
  surface: '--color-surface',
  'surface-alt': '--color-surface-active',
  // An outline says what a shape is (a diamond decides), so it is as strong
  // as a line: `--border` and the ghost ink are too faint for that.
  border: '--color-ink-faint',
  accent: '--color-accent-ink',
  critical: '--color-alert',
}

/** An SVG shown as an image can't read the page's variables: write their
 * values into its root. */
function paint(svg: string, theme: Theme): string {
  const tokens = getComputedStyle(document.documentElement)
  // A picture opened on its own gets a dark page behind it too.
  let style = `color-scheme:${theme};`
  for (const [name, token] of Object.entries(COLORS)) {
    const value = tokens.getPropertyValue(token).trim()
    if (value) style += `--pele-${name}:${value};`
  }
  // The root's `style` is the first one in the text.
  return svg.replace(' style="', () => ` style="${style}`)
}

export function cachedMermaidSvg(
  source: string,
  theme: Theme,
): string | undefined {
  const drawing = drawings.get(source)
  return drawing === undefined ? undefined : paint(drawing, theme)
}

export async function renderMermaid(
  source: string,
  theme: Theme,
): Promise<string> {
  const cached = cachedMermaidSvg(source, theme)
  if (cached !== undefined) return cached
  let drawing = pending.get(source)
  if (!drawing) {
    drawing = draw(source).finally(() => pending.delete(source))
    pending.set(source, drawing)
  }
  const svg = await drawing
  drawings.set(source, svg)
  if (drawings.size > MAX_CACHED_DIAGRAMS) {
    const [oldest] = drawings.keys()
    drawings.delete(oldest)
  }
  return paint(svg, theme)
}
