// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { APPEARANCE_KEY } from '../appearance-prefs'
import { SHARED_STORAGE_KEYS } from '../engine-storage'
import {
  addedThemes,
  asCopy,
  deleteHere,
  findTheme,
  freeId,
  MOST_THEMES,
  saveHere,
  THEMES_KEY,
  themeNamed,
  themesFor,
} from './library'
import { themeIdFrom, themeName } from './theme-name'
import { isThemeId, type Theme } from './themes'

const theme = (id: string, name = id): Theme => ({
  id,
  name,
  dark: { colors: { background: 'oklch(0.2 0 0)' } },
})

afterEach(() => {
  vi.restoreAllMocks()
  for (const { id } of addedThemes()) deleteHere(id)
  localStorage.clear()
})

describe('the themes somebody added', () => {
  it('stand beside the built-in ones, for the modes they have', () => {
    expect(saveHere(theme('nord'))).toBeNull()
    expect(findTheme('nord')?.name).toBe('nord')
    const ids = (mode: 'light' | 'dark') =>
      themesFor(mode, addedThemes()).map(({ id }) => id)
    expect(ids('dark')).toContain('nord')
    expect(ids('light')).not.toContain('nord')
    deleteHere('nord')
    expect(findTheme('nord')).toBeUndefined()
  })

  it('are replaced in their place, or kept under the next free name', () => {
    saveHere(theme('nord'))
    saveHere(theme('sky'))
    saveHere(theme('nord', 'Nord'))
    expect(addedThemes().map(({ name }) => name)).toEqual(['Nord', 'sky'])
    // A new name, the same theme: another "Nord" gets a place of its own.
    saveHere(theme('nord', 'North'))
    expect(addedThemes().map(({ name }) => name)).toEqual(['North', 'sky'])
    expect(themeNamed('nord')).toBeUndefined()
    expect(themeNamed('NORTH')?.id).toBe('nord')
    expect(freeId('Nord')).toBe('nord--2')
    expect(isThemeId(freeId('Nord'))).toBe(true)
  })

  it('are copied under a name that is free and stays its own', () => {
    for (const name of ['Nord', '夜', 'A'.repeat(48), 'Dark+', 'Grove']) {
      const first = { ...theme('x', name), id: themeIdFrom(name) }
      const copy = asCopy(first)
      expect([...copy.name].length).toBeLessThanOrEqual(48)
      expect(copy.name).toMatch(/ 2$/)
      // What makes the id out of the name anywhere else comes to the same.
      expect(copy.id).toBe(themeIdFrom(themeName(copy.name, '')))
      saveHere(copy)
      expect(asCopy(first).name).toMatch(/ 3$/)
    }
  })

  it('come out of the storage only as an import could have put them there', () => {
    const good = theme('good')
    localStorage.setItem(
      THEMES_KEY,
      JSON.stringify({
        themes: [
          7,
          { ...good, id: 'Bad Id' },
          theme('grove', 'takes a built-in one’s place'),
          theme('iii', 'as well'),
          theme('turned', 'a\u202Eb'),
          { id: 'empty', name: 'x', dark: { colors: { background: 'red' } } },
          {
            ...good,
            css: 'x',
            dark: { colors: { ...good.dark?.colors, x: 'y' } },
          },
          good,
        ],
      }),
    )
    expect(addedThemes()).toEqual([theme('turned', 'a b'), good])
    localStorage.setItem(THEMES_KEY, 'nonsense')
    expect(addedThemes()).toEqual([])
  })

  it('are kept, or everything stays as it was', () => {
    saveHere(theme('nord', 'Nord'))
    const before = addedThemes()
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(() => {
        throw new Error('full')
      })
    expect(saveHere(theme('sky'))).toBe('no room')
    expect(saveHere(theme('nord', 'NORD'))).toBe('no room')
    expect(addedThemes()).toEqual(before)
    full.mockRestore()
    // One the storage would give back as nothing is no theme to keep.
    const empty = { id: 'empty', name: 'Empty', dark: { colors: {} } }
    expect(saveHere(empty)).toBe('no room')
    expect(addedThemes()).toEqual(before)
  })

  it('end at a number, and can be renamed there', () => {
    for (let n = 0; n < MOST_THEMES; n += 1) saveHere(theme(`t${n}`))
    expect(saveHere(theme('one-more'))).toBe('too many')
    expect(findTheme('one-more')).toBeUndefined()
    expect(saveHere(theme('t5', 'renamed'))).toBeNull()
    expect(addedThemes()[5].name).toBe('renamed')
  })

  it("are each engine's own, while the choice is the device's", () => {
    expect(SHARED_STORAGE_KEYS).not.toContain(THEMES_KEY)
    expect(SHARED_STORAGE_KEYS).toContain(APPEARANCE_KEY)
  })
})
