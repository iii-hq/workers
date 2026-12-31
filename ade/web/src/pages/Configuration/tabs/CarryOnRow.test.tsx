// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { getIiiClient } from '@/lib/iii-client'
import { CarryOnRow } from './CarryOnRow'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const settings = (more: object) => ({
  descriptions: { agent_writes: true },
  ...more,
})
const call = vi.fn()
let host: HTMLElement
let root: Root
const toggle = () => host.querySelector<HTMLElement>('[role=switch]')
const isOn = () => toggle()?.getAttribute('aria-checked')

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(<CarryOnRow />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetChatSettingsForTests()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})
const seed = (more: object) =>
  act(async () => seedChatSettingsForTests(settings(more)))

describe('CarryOnRow', () => {
  it('shows only where the harness has the setting, off until it says on', async () => {
    expect(host.innerHTML).toBe('')
    await seed({ autocompact: { mode: 'off' } })
    expect(host.innerHTML).toBe('')
    await seed({ limits: { carry_on: false } })
    expect(isOn()).toBe('false')
    await seed({ limits: { carry_on: true } })
    expect(isOn()).toBe('true')
  })

  it('writes the switch and goes back when that failed', async () => {
    await seed({ limits: { carry_on: false } })
    call.mockResolvedValueOnce({
      settings: settings({ limits: { carry_on: true } }),
    })
    await act(async () => toggle()?.click())
    expect(call).toHaveBeenCalledWith('harness::chat-settings::set', {
      patch: { limits: { carry_on: true } },
    })
    expect(isOn()).toBe('true')

    call.mockRejectedValueOnce(new Error('No connection'))
    // Then it is read how it stands.
    call.mockResolvedValueOnce({
      settings: settings({ limits: { carry_on: true } }),
    })
    await act(async () => toggle()?.click())
    expect(isOn()).toBe('true')
    expect(host.textContent).toContain('Not saved: No connection')
  })
})
