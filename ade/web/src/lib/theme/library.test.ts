// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { SHARED_STORAGE_KEYS } from '../engine-storage'
import {
  addedThemes,
  asCopy,
  deleteTheme,
  findTheme,
  MOST_THEMES,
  saveTheme,
  THEMES_KEY,
  themesFor,
} from './library'
import { themeIdFrom, themeName } from './theme-name'
import type { Theme } from './themes'

const theme = (id: string, name = id): Theme => ({
  id,
  name,
  dark: { colors: { background: 'oklch(0.2 0 0)' } },
})

afterEach(() => {
  vi.restoreAllMocks()
  for (const { id } of addedThemes()) deleteTheme(id)
  localStorage.clear()
})

describe('the themes somebody added', () => {
  it('stand beside the built-in ones, for the modes they have', () => {
    expect(saveTheme(theme('nord'))).toBeNull()
    expect(findTheme('nord')?.name).toBe('nord')
    const ids = (mode: 'light' | 'dark') =>
      themesFor(mode, addedThemes()).map(({ id }) => id)
    expect(ids('dark')).toContain('nord')
    expect(ids('light')).not.toContain('nord')
    deleteTheme('nord')
    expect(findTheme('nord')).toBeUndefined()
  })

  it('are replaced in their place, or kept under the next free name', () => {
    saveTheme(theme('nord'))
    saveTheme(theme('sky'))
    saveTheme(theme('nord', 'Nord'))
    expect(addedThemes().map(({ name }) => name)).toEqual(['Nord', 'sky'])
    // A new name, the same place.
    saveTheme(theme('north', 'North'), 'nord')
    expect(addedThemes().map(({ name }) => name)).toEqual(['North', 'sky'])
  })

  it('are copied under a name that is free and stays its own', () => {
    for (const name of ['Nord', '夜', 'A'.repeat(48), 'Dark+', 'Grove']) {
      const first = { ...theme('x', name), id: themeIdFrom(name) }
      const copy = asCopy(first)
      expect([...copy.name].length).toBeLessThanOrEqual(48)
      expect(copy.name).toMatch(/ 2$/)
      // What makes the id out of the name anywhere else comes to the same.
      expect(copy.id).toBe(themeIdFrom(themeName(copy.name, '')))
      saveTheme(copy)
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
    saveTheme(theme('nord', 'Nord'))
    const before = addedThemes()
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(() => {
        throw new Error('full')
      })
    expect(saveTheme(theme('sky'))).toBe('no room')
    expect(saveTheme(theme('nord', 'NORD'))).toBe('no room')
    expect(addedThemes()).toEqual(before)
    full.mockRestore()
    // One the storage would give back as nothing is no theme to keep.
    const empty = { id: 'empty', name: 'Empty', dark: { colors: {} } }
    expect(saveTheme(empty)).toBe('no room')
    expect(addedThemes()).toEqual(before)
  })

  it('end at a number, and can be renamed there', () => {
    for (let n = 0; n < MOST_THEMES; n += 1) saveTheme(theme(`t${n}`))
    expect(saveTheme(theme('one-more'))).toBe('too many')
    expect(findTheme('one-more')).toBeUndefined()
    expect(saveTheme(theme('renamed'), 't5')).toBeNull()
    expect(addedThemes()[5].id).toBe('renamed')
  })

  it('are the same on every engine, like the choice', () => {
    expect(SHARED_STORAGE_KEYS).toContain(THEMES_KEY)
  })
})
