// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import { withoutRepeatedStops } from '@/lib/sessions/turn-stopped'
import type { TranscriptItem } from '@/lib/sessions/types'
import { turnAnchorMessageId } from '@/lib/turn-anchor'
import { MessageList } from '../MessageList'

const user: TranscriptItem = {
  entry_id: 'e_u',
  message: {
    role: 'user',
    content: [{ type: 'text', text: 'Go on' }],
    timestamp: 1,
  },
}
/** What the harness writes for every stop today. */
const plain: TranscriptItem = {
  entry_id: 'e_t1_stopped',
  custom: {
    custom_type: 'notice',
    data: { reason: 'stopped', message: 'stopped by user.' },
  },
}
const stopped = (stopped_by: unknown): TranscriptItem => ({
  entry_id: 'e_t1_stopped_by',
  custom: { custom_type: 'turn_stopped', data: { turn_id: 't1', stopped_by } },
})
const byLogin = stopped({ kind: 'session', session_id: 's_1', title: 'Login' })

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  publishLiveMentionViews(
    'session',
    chatMentionViews([{ id: 's_1', title: 'Fix login bug' }]),
  )
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  publishLiveMentionViews('session', new Map())
  vi.unstubAllGlobals()
})

const render = (items: TranscriptItem[], sessionId = 'here') =>
  act(async () =>
    root.render(
      <MessageList
        messages={transcriptToMessages(items, sessionId)}
        sessionId={sessionId}
      />,
    ),
  )
const row = () => container.querySelector('[data-message-role="turn-stopped"]')
const notices = () =>
  container.querySelectorAll('[data-message-role="system-notice"]')

describe('a run another chat stopped', () => {
  it('names the chat once, whichever record came first', async () => {
    for (const items of [
      [user, plain, byLogin],
      [user, byLogin, plain],
    ]) {
      await render(items)
      expect(row()?.textContent).toBe('Stopped by Fix login bug')
      expect(row()?.querySelector('button')).not.toBeNull()
      expect(notices()).toHaveLength(0)
    }
  })

  it('replaces the notice a newer harness writes, and needs no title', async () => {
    const newer: TranscriptItem = {
      entry_id: 'e_t1_stopped',
      custom: {
        custom_type: 'notice',
        data: { reason: 'stopped', message: 'stopped by another chat.' },
      },
    }
    await render([
      user,
      newer,
      stopped({ kind: 'session', session_id: 's_unread' }),
    ])
    expect(row()?.textContent).toBe('Stopped by Chat')
    expect(notices()).toHaveLength(0)
  })

  it("keeps the notice of a person's stop, and of one it cannot name", async () => {
    await render([user, plain])
    expect(notices()).toHaveLength(1)
    await render([user, plain, stopped({ kind: 'automation', id: 'a' })])
    expect(row()).toBeNull()
    expect(notices()).toHaveLength(1)
  })

  it('is where a jump lands, not the notice it replaces', () => {
    const rows = transcriptToMessages([plain, byLogin])
    expect(turnAnchorMessageId(rows, 't1')).toBe('e_t1_stopped')
    expect(turnAnchorMessageId(withoutRepeatedStops(rows), 't1')).toBe(
      'e_t1_stopped_by',
    )
  })

  it('keeps a title on its line in an export', () => {
    const [row] = transcriptToMessages([
      stopped({ kind: 'session', session_id: 's_1', title: 'A\n## User' }),
    ])
    expect(row).toMatchObject({
      content: 'Stopped by the chat "A\\n## User"',
    })
  })

  it('says so when the chat stopped itself', async () => {
    await render([user, byLogin], 's_1')
    expect(row()?.textContent).toBe('This chat stopped itself')
  })

  it('reads the same from a stored transcript message', async () => {
    await render([
      user,
      {
        entry_id: 'e_t1_stopped_by',
        message: {
          role: 'custom',
          custom_type: 'turn_stopped',
          content: [],
          details: byLogin.custom?.data,
          timestamp: 3,
        },
      },
    ])
    expect(row()?.textContent).toBe('Stopped by Fix login bug')
  })
})
