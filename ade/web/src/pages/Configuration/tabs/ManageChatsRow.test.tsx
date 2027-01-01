// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { ManageChatsRow } from './ManageChatsRow'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({
  patches: [] as unknown[],
  answer: (_: Record<string, unknown>): unknown => ({}),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string, payload: { patch: Record<string, unknown> }) => {
      if (id !== 'harness::chat-settings::set') throw new Error('no engine')
      engine.patches.push(payload.patch)
      return engine.answer(payload.patch)
    },
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))

let root: Root
let host: HTMLElement

const settings = (on?: boolean) => ({
  descriptions: { agent_writes: true },
  ...(on === undefined ? {} : { agents_manage_chats: on }),
})
const toggle = () => host.querySelector<HTMLElement>('[role="switch"]')
const on = () => toggle()?.getAttribute('aria-checked')
const render = (value?: boolean) =>
  act(async () => {
    seedChatSettingsForTests(settings(value))
    root.render(<ManageChatsRow />)
  })
const click = () => act(async () => toggle()?.click())

beforeEach(() => {
  engine.patches = []
  engine.answer = (patch) => ({ settings: { ...settings(), ...patch } })
  setChatCapabilitiesForTests({ chatSettings: true })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  resetChatSettingsForTests()
})

it('is not there on a harness without the setting', async () => {
  await render()
  expect(host.textContent).toBe('')
})

it('is off until the person switches it on, and says what both mean', async () => {
  await render(false)
  expect(on()).toBe('false')
  expect(host.textContent).toContain(
    'Off, an agent sends to, stops and archives only its own chat and the sub-agents it started.',
  )
  expect(host.textContent).toContain(
    'Agents can read other chats either way, and messages between agents have rules of their own.',
  )
  await click()
  expect(engine.patches).toEqual([{ agents_manage_chats: true }])
  expect(on()).toBe('true')
  await click()
  expect(engine.patches[1]).toEqual({ agents_manage_chats: false })
  expect(on()).toBe('false')
})

it('shows what is stored, and why, when it was not saved', async () => {
  await render(false)
  engine.answer = () => {
    throw new Error('the engine is away')
  }
  await click()
  expect(on()).toBe('false')
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(
    'Not saved: the engine is away',
  )
  engine.answer = (patch) => ({ settings: { ...settings(), ...patch } })
  await click()
  expect(on()).toBe('true')
  expect(host.querySelector('[role="alert"]')).toBeNull()
})
