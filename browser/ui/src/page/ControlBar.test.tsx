// @vitest-environment jsdom

import type { ButtonProps, Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type BrowserHolder, type BrowserSessionInfo, VIEWER } from '../lib/browser'
import { resetHandoffs, useWaitingHandoffs } from '../lib/handoffs'
import { ControlBar } from './ControlBar'
import { useBrowserSessionsLive } from './useBrowserSessionsLive'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ variant: _, size: __, ...props }: ButtonProps) => <button type="button" {...props} />,
  StatusPanel: ({ headline, detail }: { headline: string; detail: string }) => (
    <p>
      {headline} {detail}
    </p>
  ),
}))

const agent = { kind: 'agent' } as const
const here = { kind: 'person', viewer_id: VIEWER } as const
const phone = { kind: 'person', viewer_id: 'native-ui-other' } as const
const request = { handoff_id: 'h1', instructions: 'Sign in', confirm_label: 'Done', timestamp: 1 }

function Page({ host }: { host: Host }) {
  const { sessions, refresh } = useBrowserSessionsLive(host)
  const waiting = useWaitingHandoffs(host, refresh)
  const tab = sessions[0]
  return tab ? <ControlBar host={host} session={tab} handoffs={waiting} refresh={refresh} /> : null
}

let root: Root
let pane: HTMLDivElement
const button = () => pane.querySelector('button')
const line = () => pane.querySelector('.br-ui-control')?.textContent
const status = () => pane.querySelector('[role="status"]')?.textContent

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  pane = document.createElement('div')
  root = createRoot(pane)
})

afterEach(async () => {
  await act(async () => root.unmount())
  resetHandoffs()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function show(holder?: BrowserHolder | null, more: Partial<BrowserSessionInfo> = {}) {
  const tab: BrowserSessionInfo = {
    session_id: 'b1',
    url: '',
    headless: true,
    created_ms: 0,
    last_used_ms: 0,
    console_entries: 0,
    holder,
    ...more,
  }
  const handlers = new Map<string, (payload: unknown) => void>()
  const events = new Map<string, string>()
  let connection = (_state: string) => {}
  const call = vi.fn(async (id: string, _input: unknown): Promise<unknown> => {
    if (id === 'browser::sessions::list') return { sessions: [tab] }
    throw new Error(id)
  })
  const iii = {
    browserId: 'screen',
    call,
    on(id: string, handler: (payload: unknown) => void) {
      handlers.set(`${id}::screen`, handler)
      return () => handlers.delete(`${id}::screen`)
    },
    observe(source: string | { function_id: string }, target: string) {
      const id = typeof source === 'string' ? source : source.function_id
      events.set(id, target)
      return () => events.delete(id)
    },
    addConnectionStateListener(listener: typeof connection) {
      connection = listener
      return () => {}
    },
  }
  await act(async () => root.render(<Page host={{ iii } as unknown as Host} />))
  return {
    tab,
    call,
    connection,
    async update(next: BrowserHolder | null) {
      tab.holder = next
      await act(async () => {
        handlers.get(events.get('browser::on-session-updated') ?? '')?.(tab)
      })
    },
  }
}

describe('who has the page', () => {
  it('stays quiet for a free tab and for an older worker', async () => {
    const { update } = await show()
    expect(line()).toBeUndefined()
    await update(null)
    expect(status()).toBe('')
    expect(button()).toBeNull()
  })

  it('names the agent without offering to take a read-only page', async () => {
    await show({ ...agent, conversation: { name: 'Checkout' } }, { read_only: true })
    expect(line()).toContain('Checkout')
    expect(button()).toBeNull()
  })

  it('never calls a page free whose holder it can\'t read, and offers nothing to press', async () => {
    const { update } = await show(here)
    for (const strange of [{ kind: 'crowd' }, { since: 1 }, 'somebody']) {
      await update(strange as unknown as BrowserHolder)
      expect(line()).toContain("can't tell who has the page")
      expect(status()).not.toContain('free')
      expect(button()).toBeNull()
    }
    await update(null)
    expect(status()).toBe('The page is free again')
  })

  it('reads an answer with a strange holder as taken by somebody', async () => {
    const { call } = await show(agent)
    call.mockResolvedValueOnce({ ok: false, holder: { kind: 'crowd' } })
    call.mockRejectedValueOnce(new Error('Offline'))
    await act(async () => button()?.click())
    expect(line()).toContain("can't tell who has the page")
  })

  it('takes the page on this screen and gives it back, as a person, without writing to chat', async () => {
    const { tab, call } = await show(agent)
    expect(status()).toBe('An agent is using this page')
    expect(button()?.textContent).toBe('Take over')
    expect(button()?.getAttribute('aria-label')).toContain('Take over')
    tab.holder = here
    call.mockResolvedValueOnce({ ok: true, holder: here })
    await act(async () => button()?.click())
    expect(line()).toContain('You have the page. Agents can still look')
    expect(button()?.textContent).toBe('Give it back')
    tab.holder = null
    call.mockResolvedValueOnce({ ok: true, holder: null })
    await act(async () => button()?.click())
    expect(line()).toBeUndefined()
    expect(status()).toBe('The page is free again')
    expect(call.mock.calls.filter(([id]) => id !== 'browser::sessions::list')).toEqual([
      ['browser::sessions::take', { by: 'person', session_id: 'b1', viewer_id: VIEWER }],
      ['browser::sessions::give_back', { by: 'person', session_id: 'b1' }],
    ])
  })

  it('shows the holder from a refusal even if the list is unavailable', async () => {
    const { call } = await show(agent)
    call.mockResolvedValueOnce({ ok: false, holder: phone, detail: 'Already taken' })
    call.mockRejectedValueOnce(new Error('Offline'))
    await act(async () => button()?.click())
    expect(line()).toContain('another screen')
    expect(status()).toContain('Already taken')
    expect(button()?.disabled).toBe(false)
  })

  it('offers a retry after a failed call, then respects a refusal with no holder', async () => {
    const { call, tab } = await show(here)
    call.mockRejectedValueOnce(new Error('Disconnected'))
    await act(async () => button()?.click())
    expect(status()).toContain("Couldn't give the page back")
    expect(button()?.disabled).toBe(false)
    tab.holder = null
    call.mockResolvedValueOnce({ ok: false, holder: null, detail: 'Already free' })
    await act(async () => button()?.click())
    expect(status()).toBe('Already free')
    expect(button()).toBeNull()
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000)
    })
    expect(line()).toBeUndefined()
  })

  it('keeps a newer change from another screen ahead of a delayed answer', async () => {
    const { call, update } = await show(agent)
    let answer = () => {}
    call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ ok: true, holder: here })
        }),
    )
    await act(async () => button()?.click())
    expect(button()?.disabled).toBe(true)
    await update(phone)
    call.mockRejectedValueOnce(new Error('Offline'))
    await act(async () => answer())
    expect(line()).toContain('another screen')
    expect(button()?.textContent).toBe('Give it back')
    await update(null)
    expect(line()).toBeUndefined()
    expect(status()).toBe('The page is free again')
  })

  it('reads again on reconnect, then waits for events even if the page is given back by itself', async () => {
    const { connection, tab, call, update } = await show(here)
    expect(line()).toContain('You have the page')
    await act(async () => {
      connection('disconnected')
      tab.holder = phone
      connection('connected')
    })
    expect(line()).toContain('another screen')
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000)
    })
    call.mockClear()
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600_000)
    })
    expect(call).not.toHaveBeenCalled()
    await update(null)
    expect(button()).toBeNull()
    await update(agent)
    expect(button()?.textContent).toBe('Take over')
  })

  it.each([{ kind: 'asked' } as const, here])('keeps the handoff as the only action for $kind', async (holder) => {
    const { tab, call, update } = await show(holder, { handoffs: [request] })
    expect(line()).toBeUndefined()
    expect(button()?.textContent).toBe('Done')
    if (holder.kind === 'person') expect(pane.textContent).toContain('You have the page')
    call.mockResolvedValueOnce({ ok: true })
    await act(async () => button()?.click())
    expect(call).toHaveBeenCalledWith('browser::handoff::confirm', {
      by: 'person',
      session_id: 'b1',
      handoff_id: 'h1',
    })
    if (holder.kind === 'person') expect(pane.textContent).not.toContain('iii goes on')
    tab.handoffs = []
    await update(here)
    expect(pane.querySelectorAll('button')).toHaveLength(1)
    expect(button()?.textContent).toBe('Give it back')
    expect(pane.textContent).not.toContain('Got it')
    await update(null)
    expect(button()).toBeNull()
  })
})
