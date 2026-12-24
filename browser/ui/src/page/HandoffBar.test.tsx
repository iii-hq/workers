import type { ReactNode } from 'react'
import type { Host } from '@iii-dev/console-ui'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { type BrowserHandoff, confirmBrowserHandoff, listBrowserSessions } from '../lib/browser'
import { handoffKey } from '../lib/handoffs'
import { HandoffBar, handoffBar, OtherTabBar } from './HandoffBar'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children, disabled }: { children?: ReactNode; disabled?: boolean }) => (
    <button type="button" disabled={disabled}>
      {children}
    </button>
  ),
  StatusPanel: ({ headline, detail }: { headline: string; detail?: string }) => (
    <p>
      {headline}: {detail}
    </p>
  ),
}))

const handoff = (id: string, instructions = 'Sign in here'): BrowserHandoff => ({
  handoff_id: id,
  instructions,
  confirm_label: "I'm signed in",
  timestamp: 1,
})

describe('the bar over a tab that waits for a person', () => {
  it('shows a request the tab list already carries, with its own button', async () => {
    const call = async () => ({
      sessions: [
        {
          session_id: 'b1',
          url: 'https://example.com/login',
          headless: true,
          created_ms: 0,
          last_used_ms: 0,
          console_entries: 0,
          handoffs: [handoff('h1')],
        },
      ],
    })
    const host = { iii: { call } } as unknown as Host
    const [tab] = await listBrowserSessions(host.iii)
    const html = renderToStaticMarkup(
      <HandoffBar host={host} sessionId="b1" handoffs={tab.handoffs ?? []} />,
    )
    expect(html).toContain('Waiting for you: Sign in here')
    expect(html).toContain('<button type="button">I&#x27;m signed in</button>')
  })

  it('is not there while nothing is asked', () => {
    expect(handoffBar([], {}, null)).toBeNull()
    const host = { iii: {} } as unknown as Host
    expect(renderToStaticMarkup(<HandoffBar host={host} sessionId="b1" handoffs={[]} />)).toBe('')
  })

  it('goes on to the next request once the first is answered', () => {
    const both = [handoff('h1'), handoff('h2', 'Now the code')]
    expect(handoffBar(both, {}, null)).toMatchObject({ handoff: both[0], more: 1 })
    expect(handoffBar(both, { [handoffKey(both[0])]: 'sent' }, both[0])).toMatchObject({
      handoff: both[1],
      waiting: true,
      more: 0,
    })
  })

  it('stays between a request that ended and the next one', () => {
    const h1 = handoff('h1')
    expect(handoffBar([], {}, h1)).toMatchObject({ handoff: h1, waiting: false, heard: false })
  })

  it('says it was heard only once the worker took the answer', async () => {
    const h1 = handoff('h1')
    const key = handoffKey(h1)
    expect(handoffBar([h1], { [key]: 'sent' }, h1)).toMatchObject({ waiting: false, sent: true, heard: false })
    expect(handoffBar([], { [key]: 'late' }, h1)).toMatchObject({ waiting: false, sent: false, heard: false })
    expect(handoffBar([h1], { [key]: 'heard' }, h1)).toMatchObject({ waiting: false, heard: true })
    const answering = (ok: boolean) =>
      ({ call: async () => ({ ok }) }) as unknown as Host['iii']
    expect(await confirmBrowserHandoff(answering(true), 'b1', 'h1')).toBe(true)
    expect(await confirmBrowserHandoff(answering(false), 'b1', 'h1')).toBe(false)
  })

  it('names another tab that waits, with the way there', () => {
    const html = renderToStaticMarkup(<OtherTabBar label="Example login" onShow={() => {}} />)
    expect(html).toContain('Another tab is waiting for you: Example login')
    expect(html).toContain('Show it')
  })
})
