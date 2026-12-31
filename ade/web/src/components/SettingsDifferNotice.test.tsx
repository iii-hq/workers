// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { readThemePreference } from '@/hooks/use-theme'
import { APPEARANCE_KEY, readAppearance } from '@/lib/appearance-prefs'
import type { ChoiceValue } from '@/lib/kept-choice'
import { settingsInUse } from '@/lib/personal/personal-setting'
import { SettingsDifferNotice } from './SettingsDifferNotice'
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
  act(() => root.render(<SettingsDifferNotice />))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})
const press = (label: string) =>
  act(async () =>
    [...host.querySelectorAll('button')]
      .find((button) => button.textContent === label)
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
