// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { readThemePreference } from '@/hooks/use-theme'
import { APPEARANCE_KEY, readAppearance } from '@/lib/appearance-prefs'
import type { ChoiceValue } from '@/lib/kept-choice'
import { changedByAgents } from '@/lib/personal/by-agent'
import { settingsInUse } from '@/lib/personal/personal-setting'
import { PersonalNotices } from './PersonalNotices'

// What the engine has of the agents' changes.
const engine = vi.hoisted(() => ({ record: null as unknown }))
vi.mock('@/lib/part-entries', async (original) => ({
  ...(await original<typeof import('@/lib/part-entries')>()),
  loadChoice: async () => engine.record,
  storeChoice: async (_: string, value: unknown) => {
    engine.record = value
  },
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [{ id: 'chat-1', title: 'Too bright' }],
  }),
}))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const save = vi.fn(async (_: ChoiceValue | null) => undefined)
const settings = settingsInUse()
for (const setting of settings) setting.storeWith(save)
/** The engine's answer about one of them. */
const answers = (entry: string, value: unknown) =>
  settings.find((setting) => setting.entry === entry)?.receive(value)

let root: Root
let host: HTMLElement
beforeEach(() => {
  save.mockClear()
  localStorage.clear()
  // As a browser had them before they followed the person.
  localStorage.setItem(APPEARANCE_KEY, '{"menuOpacity":60}')
  localStorage.setItem('iii-theme', 'dark')
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<PersonalNotices />))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})
const press = (label: string) =>
  act(async () =>
    [...host.querySelectorAll('button')]
      .find((button) =>
        [button.textContent, button.getAttribute('aria-label')].includes(label),
      )
      ?.click(),
  )
const note = () => host.querySelector('section')?.textContent ?? ''

it('asks about one setting in one sentence', async () => {
  expect(note()).toBe('')
  act(() => answers('console-menu-opacity', 80))
  expect(note()).toContain(
    'Menu opacity: this browser had 60 %, your other device has 80 %. Use 60 % everywhere?',
  )
  await press('Use everywhere')
  expect(note()).toBe('')
  expect(save.mock.calls).toEqual([[60]])
})

it('asks about several in one note, and No leaves them as they are', async () => {
  act(() => {
    answers('console-menu-opacity', 80)
    answers('console-interface-theme', 'light')
  })
  expect(host.querySelectorAll('section')).toHaveLength(1)
  expect(note()).toContain('Interface theme: Dark, now Light')
  await press('No')
  expect(note()).toBe('')
  expect(readAppearance().menuOpacity).toBe(80)
  expect(readThemePreference()).toBe('light')
  expect(save).not.toHaveBeenCalled()
})

const changedTo = (record: unknown) =>
  act(() => {
    engine.record = record
    changedByAgents.receive(record)
  })
const THEME = 'console-interface-theme'
const OPACITY = 'console-menu-opacity'

it('says what an agent changed, in which chat, and Undo goes back', async () => {
  // This browser was on the engine before.
  localStorage.clear()
  act(() => {
    answers(THEME, 'light')
    answers(OPACITY, null)
  })
  // The record comes first: nothing to say before the change itself.
  changedTo([
    { id: THEME, was: 'light', now: 'dark', session_id: 'chat-1' },
    { id: OPACITY, was: null, now: 60, session_id: 'chat-2' },
  ])
  expect(note()).toBe('')
  act(() => {
    answers(THEME, 'dark')
    answers(OPACITY, 60)
  })
  expect(note()).toContain('Interface theme: Dark')
  expect(note()).toContain('in Too bright')
  expect(note()).toContain('Menu opacity: 60 %')

  save.mockClear()
  await press('Undo Interface theme')
  expect(readThemePreference()).toBe('light')
  expect(note()).not.toContain('Interface theme')
  expect(engine.record).toMatchObject([{ id: OPACITY }])

  await press('Keep')
  expect(note()).toBe('')
  expect(readAppearance().menuOpacity).toBe(60)
  expect(engine.record).toEqual([])
  expect(save.mock.calls).toEqual([['light']])
})

it('is silent about what the person has changed since, or nobody can read', () => {
  localStorage.clear()
  act(() => answers(THEME, 'light'))
  for (const record of [
    [{ id: THEME, was: 'light', now: 'dark' }],
    [{ id: THEME, was: 'loud', now: 'light' }],
    [{ id: 'console-style', was: null, now: 'light' }],
    [null, 7],
    { id: THEME },
  ]) {
    changedTo(record)
    expect(note(), JSON.stringify(record)).toBe('')
  }
})
