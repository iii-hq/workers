// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { tokenNames } from '@iii-dev/console-ui/token-names'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  FORCED_COLORS_QUERY,
  writeAppearance,
} from '../appearance-prefs'
import { colorKinds } from '../theme/colors'
import {
  followStyleEverywhere,
  partsOnTheirOwn,
  repaintStyle,
  styleKind,
} from './style-kind'
import { BUILT_IN_STYLES, OWN_STYLE } from './styles'
import { STYLE_VALUES, styleTokens } from './values'

const root = document.documentElement
const token = (name: string) => root.style.getPropertyValue(name)

beforeEach(() => localStorage.clear())
afterEach(() => {
  vi.unstubAllGlobals()
  writeAppearance(DEFAULT_APPEARANCE)
  for (const kind of [styleKind, colorKinds.light, colorKinds.dark])
    kind.choose(null)
  repaintStyle()
})

describe('the values of a style', () => {
  it('each set a public token that the stylesheet has', () => {
    const css = readFileSync(join(process.cwd(), 'src/index.css'), 'utf8')
    for (const { token } of Object.values(STYLE_VALUES)) {
      expect(tokenNames).toContain(token)
      expect(css).toContain(`  ${token}:`)
    }
  })

  it('are all there in every built-in style, and iii has none', () => {
    for (const { key, values = {} } of BUILT_IN_STYLES) {
      expect(styleTokens(values, { faint: true }).size).toBe(
        Object.keys(values).length,
      )
      if (key === OWN_STYLE) expect(values).toEqual({})
    }
  })

  it.each([
    ['card-edge', 'red'],
    ['card-edge', '#fff'],
    ['card-edge', 'var(--border)'],
    ['card-edge', 'border 101%'],
    ['card-edge', 'border; background: url(//x)'],
    ['row-ink', 'transparent'],
    ['row-ink', 'foreground 69%'],
    ['row-ink', 'background'],
    ['selected-ink', 'border'],
    ['row-lg', '0rem'],
    ['row-lg', '40px'],
    ['row-lg', 'calc(1rem)'],
    ['row-lg', '2rem 2rem'],
    ['selected-weight', '900'],
    ['selected-tick', 'visible'],
    ['selected-bar', '9px'],
  ] as const)('leave %s: %s out', (name, value) => {
    expect(styleTokens({ [name]: value }, { faint: true }).size).toBe(0)
  })

  it('name a colour of the theme, in full or in part', () => {
    const tokens = styleTokens(
      { selected: 'foreground 8%', 'row-line': 'border' },
      { faint: true },
    )
    expect([...tokens]).toEqual([
      ['--color-row-line', 'var(--border)'],
      [
        '--color-selected',
        'color-mix(in oklab, var(--foreground) 8%, transparent)',
      ],
    ])
  })
})

describe('the chosen style', () => {
  it('is on the page, and leaves nothing there when it goes', () => {
    styleKind.choose('ade:calm')
    repaintStyle()
    expect(token('--color-card-edge')).toBe('transparent')
    expect(token('--spacing-row-lg')).toBe('2rem')
    styleKind.choose('ade:t3-code')
    repaintStyle()
    expect(token('--color-card-edge')).toBe('')
    expect(token('--spacing-row-lg')).toBe('1.75rem')
    styleKind.choose(OWN_STYLE)
    repaintStyle()
    for (const { token: name } of Object.values(STYLE_VALUES))
      expect(token(name)).toBe('')
  })

  it('takes no edge and no mark from whoever asks for more contrast', () => {
    styleKind.choose('ade:calm')
    writeAppearance({ contrast: 'more' })
    repaintStyle()
    expect(token('--color-card-edge')).toBe('')
    expect(token('--selected-tick')).toBe('')
    expect(token('--selected-weight')).toBe('600')
    expect(token('--spacing-row-lg')).toBe('2rem')
    writeAppearance({ contrast: 'standard' })
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query === FORCED_COLORS_QUERY,
    }))
    repaintStyle()
    expect(token('--color-selected')).toBe('')
  })

  it('leaves a part alone that the person chose for, until they say so', () => {
    const style = {
      key: 'ade:woods',
      title: 'Woods',
      description: '',
      colors: { light: 'ade:grove', dark: 'ade:grove' },
    }
    const off = styleKind.offer({ ...style, style })
    colorKinds.dark.choose('ade:ember')
    styleKind.choose(style.key)
    expect(colorKinds.light.view().wanted).toBe('ade:grove')
    expect(colorKinds.dark.view().wanted).toBe('ade:ember')
    expect(partsOnTheirOwn().map(({ name }) => name)).toEqual(['dark theme'])
    followStyleEverywhere()
    expect(colorKinds.dark.view().wanted).toBe('ade:grove')
    expect(partsOnTheirOwn()).toEqual([])
    styleKind.choose(OWN_STYLE)
    expect(colorKinds.dark.view().wanted).toBe('ade:iii')
    off()
  })
})
