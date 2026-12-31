// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  chooseThemes,
  chosenTheme,
  colorKinds,
  keepCopies,
  keyOfTheme,
  offerColors,
  themeOfKey,
} from './colors'
import { findTheme, themesFor } from './library'
import { readWorkerColors } from './read-worker-colors'

const dusk = {
  id: 'dusk',
  title: 'Dusk',
  look: { dark: { colors: { background: '#101820', primary: '#d4af37' } } },
}
const read = (offer: object) =>
  readWorkerColors(offer as typeof dusk, 'looks', 'looks/page.js')

afterEach(() => {
  chooseThemes({ light: 'iii', dark: 'iii' })
  keepCopies()
  localStorage.clear()
})

describe('the choice', () => {
  it("names iii's own, one made here and a worker's apart", () => {
    for (const [id, key] of [
      ['iii', 'ade:iii'],
      ['grove', 'ade:grove'],
      ['2077-night', 'saved:2077-night'],
      ['looks/dusk', 'looks/dusk'],
    ]) {
      expect(keyOfTheme(id)).toBe(key)
      expect(themeOfKey(key)).toBe(id)
    }
  })

  it('goes to the engine for each mode, and comes from it', async () => {
    const save = vi.fn(async () => {})
    colorKinds.dark.storeWith(save)
    chooseThemes({ dark: 'ocean' })
    expect(save).toHaveBeenCalledWith('ade:ocean')
    await vi.waitFor(() => {
      colorKinds.dark.receive('saved:deep-sea')
      expect(chosenTheme('dark')).toBe('deep-sea')
    })
    expect(chosenTheme('light')).toBe('iii')
    colorKinds.dark.storeWith(undefined)
  })

  it("takes a worker's colors chosen elsewhere without a question", () => {
    const { theme, ...offer } = read(dusk)
    const off = offerColors(theme, offer)
    colorKinds.dark.receive('looks/dusk')
    expect(colorKinds.dark.view()).toMatchObject({
      asked: 'looks/dusk',
      wanted: 'looks/dusk',
    })
    expect(colorKinds.dark.view().question).toBeUndefined()
    off()
  })
})

describe('what a worker offers', () => {
  it('stands among the themes of the modes it has colors for', () => {
    const { theme, ...offer } = read(dusk)
    const off = offerColors(theme, offer)
    const names = (mode: 'light' | 'dark') =>
      themesFor(mode, []).map(({ name }) => name)
    expect(names('dark')).toContain('Dusk')
    expect(names('light')).not.toContain('Dusk')
    expect(findTheme('looks/dusk')?.dark?.colors.primary).toMatch(/^oklch\(/)
    off()
    expect(names('dark')).not.toContain('Dusk')
  })

  it('is refused at the call when it is anything but plain colors', () => {
    for (const wrong of [
      { ...dusk, id: 'Dusk' },
      { ...dusk, title: ' ' },
      { ...dusk, css: 'body { display: none }' },
      { ...dusk, look: {} },
      { ...dusk, look: { dark: { colors: {} } } },
      { ...dusk, look: { dark: { colors: { nonsense: '#000' } } } },
      { ...dusk, look: { dark: { colors: { background: 'url(//x.y)' } } } },
      { ...dusk, look: { dark: { colors: { background: 'var(--x)' } } } },
      { ...dusk, look: { dark: { colors: { background: 'gold' } } } },
      { ...dusk, look: { dark: { colors: ['#000'] } } },
      { ...dusk, look: { dark: dusk.look.dark, code: {} } },
      {
        ...dusk,
        look: {
          dark: {
            colors: Object.defineProperty({}, 'background', {
              get: () => '#000',
              enumerable: true,
            }),
          },
        },
      },
    ]) {
      expect(() => read(wrong), JSON.stringify(wrong)).toThrow('looks.offer')
    }
  })

  it('stays while its worker is away, until something else is chosen', () => {
    const { theme, ...offer } = read(dusk)
    const off = offerColors(theme, offer)
    chooseThemes({ dark: 'looks/dusk' })
    keepCopies()
    off()
    keepCopies()
    expect(chosenTheme('dark')).toBe('looks/dusk')
    expect(findTheme('looks/dusk')).toEqual(theme)
    chooseThemes({ dark: 'grove' })
    keepCopies()
    expect(findTheme('looks/dusk')).toBeUndefined()
    expect(localStorage.getItem('iii-worker-colors')).toBeNull()
  })

  it('takes nothing but colors out of the copy', () => {
    chooseThemes({ dark: 'looks/dusk' })
    localStorage.setItem(
      'iii-worker-colors',
      JSON.stringify({
        'looks/dusk': {
          id: 'looks/dusk',
          name: 'Dusk',
          dark: { colors: { background: 'url(//x.y)', primary: '#d4af37' } },
        },
      }),
    )
    expect(Object.keys(findTheme('looks/dusk')?.dark?.colors ?? {})).toEqual([
      'primary',
    ])
  })
})
