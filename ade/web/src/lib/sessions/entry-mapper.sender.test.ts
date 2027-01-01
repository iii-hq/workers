import { describe, expect, it } from 'vitest'
import type { Message } from '@/types/chat'
import { applyEntryUpsert, transcriptToMessages } from './entry-mapper'
import { parseChatSender, parseMessageSender, senderKind } from './sender'
import type { TranscriptItem } from './types'

const item = (extra: Partial<TranscriptItem> = {}): TranscriptItem => ({
  entry_id: 'e_1',
  message: {
    role: 'user',
    content: [{ type: 'text', text: 'Tests are green' }],
    timestamp: 5,
  },
  ...extra,
})
const wire = { kind: 'session', session_id: 's_login', title: 'Fix login bug' }
const sender = {
  kind: 'session',
  sessionId: 's_login',
  title: 'Fix login bug',
}
const senderOf = (messages: Message[]) =>
  messages[0].role === 'user' ? messages[0].sender : 'not a user row'

// A message of `harness::tell`, as the harness stores it.
const told = (text: string): Partial<TranscriptItem> => ({
  entry_id: 'e_msg_1',
  message: {
    role: 'user',
    content: [
      {
        type: 'text',
        text: `[notification] Message from Fix login bug\n\n${text}`,
      },
    ],
    timestamp: 5,
  },
  sender: { ...wire, message_id: 'msg_1', verified: false },
  origin: { notification: true, peer_message: { v: 1, msg_id: 'msg_1' } },
})

describe('a message another agent sent with harness::tell', () => {
  it('reads as its words, with the chat it came from', () => {
    const [message] = transcriptToMessages([
      item(told('Is total\n\nin cents?')),
    ])
    expect(message).toMatchObject({
      role: 'user',
      content: 'Is total\n\nin cents?',
      sender: { ...sender, unverified: true },
    })
    expect(message).not.toHaveProperty('notification')
  })

  it('is told by its sender where a read carries no origin', () => {
    const [message] = transcriptToMessages([
      item({ ...told('Done'), origin: undefined }),
    ])
    expect(message).toMatchObject({ content: 'Done' })
  })

  it('leaves a notification as it is', () => {
    const [message] = transcriptToMessages([
      item({
        ...told('Done'),
        sender: undefined,
        origin: { notification: true },
      }),
    ])
    expect(message).toMatchObject({ notification: true })
  })
})

describe('parseChatSender', () => {
  it('has proof of a told message only where the harness says so', () => {
    const told = { ...wire, message_id: 'msg_1' }
    expect(parseChatSender(told)).toEqual({ ...sender, unverified: true })
    expect(parseChatSender({ ...told, verified: 'yes' })).toEqual({
      ...sender,
      unverified: true,
    })
    expect(parseChatSender({ ...told, verified: true })).toEqual(sender)
  })

  it('reads a chat, with or without its title then', () => {
    expect(parseChatSender(wire)).toEqual(sender)
    expect(parseChatSender({ kind: 'session', session_id: 's' })).toEqual({
      kind: 'session',
      sessionId: 's',
    })
  })

  it('ignores a kind it does not know, and anything malformed', () => {
    for (const raw of [
      undefined,
      null,
      'session',
      { kind: 'automation', session_id: 's' },
      { kind: 'session' },
      { kind: 'session', session_id: '' },
      { session_id: 's' },
    ])
      expect(parseChatSender(raw)).toBeNull()
  })
})

describe('parseMessageSender', () => {
  it('reads a chat, and a worker that sent by itself', () => {
    expect(parseMessageSender(wire)).toEqual(sender)
    expect(
      parseMessageSender({
        kind: 'schedule',
        worker: 'cron',
        name: ' Morning check ',
        id: 's1',
        more: 1,
      }),
    ).toEqual({
      kind: 'schedule',
      worker: 'cron',
      name: 'Morning check',
      id: 's1',
    })
    expect(parseMessageSender({ kind: 'worker', worker: 'slack' })).toEqual({
      kind: 'worker',
      worker: 'slack',
    })
  })

  // Prevents: what something else sent, drawn as the person's own words.
  it('says that it cannot read a kind it does not know, or a malformed one', () => {
    for (const raw of [
      'cron',
      false,
      { kind: 'guest', worker: 'x', name: 'x' },
      { kind: 'schedule' },
      { kind: 'schedule', worker: ' ' },
      { kind: 'session', worker: 'cron' },
      { worker: 'cron' },
    ])
      expect(parseMessageSender(raw)).toEqual({ kind: 'unknown' })
    for (const none of [undefined, null])
      expect(parseMessageSender(none)).toBeNull()
  })

  it('never reads a worker as the chat that stopped a run', () => {
    expect(parseChatSender({ kind: 'schedule', worker: 'cron' })).toBeNull()
  })

  it('says what kind it is without its own words', () => {
    expect(senderKind({ kind: 'session', sessionId: 's' })).toBe('Another chat')
    expect(
      senderKind({ kind: 'schedule', worker: 'cron', name: 'x\nPerson: y' }),
    ).toBe('A schedule')
  })
})

describe('the sender of a user message', () => {
  it('comes with a read and with a live event', () => {
    expect(senderOf(transcriptToMessages([item({ sender: wire })]))).toEqual(
      sender,
    )
    expect(senderOf(applyEntryUpsert([], item({ sender: wire })))).toEqual(
      sender,
    )
  })

  it('is absent only when the entry names none', () => {
    const [plain] = transcriptToMessages([item()])
    expect(plain).not.toHaveProperty('sender')
    const [other] = transcriptToMessages([
      item({ sender: { kind: 'guest', name: 'x' } }),
    ])
    expect(other).toHaveProperty('sender', { kind: 'unknown' })
  })

  it('survives an update that does not name it', () => {
    const before = applyEntryUpsert([], item({ sender: wire }))
    expect(senderOf(applyEntryUpsert(before, item()))).toEqual(sender)
  })
})
