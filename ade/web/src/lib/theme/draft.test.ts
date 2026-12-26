// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import {
  editDraft,
  finished,
  newDraft,
  undone,
  withColor,
  withName,
  withSide,
} from './draft'
import { addedThemes, deleteTheme, findTheme, saveTheme } from './library'

afterEach(() => {
  for (const { id } of addedThemes()) deleteTheme(id)
  localStorage.clear()
})

describe('making a theme', () => {
  it("starts as the chosen theme, or as iii's page and button", () => {
    expect(newDraft(undefined, 'dark').theme).toMatchObject({
      name: 'My theme',
      dark: { colors: { background: 'oklch(0.145 0 0)' } },
    })
    expect(newDraft(undefined, 'dark').theme.light).toBeUndefined()
    const grove = findTheme('grove')
    expect(newDraft(grove, 'dark').theme).toEqual({
      ...grove,
      id: 'my-theme',
      name: 'My theme',
    })
    saveTheme({ ...newDraft(grove, 'dark').theme })
    expect(newDraft(grove, 'dark').theme.name).toBe('My theme 2')
  })

  it('can be kept as it starts, in both modes', () => {
    const { theme } = withSide(newDraft(undefined, 'dark'), 'light', 0)
    expect(saveTheme(theme)).toBeNull()
    expect(findTheme(theme.id)).toEqual(theme)
  })

  it('takes a drag in the picker as one step back', () => {
    let draft = newDraft(undefined, 'dark')
    const start = draft.theme
    for (let n = 0; n < 50; n += 1) {
      const color = `#0000${(n + 16).toString(16)}`
      draft = withColor(draft, 'dark', ['primary'], color, 1000 + n * 20)
    }
    draft = withColor(draft, 'dark', ['card'], '#222222', 2100)
    expect(draft.past).toHaveLength(2)
    draft = undone(undone(draft))
    expect(draft.theme).toBe(start)
    expect(undone(draft)).toBe(draft)
  })

  it('lets a colour be worked out again, and takes no nonsense', () => {
    const draft = newDraft(undefined, 'dark')
    const red = withColor(draft, 'dark', ['card'], '#ff0000', 0)
    expect(red.theme.dark?.colors.card).toMatch(/^oklch/)
    const back = withColor(red, 'dark', ['card'], null, 5000)
    expect(back.theme.dark?.colors).not.toHaveProperty('card')
    expect(withColor(red, 'dark', ['card'], 'url(x)', 5000)).toBe(red)
  })

  it('gets its other mode when asked', () => {
    const draft = withSide(newDraft(undefined, 'dark'), 'light', 0)
    expect(draft.theme.light?.colors.background).toBe('oklch(1 0 0)')
    expect(withSide(draft, 'light', 9000)).toBe(draft)
  })
})

describe('saving it', () => {
  it('keeps to one short name, and sees when it is taken or missing', () => {
    const draft = newDraft(undefined, 'dark')
    expect(finished(withName(draft, '  Night\n Sky ', 0))).toMatchObject({
      theme: { id: 'night-sky', name: 'Night Sky' },
    })
    expect(finished(withName(draft, '   ', 0))).toEqual({ wrong: 'no name' })
    saveTheme({ ...draft.theme, id: 'nord', name: 'Nord' })
    expect(finished(withName(draft, 'NORD', 0))).toEqual({
      wrong: 'taken',
      by: 'Nord',
    })
    // Neither one of iii's own names.
    for (const name of ['Grove', 'iii']) {
      expect(finished(withName(draft, name, 0)), name).toMatchObject({
        wrong: 'taken',
      })
    }
  })

  it('may keep its own name', () => {
    const { theme } = newDraft(undefined, 'dark')
    saveTheme(theme)
    expect(finished(editDraft(theme))).toEqual({ theme })
  })

  it('never ends up without a colour', () => {
    const only = {
      id: 'one',
      name: 'One',
      dark: { colors: { primary: 'oklch(0.6 0.1 250)' } },
    }
    const draft = withColor(editDraft(only), 'dark', ['primary'], null, 0)
    expect(draft.theme.dark?.colors).toEqual({ background: 'oklch(0.145 0 0)' })
  })
})
