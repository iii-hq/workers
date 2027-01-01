// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import {
  addedThemes,
  deleteHere,
  saveHere,
  takeOver,
} from '@/lib/theme/library'
import { ThemeRows } from './ThemeRows'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  host = document.createElement('ul')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<ThemeRows />))
})

afterEach(() => {
  act(() => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
    for (const { id } of addedThemes()) deleteHere(id)
  })
  host.remove()
  localStorage.clear()
})

const group = (name: string) =>
  host.querySelector<HTMLElement>(`[role="radiogroup"][aria-label="${name}"]`)
const chosen = (name: string) =>
  group(name)?.querySelector('[aria-checked="true"]')?.textContent

it("starts with iii's own look in both", () => {
  expect([chosen('Light theme'), chosen('Dark theme')]).toEqual(['iii', 'iii'])
})

it('chooses for one mode and leaves the other', () => {
  const cards = [...(group('Dark theme')?.querySelectorAll('button') ?? [])]
  act(() => cards.find((card) => card.textContent === 'Ember')?.click())
  expect(readAppearance()).toMatchObject({
    lightTheme: 'iii',
    darkTheme: 'ember',
  })
  expect(chosen('Dark theme')).toBe('Ember')
})

it('moves with the arrow keys, round at the ends, and keeps the focus', () => {
  const press = (key: string) =>
    act(() => {
      document.activeElement?.dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true }),
      )
    })
  act(() =>
    group('Light theme')?.querySelector<HTMLElement>('[tabindex="0"]')?.focus(),
  )
  press('ArrowRight')
  expect(chosen('Light theme')).toBe('Grove')
  press('ArrowLeft')
  press('ArrowLeft')
  expect(chosen('Light theme')).toBe('Iris')
  expect(document.activeElement?.textContent).toBe('Iris')
})

it("shows iii's own look for a theme that is gone", () => {
  act(() => void writeAppearance({ darkTheme: 'deleted-one' }))
  expect(chosen('Dark theme')).toBe('iii')
})

it("shows an agent's look as what is painted, and a choice ends it", async () => {
  const theme = {
    id: 'agent-1',
    name: 'Forest',
    dark: { colors: { background: 'oklch(0.2 0 0)' } },
    by_agent: true as const,
    offered: true as const,
  }
  act(() => {
    saveHere(theme)
    writeAppearance({ darkTheme: 'ocean', agentLook: { id: theme.id, theme } })
  })
  expect(chosen('Dark theme')).toBe('Forestby an agent')
  expect(chosen('Light theme')).toBe('iii')
  expect(host.textContent).toContain('Look by an agent')
  await act(async () =>
    [...(group('Dark theme')?.querySelectorAll('button') ?? [])]
      .find((card) => card.textContent?.startsWith('Forest'))
      ?.click(),
  )
  // Used by the person: no agent changes it any more.
  expect(readAppearance()).toMatchObject({
    darkTheme: 'agent-1',
    agentLook: null,
  })
  expect(addedThemes()).toEqual([{ ...theme, offered: undefined }])
  expect(host.textContent).not.toContain('Look by an agent')

  // Deleted elsewhere while it is on the screen: none of the others is chosen.
  act(() => {
    deleteHere(theme.id)
    writeAppearance({ agentLook: { id: theme.id, theme } })
  })
  expect(chosen('Dark theme')).toBeUndefined()
})

it("doesn't choose an agent's theme that couldn't be made the person's", async () => {
  // The themes are the server's, and it hasn't answered yet.
  act(() =>
    takeOver([
      {
        id: 'agent-1',
        name: 'Forest',
        dark: { colors: { background: 'oklch(0.2 0 0)' } },
        by_agent: true,
        offered: true,
      },
    ]),
  )
  await act(async () =>
    [...(group('Dark theme')?.querySelectorAll('button') ?? [])]
      .at(-1)
      ?.click(),
  )
  expect(readAppearance().darkTheme).toBe('iii')
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'It wasn’t chosen.',
  )
  // The arrow keys go past it all the same.
  const right = () =>
    act(async () => {
      document.activeElement?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
      )
    })
  act(() =>
    [...(group('Dark theme')?.querySelectorAll('button') ?? [])]
      .find((card) => card.textContent === 'Iris')
      ?.focus(),
  )
  await right()
  expect(document.activeElement?.textContent).toContain('Forest')
  await right()
  expect(document.activeElement?.textContent).toBe('iii')
})
