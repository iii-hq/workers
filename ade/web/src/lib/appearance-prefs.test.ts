// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  APPEARANCE_KEY,
  applyAppearance,
  DEFAULT_APPEARANCE,
  FORCED_COLORS_QUERY,
  LESS_TRANSPARENCY_QUERY,
  MORE_CONTRAST_QUERY,
  readAppearance,
  resetAppearance,
  startAppearance,
  writeAppearance,
} from './appearance-prefs'

const root = document.documentElement
/** What a stored text is read as, by a browser that knows nothing newer. */
function stored(raw: string) {
  localStorage.clear()
  localStorage.setItem(APPEARANCE_KEY, raw)
  return readAppearance()
}

/** What the device asks for, and who listens to each wish. */
const wishes = new Set<string>()
const listeners = new Map<string, () => void>()
function deviceAsks(query: string, on = true) {
  if (on) wishes.add(query)
  else wishes.delete(query)
  listeners.get(query)?.()
}

beforeEach(() => {
  wishes.clear()
  listeners.clear()
  vi.stubGlobal('matchMedia', (query: string) => ({
    get matches() {
      return wishes.has(query)
    },
    addEventListener: (_: string, listener: () => void) => {
      listeners.set(query, listener)
    },
    removeEventListener: () => {
      listeners.delete(query)
    },
  }))
})

afterEach(() => {
  vi.restoreAllMocks()
  // Also takes back a choice a full storage kept in memory.
  writeAppearance(DEFAULT_APPEARANCE)
  applyAppearance(DEFAULT_APPEARANCE)
  localStorage.clear()
  vi.unstubAllGlobals()
})

describe('what is stored', () => {
  it('falls back field by field', () => {
    expect(
      stored('{"chatWidth":"wide","contrast":"loud","panelMs":"9"}'),
    ).toEqual({ ...DEFAULT_APPEARANCE, chatWidth: 'wide' })
    for (const raw of ['', 'nonsense', 'null', '[]', '7']) {
      expect(stored(raw)).toEqual(DEFAULT_APPEARANCE)
    }
  })

  it('takes over what was chosen before it followed the person', () => {
    const before = { contrast: 'softer', panelMs: 0, menuOpacity: 60 }
    expect(stored(JSON.stringify(before))).toMatchObject(before)
    // What it can't be counts as not chosen.
    expect(
      stored('{"contrast":"loud","panelMs":9999,"menuOpacity":"60"}'),
    ).toEqual(DEFAULT_APPEARANCE)
  })

  it("resets to nothing chosen, not to today's default", () => {
    writeAppearance({ panelMs: 100, chatWidth: 'full' })
    const kept = () =>
      JSON.parse(
        localStorage.getItem('iii-setting:console-panel-animation') ?? '{}',
      ).choice
    expect(kept()).toBe(100)
    resetAppearance('panelMs')
    resetAppearance('chatWidth')
    expect(kept()).toBeNull()
    expect(readAppearance()).toEqual(DEFAULT_APPEARANCE)
  })

  it('is the same object until something in it changes', () => {
    const now = readAppearance()
    expect(readAppearance()).toBe(now)
    writeAppearance({ contrast: 'more' })
    expect(readAppearance()).not.toBe(now)
  })

  it('keeps a choice until the reload when storage is full', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    const stop = startAppearance()
    writeAppearance({ chatWidth: 'full' })
    expect(readAppearance().chatWidth).toBe('full')
    expect(root.dataset.chatWidth).toBe('full')
    stop()
  })
})

describe('what the page draws', () => {
  it('leaves nothing on the page for the defaults', () => {
    applyAppearance({
      ...DEFAULT_APPEARANCE,
      chatWidth: 'wide',
      contrast: 'more',
      panelMs: 0,
    })
    expect(root.dataset.chatWidth).toBe('wide')
    expect(root.dataset.contrast).toBe('more')
    expect(root.style.getPropertyValue('--panel-duration')).toBe('0ms')

    applyAppearance(DEFAULT_APPEARANCE)
    expect(root.hasAttribute('data-chat-width')).toBe(false)
    expect(root.hasAttribute('data-contrast')).toBe(false)
    expect(root.style.getPropertyValue('--panel-duration')).toBe('')
  })

  it('follows the device to more contrast, unless something is chosen', () => {
    const stop = startAppearance()
    expect(root.dataset.contrast).toBeUndefined()
    deviceAsks(MORE_CONTRAST_QUERY)
    expect(root.dataset.contrast).toBe('more')
    writeAppearance({ contrast: 'standard' })
    expect(root.dataset.contrast).toBeUndefined()
    stop()
  })

  it('lets the page shine through menus only where nobody minds', () => {
    const drawn = () => [
      root.hasAttribute('data-glass'),
      root.style.getPropertyValue('--glass-opacity'),
    ]
    const stop = startAppearance()
    expect(drawn()).toEqual([false, ''])
    writeAppearance({ menuOpacity: 60 })
    expect(drawn()).toEqual([true, '60%'])
    writeAppearance({ contrast: 'more' })
    expect(drawn()).toEqual([false, ''])
    writeAppearance({ contrast: 'standard' })
    expect(drawn()).toEqual([true, '60%'])
    // A picture behind the chat asks for more contrast, too.
    writeAppearance({ chatPicture: 'p1' })
    expect(drawn()).toEqual([false, ''])
    writeAppearance({ chatPicture: null })
    expect(drawn()).toEqual([true, '60%'])
    for (const query of [LESS_TRANSPARENCY_QUERY, FORCED_COLORS_QUERY]) {
      deviceAsks(query)
      expect(drawn(), query).toEqual([false, ''])
      deviceAsks(query, false)
      expect(drawn(), query).toEqual([true, '60%'])
    }
    vi.stubGlobal('CSS', { supports: () => false })
    writeAppearance({ menuOpacity: 50 })
    expect(drawn(), 'no blur').toEqual([false, ''])
    stop()
    expect(listeners.size).toBe(0)
  })

  it("follows another tab's change", () => {
    const stop = startAppearance()
    localStorage.setItem(APPEARANCE_KEY, '{"chatWidth":"full"}')
    window.dispatchEvent(new StorageEvent('storage', { key: APPEARANCE_KEY }))
    expect(root.dataset.chatWidth).toBe('full')
    stop()
  })
})

/* The colours of each contrast setting, read from the stylesheet itself. */

type Rgb = [number, number, number]

/** An `oklch()` value as linear sRGB; one with alpha is laid over `below`. */
function linearRgb(value: string, below?: Rgb): Rgb {
  const parts = value.match(
    /^oklch\(\s*([\d.]+) ([\d.]+) ([\d.]+)(?: \/ ([\d.]+)%)?\s*\)$/,
  )
  if (!parts) throw new Error(`not an oklch colour: ${value}`)
  const [L, C, h] = parts.slice(1, 4).map(Number)
  const a = C * Math.cos((h * Math.PI) / 180)
  const b = C * Math.sin((h * Math.PI) / 180)
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3
  const rgb = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ].map((channel) => Math.min(1, Math.max(0, channel))) as Rgb
  if (parts[4] === undefined || !below) return rgb
  const alpha = Number(parts[4]) / 100
  const encode = (x: number) =>
    x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055
  const decode = (x: number) =>
    x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4
  return rgb.map((channel, i) =>
    decode(alpha * encode(channel) + (1 - alpha) * encode(below[i])),
  ) as Rgb
}

const luminance = ([r, g, b]: Rgb) => 0.2126 * r + 0.7152 * g + 0.0722 * b

const css = readFileSync('src/index.css', 'utf8').replace(
  /\/\*[\s\S]*?\*\//g,
  '',
)

function block(selector: string): Record<string, string> {
  const start = css.indexOf(`${selector} {`)
  if (start < 0) throw new Error(`no rule for ${selector}`)
  const body = css.slice(css.indexOf('{', start) + 1, css.indexOf('}', start))
  return Object.fromEntries(
    [...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((match) => [
      match[1],
      match[2].replace(/\s+/g, ' ').replace('( ', '(').replace(' )', ')'),
    ]),
  )
}

const PALETTES = {
  light: block(':root'),
  dark: { ...block(':root'), ...block('[data-theme="dark"]') },
}

function contrastIn(
  palette: Record<string, string>,
  over: string,
  under: string,
): number {
  const ground = linearRgb(palette[under])
  const a = luminance(linearRgb(palette[over], ground))
  const b = luminance(ground)
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
}

function contrastOf(
  mode: 'light' | 'dark',
  setting: 'softer' | 'more',
  over: string,
  under: string,
): number {
  const selector =
    mode === 'dark'
      ? `:root[data-contrast="${setting}"][data-theme="dark"]`
      : `:root[data-contrast="${setting}"]:not([data-theme="dark"])`
  return contrastIn({ ...PALETTES[mode], ...block(selector) }, over, under)
}

const SURFACES = ['--background', '--card', '--popover', '--sidebar', '--muted']

describe.each(['light', 'dark'] as const)('contrast settings, %s', (mode) => {
  it('more: text reads at 7:1 on every surface', () => {
    for (const under of SURFACES) {
      for (const over of ['--foreground', '--muted-foreground']) {
        const ratio = contrastOf(mode, 'more', over, under)
        expect(ratio, `${over} on ${under}`).toBeGreaterThanOrEqual(7)
      }
    }
    for (const [over, under] of [
      ['--muted-foreground', '--secondary'],
      ['--primary-foreground', '--primary'],
      ['--sidebar-primary-foreground', '--sidebar-primary'],
    ]) {
      const ratio = contrastOf(mode, 'more', over, under)
      expect(ratio, `${over} on ${under}`).toBeGreaterThanOrEqual(7)
    }
  })

  it('more: status colours read as text on every surface', () => {
    for (const over of [
      '--success',
      '--warning',
      '--destructive',
      '--destructive-ink',
    ]) {
      for (const under of SURFACES) {
        const ratio = contrastOf(mode, 'more', over, under)
        expect(ratio, `${over} on ${under}`).toBeGreaterThanOrEqual(4.5)
      }
    }
  })

  it('more: failed and fine differ in lightness, not only in hue', () => {
    const ratio = contrastOf(mode, 'more', '--destructive', '--success')
    expect(ratio).toBeGreaterThanOrEqual(1.5)
  })

  it('more: fields, focus and the approve button stand clear of a card', () => {
    for (const over of ['--input', '--ring', '--primary']) {
      const ratio = contrastOf(mode, 'more', over, '--card')
      expect(ratio, over).toBeGreaterThanOrEqual(3)
    }
    expect(
      contrastOf(mode, 'more', '--secondary', '--card'),
    ).toBeGreaterThanOrEqual(1.4)
  })

  it('more: no button has words that read worse than before', () => {
    const before = (over: string, under: string) =>
      contrastIn(PALETTES[mode], over, under)
    for (const fill of ['--primary', '--destructive']) {
      const words = `${fill}-foreground`
      expect(contrastOf(mode, 'more', words, fill)).toBeGreaterThanOrEqual(
        before(words, fill),
      )
    }
    expect(
      contrastOf(mode, 'more', '--secondary-foreground', '--secondary'),
    ).toBeGreaterThanOrEqual(7)
  })

  it('softer: the main text steps back and still reads easily', () => {
    for (const under of SURFACES) {
      const ratio = contrastOf(mode, 'softer', '--foreground', under)
      expect(ratio, under).toBeGreaterThanOrEqual(9)
      expect(ratio, under).toBeLessThan(14)
    }
  })
})

it('less motion wins over the chosen speed', () => {
  // The choice sits on the element, so only `!important` can beat it.
  const reduced = css.slice(css.indexOf('(prefers-reduced-motion: reduce)'))
  expect(reduced.slice(0, reduced.indexOf('*,'))).toContain(
    '--panel-duration: 0ms !important',
  )
})
