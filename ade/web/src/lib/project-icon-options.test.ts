import { describe, expect, it } from 'vitest'
import {
  filterProjectIconNames,
  firstEmoji,
  iconLabel,
  PROJECT_EMOJIS,
  PROJECT_ICON_CATEGORIES,
  projectSymbol,
} from './project-icon-options'

describe('symbols', () => {
  it('offers only drawings this console has, each once', () => {
    const names = PROJECT_ICON_CATEGORIES.flatMap((category) => category.icons)
    expect(names.filter((name) => !projectSymbol(name))).toEqual([])
    expect(new Set(names.map(projectSymbol)).size).toBe(names.length)
    // Under the name the search finds it by, so it is marked in both.
    expect(
      names.filter((name) => !filterProjectIconNames(name).includes(name)),
    ).toEqual([])
  })

  it('takes only names the harness takes', () => {
    for (const name of filterProjectIconNames(''))
      expect(name).toMatch(/^[a-z0-9-]{1,40}$/)
  })

  it('finds by a part of the name, the exact one first', () => {
    expect(filterProjectIconNames(' Git ')).toContain('git-branch')
    expect(filterProjectIconNames('git branch')[0]).toBe('git-branch')
    expect(filterProjectIconNames('no such symbol')).toEqual([])
  })

  it('has none for a name it doesn’t offer', () => {
    expect(projectSymbol('a-newer-one')).toBeUndefined()
    expect(projectSymbol('constructor')).toBeUndefined()
  })

  it('reads as words', () => {
    expect(iconLabel('git-branch')).toBe('Git Branch')
  })
})

describe('firstEmoji', () => {
  it('takes one whole emoji', () => {
    for (const { emoji } of PROJECT_EMOJIS)
      expect(firstEmoji(emoji)).toBe(emoji)
    expect(firstEmoji(' 👩‍💻🦆 ')).toBe('👩‍💻')
    expect(firstEmoji('🇨🇭')).toBe('🇨🇭')
    expect(firstEmoji('1️⃣')).toBe('1️⃣')
  })

  it('refuses the rest', () => {
    for (const value of ['', ' ', 'duck', '1'])
      expect(firstEmoji(value)).toBeNull()
  })
})
