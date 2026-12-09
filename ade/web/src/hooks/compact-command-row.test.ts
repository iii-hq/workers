/**
 * `/compact`'s row (harness 1.15, chat-ux W1.3): the harness keeps the
 * person's command as a `command` custom entry under the sender's `e_idem_`
 * id, the id of the composer's optimistic row (ChatView). The row must be
 * one row whatever reaches the window first — the live event, a re-read, or
 * both crossing — and the same row a reload shows.
 */
import { describe, expect, it } from 'vitest'
import { predictedUserEntryId } from '@/lib/backend/harness-send'
import {
  applyEntryUpsert,
  entrySegments,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Message, UserMessage } from '@/types/chat'
import { mergeHydratedTranscript } from './use-conversations'

const SESSION = 's_1'
const opts = { sessionId: SESSION, working: false }
const KEY = 'msg-7f3a'
const ROW_ID = predictedUserEntryId(KEY)
const TEXT = '/compact keep the retry decisions'

const user = (id: string, text: string): TranscriptItem => ({
  entry_id: id,
  message: { role: 'user', content: [{ type: 'text', text }], timestamp: 1 },
})
const assistant = (id: string, text: string): TranscriptItem => ({
  entry_id: id,
  message: {
    role: 'assistant',
    content: [{ type: 'text', text }],
    stop_reason: 'end',
    model: 'm',
    provider: 'p',
    timestamp: 2,
  },
})
/** The harness's record, as `session::on-message-added` and a page carry it. */
const commandItem = (entryId = ROW_ID): TranscriptItem => ({
  entry_id: entryId,
  custom: {
    custom_type: 'command',
    data: {
      text: TEXT,
      name: 'compact',
      instructions: 'keep the retry decisions',
      compaction_id: 'cmp_a0bf',
    },
  },
})
const startNotice: TranscriptItem = {
  entry_id: 'e_cmp_a0bf_started',
  custom: {
    custom_type: 'notice',
    data: {
      reason: 'compacting',
      message: 'compacting the conversation…',
      trigger: 'command',
    },
  },
}

/** What ChatView appends when the person sends `/compact …`. */
const optimistic: UserMessage = {
  id: ROW_ID,
  role: 'user',
  content: TEXT,
  createdAt: 5,
  command: true,
}

const before = [user('e_idem_first', 'hello'), assistant('e_t1_0', 'hi')]
const toMessages = (items: TranscriptItem[]) =>
  transcriptToMessages(items, SESSION, { working: false })
const rows = (messages: Message[]) =>
  messages.map(
    (m) =>
      `${m.id}:${m.role}${m.role === 'user' && m.command ? ':command' : ''}`,
  )
const compactRows = (messages: Message[]) =>
  messages.filter((m) => m.role === 'user' && m.content === TEXT)

describe('the /compact command row', () => {
  it('maps to the same command row the composer shows', () => {
    const [row] = entrySegments(commandItem(), SESSION)
    expect(row).toMatchObject({
      id: ROW_ID,
      role: 'user',
      content: TEXT,
      command: true,
    })
    // A read-back that surfaces it as a `role: 'custom'` message.
    const readBack = entrySegments(
      {
        entry_id: ROW_ID,
        message: {
          role: 'custom',
          custom_type: 'command',
          content: [],
          details: { text: TEXT, name: 'compact', compaction_id: 'cmp_a0bf' },
          timestamp: 9,
        },
      } as unknown as TranscriptItem,
      SESSION,
    )
    expect(readBack).toMatchObject([
      { id: ROW_ID, role: 'user', content: TEXT, command: true, createdAt: 9 },
    ])
    // A record without its text shows nothing rather than an empty row.
    expect(
      entrySegments(
        { entry_id: 'e_cmd_x', custom: { custom_type: 'command', data: {} } },
        SESSION,
      ),
    ).toEqual([])
  })

  it('is dated when it was sent, not when it was read', () => {
    const sentAt = 1_765_000_000_000
    const item = commandItem()
    const data = item.custom?.data as Record<string, unknown>
    const dated: TranscriptItem = {
      ...item,
      custom: { custom_type: 'command', data: { ...data, timestamp: sentAt } },
    }
    expect(entrySegments(dated, SESSION)).toMatchObject([
      { id: ROW_ID, createdAt: sentAt },
    ])
    // A record without one (a harness before it wrote the time) is dated
    // when it is read, as every custom row.
    const now = Date.now()
    const [undated] = entrySegments(commandItem(), SESSION)
    expect(undated.createdAt).toBeGreaterThanOrEqual(now)
  })

  it('the live event turns the optimistic row into the record, in place', () => {
    const window = [...toMessages(before), optimistic]
    const live = applyEntryUpsert(window, commandItem(), opts)
    expect(rows(live)).toEqual([
      'e_idem_first:user',
      'e_t1_0:0:assistant',
      `${ROW_ID}:user:command`,
    ])
    // The start notice lands under its own id, after the row.
    expect(rows(applyEntryUpsert(live, startNotice, opts)).slice(-2)).toEqual([
      `${ROW_ID}:user:command`,
      'e_cmp_a0bf_started:system',
    ])
  })

  it('a re-read converges when the live event was lost', () => {
    // The window still holds the optimistic row; the page has the record.
    const window = [...toMessages(before), optimistic]
    const page = toMessages([...before, commandItem(), startNotice])
    const merged = mergeHydratedTranscript(page, window, [], opts)
    expect(compactRows(merged)).toHaveLength(1)
    expect(merged).toEqual(page)
    // The reload shows the same.
    expect(rows(merged)).toEqual(
      rows(toMessages([...before, commandItem(), startNotice])),
    )
  })

  it('a re-read that crosses the echo keeps one row', () => {
    // The read started before the harness wrote the row; its event landed
    // while the read was in flight and was buffered.
    const window = [...toMessages(before), optimistic]
    const page = toMessages(before)
    const merged = mergeHydratedTranscript(
      page,
      window,
      [
        { item: commandItem(), updated: false },
        { item: startNotice, updated: false },
      ],
      opts,
    )
    expect(rows(merged)).toEqual([
      'e_idem_first:user',
      'e_t1_0:0:assistant',
      `${ROW_ID}:user:command`,
      'e_cmp_a0bf_started:system',
    ])
    // And when the event was applied before the read came back: the window
    // holds the record, the page does not yet; the row stays, once.
    const applied = applyEntryUpsert(window, commandItem(), opts)
    const again = mergeHydratedTranscript(page, applied, [], opts)
    expect(compactRows(again)).toHaveLength(1)
    expect(rows(again)).toEqual([
      'e_idem_first:user',
      'e_t1_0:0:assistant',
      `${ROW_ID}:user:command`,
    ])
  })

  it('a busy /compact becomes its notice, as before', () => {
    const window = [...toMessages(before), optimistic]
    const busy: TranscriptItem = {
      entry_id: ROW_ID,
      custom: {
        custom_type: 'notice',
        data: {
          reason: 'compaction_busy',
          message:
            'compaction skipped — this conversation is already being compacted; its result will appear here.',
        },
      },
    }
    const live = applyEntryUpsert(window, busy, opts)
    expect(rows(live).at(-1)).toBe(`${ROW_ID}:system`)
    expect(compactRows(live)).toHaveLength(0)
  })
})
