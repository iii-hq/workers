// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type ChatSettingsApi,
  resetChatSettingsForTests,
  seedChatSettingsForTests,
  useChatSettings,
} from '@/hooks/use-chat-settings'
import { getIiiClient } from '@/lib/iii-client'
import { AfterRestartRow } from './AfterRestartRow'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const settings = (more: object) => ({
  descriptions: { agent_writes: true },
  ...more,
})
const call = vi.fn()
let host: HTMLElement
let root: Root
let api: ChatSettingsApi
const shown = () => host.querySelector('[role=combobox]')?.textContent

function Page() {
  api = useChatSettings()
  return <AfterRestartRow />
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(<Page />))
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

describe('AfterRestartRow', () => {
  it('shows only where the harness has the setting, and waits until it says otherwise', async () => {
    await seed({ limits: { carry_on: true } })
    expect(host.innerHTML).toBe('')
    await seed({ queue: { go_on_after_restart: false } })
    expect(shown()).toContain('Wait for me')
    await seed({ queue: { go_on_after_restart: true } })
    expect(shown()).toContain('Go on')
  })

  it('writes the choice and goes back when that failed', async () => {
    await seed({ queue: { go_on_after_restart: false } })
    call.mockResolvedValueOnce({
      settings: settings({ queue: { go_on_after_restart: true } }),
    })
    await act(async () => api.setGoOnAfterRestart(true))
    expect(call).toHaveBeenCalledWith('harness::chat-settings::set', {
      patch: { queue: { go_on_after_restart: true } },
    })
    expect(shown()).toContain('Go on')

    call.mockRejectedValueOnce(new Error('No connection'))
    await act(async () => {
      await expect(api.setGoOnAfterRestart(false)).rejects.toThrow()
    })
    expect(shown()).toContain('Go on')
  })
})
