import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  apartWithoutRedGreen,
  CANONICAL_COLOR,
  type Color,
  contrast,
  distance,
  flatten,
  formatColor,
  mix,
  parseColor,
} from './color'
import { guardPalette } from './guard'
import {
  type Contrast,
  type Mode,
  OWN_LOOK_COLORS,
  type Palette,
  ROLES,
  type Role,
} from './palette'
import { BUILT_IN_THEMES } from './themes'

const css = readFileSync('src/index.css', 'utf8').replace(
  /\/\*[\s\S]*?\*\//g,
  '',
)

/** iii's own palette, out of the stylesheet the console really uses. */
function ownPalette(selector: string): Partial<Palette> {
  const start = css.indexOf(`${selector} {`)
  const body = css.slice(css.indexOf('{', start) + 1, css.indexOf('}', start))
  const found: Partial<Palette> = {}
  for (const role of ROLES) {
    const value = new RegExp(`--${role}:\\s*([^;]+);`).exec(body)?.[1]
    if (value) {
      found[role] = value
        .replace(/\s+/g, ' ')
        .replace(/\( | \)/g, (space) => space.trim())
    }
  }
  return found
}

const light = ownPalette(':root') as Palette
const OWN = {
  light,
  dark: { ...light, ...ownPalette('[data-theme="dark"]') },
}

const color = (value: string): Color => {
  const parsed = parseColor(value)
  if (!parsed) throw new Error(`not a colour: ${value}`)
  return parsed
}

const GROUNDS = ['background', 'card', 'popover'] as const

/**
 * What the console draws, whatever the theme asked for: words on every kind
 * of card and row, on washes and under the pointer (button.tsx, badge.tsx,
 * nav-row.ts and the state steps of index.css).
 */
function expectReadable(palette: Palette, mode: Mode, setting: Contrast) {
  const at = (role: Role) => color(palette[role])
  const reads = (what: string, over: Role, under: Color, least: number) => {
    // A colour is written with four digits, so a hair may be missing.
    const ratio = contrast(at(over), under)
    if (ratio < least - 0.06) {
      expect.fail(
        `${what}: ${over} ${palette[over]} has ${ratio.toFixed(2)} of ${least} (${mode}, ${setting})\n${JSON.stringify(palette)}`,
      )
    }
  }
  const text = setting === 'more' ? 7 : 4.5
  const steps = mode === 'dark' ? [0.06, 0.11] : [0.03, 0.06]
  const surfaces: [string, Color][] = [
    ...(
      [
        ...GROUNDS,
        'sidebar',
        'muted',
        'accent',
        'secondary',
        'sidebar-accent',
      ] as const
    ).map((role): [string, Color] => [role, at(role)]),
    ...steps.map((step): [string, Color] => [
      `a row at ${step}`,
      mix(at('accent'), at('foreground'), step),
    ]),
  ]
  for (const [name, surface] of surfaces) {
    for (const over of [
      'foreground',
      'card-foreground',
      'popover-foreground',
      'secondary-foreground',
      'accent-foreground',
      'sidebar-foreground',
      'sidebar-accent-foreground',
      'muted-foreground',
    ] as const) {
      reads(name, over, surface, text)
    }
  }
  // The small grey text: a time, a count, a placeholder.
  for (const [name, surface] of surfaces) {
    reads(`small text on ${name}`, 'ink-ghost', surface, 4.5)
  }
  reads('approve', 'primary-foreground', at('primary'), text)
  reads('a red fill', 'destructive-foreground', at('destructive'), 4.5)
  for (const ground of GROUNDS) {
    const below = at(ground)
    const wash = (role: Role, alpha: number) =>
      flatten({ ...at(role), alpha: at(role).alpha * alpha }, below)
    reads(`approve on ${ground}`, 'primary', below, 3)
    reads('approve, hovered', 'primary-foreground', wash('primary', 0.85), 4.5)
    for (const alpha of [0.3, 0.5]) {
      reads(`deny on ${ground}`, 'foreground', wash('input', alpha), 4.5)
    }
    // Under the pointer and on a badge it is what iii's own red has.
    const [rest, hovered, badge] =
      mode === 'dark' ? [0.15, 0.25, 0.2] : [0.1, 0.15, 0.1]
    reads('a red button', 'destructive-ink', wash('destructive', rest), 4.5)
    reads('hovered', 'destructive-ink', wash('destructive', hovered), 3.9)
    // 4 where there is room; on the lightest dark cards red stays red first.
    reads('a red badge', 'destructive', wash('destructive', badge), 3.5)
    reads(`on ${ground}`, 'warning', below, 4.5)
    reads(`on ${ground}`, 'success', below, setting === 'more' ? 4.5 : 3)
    reads(`on ${ground}`, 'accent-ink', below, text)
    reads('an accent chip', 'accent-ink', wash('primary', 0.1), text)
    reads('a placeholder', 'ink-ghost', wash('input', 0.3), 4.5)
    reads(`on ${ground}`, 'skill', below, 3)
    reads(`on ${ground}`, 'ring', below, 3)
  }

  for (const role of ['destructive', 'warning'] as const) {
    reads('on the sidebar', role, at('sidebar'), 4.5)
  }
  const [failed, warning, fine] = (
    ['destructive', 'warning', 'success'] as const
  ).map(at)
  const said = JSON.stringify(palette)
  for (const [name, { h, C }, from, to] of [
    ['failed', failed, 4, 41],
    ['warning', warning, 54, 101],
    ['fine', fine, 129, 171],
  ] as const) {
    if (h < from || h > to || C < 0.06) {
      expect.fail(`${name} has lost its colour (${mode}, ${setting}): ${said}`)
    }
  }
  expect(apartWithoutRedGreen(failed, fine), said).toBeGreaterThan(0.09)
  expect(apartWithoutRedGreen(failed, warning), said).toBeGreaterThan(0.04)
  expect(apartWithoutRedGreen(warning, fine), said).toBeGreaterThan(0.04)
  // "Approve" is no failure and no warning.
  for (const alarm of [failed, warning]) {
    expect(distance(at('primary'), alarm), said).toBeGreaterThan(0.08)
    expect(apartWithoutRedGreen(at('primary'), alarm), said).toBeGreaterThan(
      0.04,
    )
  }
  for (const role of ROLES) expect(palette[role]).toMatch(CANONICAL_COLOR)
}

const SETTINGS = ['softer', 'standard', 'more'] satisfies Contrast[]

function expectReadableAlways(mode: Mode, given: Partial<Palette>) {
  for (const setting of SETTINGS) {
    expectReadable(guardPalette(mode, given, setting).palette, mode, setting)
  }
}

describe('reading a colour', () => {
  it('reads what theme files hold and writes it one way', () => {
    const red = formatColor(color('#ff0000'))
    for (const same of [
      '#F00',
      '#ff0000ff',
      'rgb(255, 0, 0)',
      'rgb(100% 0% 0%)',
      'hsl(0 100% 50%)',
      red,
    ]) {
      expect(formatColor(color(same)), same).toBe(red)
    }
    expect(formatColor(color('oklch(62% 0.1 280deg / 50%)'))).toBe(
      'oklch(0.62 0.1 280 / 0.5)',
    )
  })

  it('refuses everything else', () => {
    for (const bad of [
      '',
      'red',
      '#12345',
      'rgb(1 2)',
      'oklch(NaN 0 0)',
      'oklch(none 0 0)',
      'var(--x)',
      'url(http://a.test)',
      'oklch(0.5 0 0); color: red',
      `#${'f'.repeat(9999)}`,
      7,
      null,
    ]) {
      expect(parseColor(bad), String(bad).slice(0, 30)).toBeNull()
    }
  })

  it('shows a see-through colour as it looks on what lies below', () => {
    const { L, C } = flatten(color('#00000080'), color('#fff'))
    expect(L).toBeCloseTo(color('#7f7f7f').L, 2)
    expect(C).toBeCloseTo(0, 3)
  })
})

it('More contrast tells failed from fine without red and green', () => {
  for (const mode of [':not([data-theme="dark"])', '[data-theme="dark"]']) {
    const more = ownPalette(`:root[data-contrast="more"]${mode}`)
    const fine = color(String(more.success))
    for (const danger of [more.destructive, more['destructive-ink']]) {
      const apart = apartWithoutRedGreen(color(String(danger)), fine)
      expect(apart, `${danger} beside ${more.success}`).toBeGreaterThan(0.1)
    }
  }
})

describe.each(['light', 'dark'] as const)('a %s theme', (mode) => {
  it('makes a full, readable palette from two colours', () => {
    for (const [background, primary] of [
      ['#1a1b26', '#7aa2f7'],
      ['#fdf6e3', '#268bd2'],
      ['#002b36', '#b58900'],
      ['#ffffff', '#ffff00'],
      ['#000000', '#000000'],
      ['#808080', '#808080'],
      ['#0000ff', '#ff0000'],
    ]) {
      expectReadableAlways(mode, { background, primary })
    }
  })

  it('reads when every colour is the same', () => {
    for (const one of ['#000', '#fff', '#777', '#f00', '#00f', '#00ff0001']) {
      expectReadableAlways(
        mode,
        Object.fromEntries(ROLES.map((role) => [role, one])),
      )
    }
  })

  it('reads where a surface or a field breaks out', () => {
    for (const given of [
      { background: '#000000', foreground: '#8a8a8a', card: '#4a4a4a' },
      { accent: '#4a4a4a', 'sidebar-accent-foreground': '#777777' },
      { background: '#1a1b26', input: '#ffffff' },
      { background: '#ffffff', success: '#003300' },
      { destructive: '#ffffff', warning: '#ffffff', success: '#ffffff' },
      { destructive: '#000000', warning: '#000000', success: '#000000' },
      {
        destructive: 'oklch(0.75 0.17 45)',
        warning: 'oklch(0.75 0.17 46)',
        success: 'oklch(0.75 0.17 111)',
      },
    ]) {
      expectReadableAlways(mode, given)
    }
  })

  it('reads whatever the colours are', () => {
    let seed = 7
    const next = () => {
      seed = (seed * 48271) % 2147483647
      return `#${(seed % 0x1000000).toString(16).padStart(6, '0')}`
    }
    for (let round = 0; round < 40; round += 1) {
      expectReadableAlways(
        mode,
        Object.fromEntries(ROLES.map((role) => [role, next()])),
      )
    }
    // Much to work out, on a machine that may have other things to do.
  }, 20_000)

  it('says which colours it had to change, and keeps their hue', () => {
    const [background, foreground] =
      mode === 'dark' ? ['#20242c', '#2b3a55'] : ['#fbfaf5', '#c5d3ee']
    const { palette, adjusted } = guardPalette(mode, { background, foreground })
    expect(adjusted).toEqual(['foreground'])
    // Hues go round: 359 and 1 are neighbours.
    const turn = color(palette.foreground).h - color(foreground).h
    expect(Math.cos((turn * Math.PI) / 180)).toBeGreaterThan(0.998)
  })
})

it("knows iii's own look", () => {
  for (const mode of ['light', 'dark'] as const) {
    expect(OWN[mode]).toMatchObject(OWN_LOOK_COLORS[mode])
  }
})

describe.each(BUILT_IN_THEMES)('the theme $name', (theme) => {
  it('keeps its small grey text at 4.5 to 1 or more', () => {
    for (const mode of ['light', 'dark'] as const) {
      const { palette } = guardPalette(mode, theme[mode]?.colors ?? {})
      for (const words of ['muted-foreground', 'ink-ghost'] as const) {
        const row = mix(
          color(palette.accent),
          color(palette.foreground),
          mode === 'dark' ? 0.11 : 0.06,
        )
        expect(contrast(color(palette[words]), row)).toBeGreaterThan(4.5)
        for (const ground of [...GROUNDS, 'sidebar', 'muted'] as const) {
          const ratio = contrast(color(palette[words]), color(palette[ground]))
          expect(ratio, `${words} on ${ground}, ${mode}`).toBeGreaterThan(4.5)
        }
      }
    }
  })

  it('has an accent nobody takes for an error or a warning', () => {
    for (const mode of ['light', 'dark'] as const) {
      const { palette } = guardPalette(mode, theme[mode]?.colors ?? {})
      const accent = color(palette.primary)
      for (const role of ['destructive', 'warning'] as const) {
        const alarm = color(palette[role])
        expect(distance(accent, alarm), `${role}, ${mode}`).toBeGreaterThan(0.1)
        expect(
          apartWithoutRedGreen(accent, alarm),
          `${role} without red and green, ${mode}`,
        ).toBeGreaterThan(0.055)
      }
    }
  })

  it('reads in light and dark at every contrast, as it was drawn', () => {
    for (const mode of ['light', 'dark'] as const) {
      const given = theme[mode]?.colors ?? {}
      expectReadableAlways(mode, given)
      const { palette } = guardPalette(mode, given)
      const own = (role: Role, ground: Role) =>
        contrast(
          color(palette[role]),
          flatten(
            { ...color(palette[role]), alpha: 0.12 },
            color(palette[ground]),
          ),
        )
      for (const ground of GROUNDS) {
        expect(own('warning', ground), 'an amber badge').toBeGreaterThan(4.3)
        expect(own('success', ground), 'a green badge').toBeGreaterThan(2.9)
      }
      const red = color(palette.destructive)
      const badge = { ...red, alpha: mode === 'dark' ? 0.2 : 0.1 }
      for (const ground of GROUNDS) {
        const wash = flatten(badge, color(palette[ground]))
        expect(contrast(red, wash)).toBeGreaterThanOrEqual(3.95)
      }
      // Only the button moves: for its hovered state, or away from a red.
      expect(['primary']).toEqual(
        expect.arrayContaining(guardPalette(mode, given).adjusted),
      )
    }
  })
})
