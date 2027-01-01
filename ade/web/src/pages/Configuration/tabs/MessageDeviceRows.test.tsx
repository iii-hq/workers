// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { loadDeviceName, thisDevice } from '@/lib/sent-from'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({
  patches: [] as unknown[],
  refuse: false,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: { patch?: Record<string, unknown> }) => {
      if (fn !== 'harness::chat-settings::set') throw new Error('no engine')
      if (engine.refuse) throw new Error('read only')
      engine.patches.push(payload?.patch)
      return { settings: { descriptions: {}, ...payload?.patch } }
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { MessageDeviceRows } from './MessageDeviceRows'

let root: Root | null = null

async function flush() {
  await act(async () => {
    for (let i = 0; i < 10; i++) await Promise.resolve()
  })
}

async function render(settings: Record<string, unknown>) {
  setChatCapabilitiesForTests({ chatSettings: true })
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    ...settings,
  })
  const host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => root?.render(<MessageDeviceRows />))
  await flush()
}

const toggle = () => document.querySelector<HTMLElement>('[role="switch"]')
const field = () => document.querySelector('input:not([type="checkbox"])')

afterEach(() => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
  localStorage.clear()
  resetChatSettingsForTests()
  engine.patches = []
  engine.refuse = false
})

it('is not there on a harness that tells its agents nothing', async () => {
  await render({})
  expect(toggle()).toBeNull()
})

it('names this device for the next message', async () => {
  await render({ tell_device: true })
  expect(document.body.textContent).toContain('Give it a name')
  const input = field() as HTMLInputElement
  act(() => {
    input.focus()
    input.value = ' Studio Mac '
    input.blur()
  })
  expect(loadDeviceName()).toBe('Studio Mac')
  expect(thisDevice().device?.name).toBe('Studio Mac')
  expect(document.body.textContent).toContain('Agents read: Studio Mac')
  expect(document.body.textContent).not.toContain('Give it a name')
})

it('switches it off for every device, and says when that was not saved', async () => {
  await render({ tell_device: true })
  engine.refuse = true
  act(() => toggle()?.click())
  await flush()
  expect(document.body.textContent).toContain('Not saved: read only')
  expect(toggle()?.getAttribute('aria-checked')).toBe('true')
  engine.refuse = false
  act(() => toggle()?.click())
  await flush()
  expect(engine.patches).toEqual([{ tell_device: false }])
  expect(field()).toBeNull()
})
