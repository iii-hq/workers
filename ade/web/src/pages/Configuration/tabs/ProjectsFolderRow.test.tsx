// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'

const engine = vi.hoisted(() => ({
  set: vi.fn<(patch: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: { patch?: unknown }) => {
      if (fn === 'harness::chat-settings::set')
        return engine.set(payload?.patch)
      throw new Error('no engine in tests')
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { ProjectsFolderRow } from './ProjectsFolderRow'

let root: Root
let host: HTMLDivElement
const seed = (more: object = {}) =>
  act(async () =>
    seedChatSettingsForTests({ descriptions: { agent_writes: true }, ...more }),
  )
const field = () => host.querySelector('input')
const type = (text: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field(), text)
    field()?.dispatchEvent(new Event('input', { bubbles: true }))
  })
const enter = () =>
  act(async () => {
    field()?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    )
  })

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({ chatSettings: true })
  engine.set.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(<ProjectsFolderRow />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetChatSettingsForTests()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

it('shows nothing on a harness without the setting', async () => {
  await seed()
  expect(host.textContent).toBe('')
})

it('is empty for the home folder, and saves another one with Enter', async () => {
  await seed({ projects_folder: null })
  expect(field()?.value).toBe('')
  expect(field()?.placeholder).toBe('~')
  engine.set.mockResolvedValue({ settings: { projects_folder: '~/code' } })
  await type(' ~/code ')
  await enter()
  expect(engine.set).toHaveBeenCalledWith({ projects_folder: '~/code' })
  expect(field()?.value).toBe('~/code')
  // Nothing new to save.
  await enter()
  expect(engine.set).toHaveBeenCalledTimes(1)
})

it('goes back to the home folder when it is emptied', async () => {
  await seed({ projects_folder: '~/code' })
  engine.set.mockResolvedValue({ settings: { projects_folder: null } })
  await type('')
  await enter()
  expect(engine.set).toHaveBeenCalledWith({ projects_folder: null })
})

it('says why, and keeps what was typed', async () => {
  await seed({ projects_folder: '~/code' })
  engine.set.mockRejectedValue(new Error('Choose a folder by its whole path.'))
  await type('code')
  await enter()
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(
    'Not saved: Choose a folder by its whole path.',
  )
  expect(field()?.value).toBe('code')
})
