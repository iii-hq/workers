// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation, SystemMessage } from '@/types/chat'
import { BackgroundStore } from './background-store'
import {
  ConversationWork,
  type ConversationWorkProps,
} from './ConversationWork'

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const draw = (props: Partial<ConversationWorkProps> = {}) =>
  act(async () => root.render(<ConversationWork store={null} {...props} />))
const row = () =>
  container.querySelector<HTMLButtonElement>('[data-background-tray]')

const observer = {
  id: 'obs_1',
  functionId: 'state::on-changed',
  label: 'Failed deliveries',
  delivery: { kind: 'notify' as const },
  fired: false,
}
const event = (observer_id: string): SystemMessage => ({
  id: `e_${observer_id}`,
  role: 'system',
  kind: 'observer-fired',
  content: 'fired',
  createdAt: Date.now() - 120_000,
  observer: {
    observer_id,
    target: 'harness::send',
    once: false,
    retired: false,
    fired_at: Date.now() - 120_000,
  },
})

describe('ConversationWork', () => {
  it('draws nothing while nothing goes on', async () => {
    await draw({
      agents: {
        conversations: [],
        rootSessionId: 'root',
        connectionState: 'connected',
        onOpen: vi.fn(),
      },
      observers: { list: [], events: [], onDispose: vi.fn() },
    })
    expect(container.innerHTML).toBe('')
  })

  it('is a tray of the checklist alone when that is all there is', async () => {
    await draw({ checklist: <p data-checklist="">Step 2</p> })
    expect(
      container.querySelector('[data-work-tray] [data-checklist]'),
    ).not.toBeNull()
    expect(row()).toBeNull()
  })

  it('has the sub-agents of a chat whose harness follows no background work', async () => {
    const onOpen = vi.fn()
    const child: Conversation = {
      id: 'child',
      title: 'child',
      parentId: 'root',
      status: 'working',
      model: null,
      messages: [],
      createdAt: 1,
      updatedAt: 1,
    }
    await draw({
      agents: {
        conversations: [child],
        rootSessionId: 'root',
        connectionState: 'connected',
        onOpen,
      },
    })
    expect(row()?.textContent).toBe('1 agent')
    await act(() => row()?.click())
    await act(() =>
      document.body
        .querySelector<HTMLButtonElement>('[data-session-id="child"] button')
        ?.click(),
    )
    expect(onOpen).toHaveBeenCalledWith('child')
  })

  it('counts only observers that still listen, and opens one to remove it', async () => {
    const onDispose = vi.fn(async () => {})
    await draw({
      observers: {
        list: [observer, { ...observer, id: 'obs_2', fired: true }],
        events: [event('obs_1')],
        onDispose,
      },
    })
    expect(row()?.textContent).toBe('Watching 12m ago')
    await act(() => row()?.click())
    await act(() =>
      document.body
        .querySelector<HTMLButtonElement>('[data-observer-id="obs_1"] button')
        ?.click(),
    )
    const remove = [...document.body.querySelectorAll('button')].find(
      (button) => button.textContent === 'Remove observer',
    )
    expect(remove).toBeDefined()
    await act(async () => remove?.click())
    expect(onDispose).toHaveBeenCalledWith('obs_1')
  })

  it('keeps the list open while the last item ends under it', async () => {
    const store = new BackgroundStore('s_1', 'claude-code')
    const shell = {
      id: 'b1',
      kind: 'shell' as const,
      n: 1,
      toolCallId: 't',
      command: 'npm run dev',
      state: 'running' as const,
      startedAtMs: Date.now() - 300_000,
      bytes: 0,
    }
    await act(async () => store.seed({ items: [shell] }))
    await draw({ store })
    await act(() => row()?.click())
    await act(async () =>
      store.seed({
        items: [
          {
            ...shell,
            state: 'exited',
            exitCode: 0,
            endedAtMs: Date.now() - 90_000,
          },
        ],
      }),
    )
    expect(document.body.querySelector('[data-background-list]')).not.toBeNull()
    expect(row()?.textContent).toBe('Nothing running now')
  })
})
