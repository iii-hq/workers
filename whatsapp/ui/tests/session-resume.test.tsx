// @vitest-environment jsdom
import type { Host, PageCommand } from '@iii-dev/console-ui'
import { Activity, act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { EventPage } from '../src/model'
import { SessionDetail } from '../src/session'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ variant: _variant, ...props }: ComponentProps<'button'> & { variant?: string }) => (
    <button type="button" {...props} />
  ),
  Badge: 'span',
  Input: 'input',
  List: 'div',
  ListItem: ({ label }: { label: ReactNode }) => <div>{label}</div>,
  SettingsField: () => null,
  SettingsList: 'div',
  StatusPanel: ({ headline }: { headline: ReactNode }) => <div>{headline}</div>,
  Skeleton: () => null,
  EmptyState: () => null,
  LiveRegion: () => null,
}))
vi.mock('../src/test-message', () => ({ TestMessage: () => null }))

it('waits for this visit’s session details before enabling the buttons and commands', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const empty = { events: [], next_sequence: 0, truncated: false }
  let events = Promise.resolve<EventPage>(empty)
  let status = 'stopped'
  const call = vi.fn(async (id: string) => {
    if (id === 'whatsapp::sessions::get') return { session_id: 'work', created_at_ms: 1, status }
    if (id === 'whatsapp::events::poll') return events
    throw new Error(id)
  })
  const host = { iii: { call } } as unknown as Host
  let actions: readonly PageCommand[] = []
  const commands = {
    register(next: readonly PageCommand[]) {
      actions = next
      return () => {
        actions = []
      }
    },
  }
  const container = document.createElement('div')
  const root = createRoot(container)
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <SessionDetail host={host} sessionId="work" fresh commands={commands} refreshList={() => {}} />
        </Activity>,
      )
    })
  const start = () => actions.find((action) => action.id === 'start')
  try {
    await show('visible')
    expect(start()?.enabled?.()).toBe(true)
    await show('hidden')
    const pending = Promise.withResolvers<EventPage>()
    events = pending.promise
    status = 'connected'
    await show('visible')
    expect(container.querySelector('button')?.disabled).toBe(true)
    expect(start()?.enabled?.()).toBe(false)
    await act(async () => {
      await start()?.run()
      pending.resolve({
        events: [{ session_id: 'work', sequence: 1, kind: 'session.connected', timestamp_ms: 1, data: {} }],
        next_sequence: 1,
        truncated: false,
      })
    })
    expect(call).not.toHaveBeenCalledWith('whatsapp::sessions::start')
    expect(container.querySelector('.wa-ui-activity-list')?.textContent).toContain('Session connected')
    expect(actions.find((action) => action.id === 'stop')?.enabled?.()).toBe(true)
  } finally {
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  }
})
