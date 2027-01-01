import { describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  type CarriedDraft,
  carriedChatId,
  carryChat,
  carryDraft,
} from './carry-draft'

const file = (name: string, attachmentId?: string): Attachment => ({
  id: name,
  name,
  type: 'text/plain',
  size: 2,
  file: new File(['hi'], name, { type: 'text/plain' }),
  ...(attachmentId ? { attachmentId } : {}),
})
const draft = (patch: Partial<CarriedDraft> = {}): CarriedDraft => ({
  sessionId: 's-1',
  text: 'some words',
  title: 'some words',
  harness: 'iii',
  attachments: [],
  metadata: { surface: 'console', model: 'p::m' },
  ...patch,
})

const harness = (id: string, state = 'ready') => ({
  id,
  name: id,
  description: '',
  worker: id,
  state,
})

const { sessionId: _id, ...written } = draft()

/** The other engine's chats, as session-manager keeps them. */
function engine(over: Record<string, (p: never) => unknown> = {}) {
  const chats = new Map<string, { draft?: string; files: string[] }>()
  let count = 0
  const calls: [string, Record<string, unknown>][] = []
  const call = vi.fn(async (id: string, payload: Record<string, unknown>) => {
    calls.push([id, payload])
    if (over[id]) return over[id](payload as never)
    if (id === 'harness::harnesses::list') {
      return { default: 'iii', harnesses: [harness('iii'), harness('codex')] }
    }
    const session = String(payload.session_id)
    if (id === 'session::ensure') {
      if (!chats.has(session)) chats.set(session, { files: [] })
      return { meta: { session_id: session, message_count: 0 }, created: true }
    }
    if (id === 'session::get') {
      const chat = chats.get(session)
      return chat
        ? {
            meta: {
              session_id: session,
              message_count: 0,
              draft: chat.draft,
              draft_attachments: chat.files.map((attachment_id) => ({
                attachment_id,
              })),
            },
          }
        : null
    }
    if (id === 'session::put-attachment') {
      const { name, mime } = payload
      const attachment_id = `there-${++count}`
      return { block: { type: 'file', attachment_id, name, mime, size: 2 } }
    }
    if (id === 'session::set-draft') {
      const files = payload.attachment_ids as string[]
      chats.set(session, { draft: payload.draft as string, files })
      return {
        draft: payload.draft ?? null,
        attachments: files.map((attachment_id) => ({ attachment_id })),
      }
    }
    if (id === 'session::delete') return { deleted: chats.delete(session) }
    throw new Error(`unexpected ${id}`)
  })
  return { chats, calls, call }
}

describe('taking a draft along', () => {
  it('writes the choices, the files and the words, in one chat', async () => {
    const there = engine()
    await carryDraft(
      draft({ attachments: [file('a.txt'), file('b.txt', 'here-7')] }),
      there.call,
    )
    expect(there.calls[1]).toEqual([
      'session::ensure',
      {
        session_id: 's-1',
        title: 'some words',
        metadata: { surface: 'console', model: 'p::m', title_by: 'client' },
        kind: 'user',
        harness: 'iii',
      },
    ])
    // The second had an id from the store here: it is stored there anew.
    expect(there.chats.get('s-1')).toEqual({
      draft: 'some words',
      files: ['there-1', 'there-2'],
    })
  })

  const created = (there: ReturnType<typeof engine>) =>
    there.calls.find(([id]) => id === 'session::ensure')?.[1]
  const list = (...harnesses: unknown[]) => ({
    'harness::harnesses::list': () => ({ default: 'iii', harnesses }),
  })
  const before = {
    'harness::harnesses::list': () => {
      throw new Error('function_not_found')
    },
  }
  const model = { surface: 'console', model: 'p::m' }

  it.each([
    [
      'has it: with its model',
      'codex',
      list(harness('iii'), harness('codex')),
      { harness: 'codex', metadata: { ...model, title_by: 'client' } },
    ],
    [
      'isn’t signed in to it: with its own usual ones',
      'codex',
      list(harness('iii'), harness('codex', 'sign_in')),
      { harness: 'iii', metadata: { surface: 'console', title_by: 'client' } },
    ],
    [
      'knows no harnesses yet: iii’s chat keeps its model',
      'iii',
      before,
      { metadata: { ...model, title_by: 'client' } },
    ],
    [
      'knows no harnesses yet: another one’s model stays behind',
      'codex',
      before,
      { metadata: { surface: 'console', title_by: 'client' } },
    ],
  ])('an engine that %s', async (_what, id, over, want) => {
    const there = engine(over)
    await carryDraft(draft({ harness: id }), there.call)
    expect(created(there)).toEqual({
      session_id: 's-1',
      title: 'some words',
      kind: 'user',
      ...want,
    })
  })

  it('keeps a name the person gave it, whatever runs it there', async () => {
    const there = engine(before)
    await carryDraft(draft({ harness: 'codex', titleManual: true }), there.call)
    expect(created(there)?.metadata).toEqual({
      surface: 'console',
      title_manual: true,
    })
  })

  it('says so when the engine has no chat', async () => {
    const there = engine({
      'session::ensure': () => {
        throw new Error('function_not_found: session::ensure')
      },
    })
    await expect(carryDraft(draft(), there.call)).rejects.toThrow(
      'That engine has no chat yet. Add the harness there first.',
    )
  })

  it('takes a choice along without any words', async () => {
    const there = engine()
    await carryDraft(draft({ text: '' }), there.call)
    expect(there.chats.has('s-1')).toBe(true)
  })

  it.each([
    [
      'a file is refused',
      {
        'session::put-attachment': () => {
          throw new Error('session/attachment_too_large: 90 MB')
        },
      },
      'a.txt couldn’t be stored there: larger than the attachment store accepts.',
    ],
    [
      'less was kept than was sent',
      { 'session::set-draft': () => ({ draft: 'some', attachments: [] }) },
      'What you wrote didn’t arrive whole.',
    ],
    [
      'the right number of files came back with another id',
      {
        'session::set-draft': () => ({
          draft: 'some words',
          attachments: [{ attachment_id: 'other' }],
        }),
      },
      'What you wrote didn’t arrive whole.',
    ],
    [
      'the connection ends',
      {
        'session::set-draft': () => {
          throw new Error('closed')
        },
      },
      'closed',
    ],
  ])(
    'says why when %s, and undo leaves no half chat',
    async (_when, over, message) => {
      const there = engine(over)
      const carry = carryChat(
        () => ({ ...written, attachments: [file('a.txt')] }),
        () => {},
      )
      await expect(carry.write(there.call)).rejects.toThrow(message)
      await carry.undo(there.call)
      expect(there.chats.size).toBe(0)
    },
  )

  it('keeps indentation when verifying the saved words', async () => {
    const there = engine({
      'session::set-draft': () => ({ draft: 'some words' }),
    })
    await expect(
      carryDraft(draft({ text: '  some words' }), there.call),
    ).rejects.toThrow('What you wrote didn’t arrive whole.')
  })

  it('writes nothing when a file isn’t here any more', async () => {
    const there = engine()
    const gone = { ...file('a.txt'), file: undefined }
    await expect(
      carryDraft(draft({ attachments: [gone] }), there.call),
    ).rejects.toThrow('a.txt can’t come along. Remove it first.')
    expect(there.calls).toHaveLength(0)
  })

  it('never writes into, or removes, a chat that has started', async () => {
    const meta = { session_id: 's-1', message_count: 2 }
    const there = engine({
      'session::ensure': () => ({ meta, created: false }),
    })
    await expect(carryDraft(draft(), there.call)).rejects.toThrow(
      'That chat has started already.',
    )
    expect(there.calls.at(-1)?.[0]).toBe('session::ensure')
  })

  it('opens over there on the chat it wrote, also when it is written twice', async () => {
    const there = engine()
    const carry = carryChat(
      () => written,
      () => {},
    )
    await carry.write(there.call)
    await carry.write(there.call)
    expect([...there.chats.keys()]).toEqual([carriedChatId(carry.hash)])
    await carry.undo(there.call)
    expect(there.chats.size).toBe(0)
  })

  it('takes what is in the box each time, and notices what was added', async () => {
    const there = engine()
    let now = { ...written, attachments: [file('a.txt')] }
    const left = vi.fn()
    const carry = carryChat(() => now, left)
    await carry.write(there.call)
    expect(carry.changed()).toBe(false)
    now = { ...now, attachments: [file('a.txt'), file('b.txt')] }
    expect(carry.changed()).toBe(true)
    carry.left()
    expect(left).not.toHaveBeenCalled()
    now = { ...now, text: 'more words' }
    await carry.write(there.call)
    expect(carry.changed()).toBe(false)
    expect([...there.chats.values()][0].draft).toBe('more words')
    carry.left()
    expect(left).toHaveBeenCalledWith('more words')
  })

  it('still knows an earlier try whose take-back failed', async () => {
    const there = engine()
    let now = { ...written, attachments: [file('a.txt')] }
    const carry = carryChat(
      () => now,
      () => {},
    )
    await carry.write(there.call)
    // Not taken back; the next try ends before it writes anything.
    now = { ...written, text: 'other words', attachments: [] }
    const down = vi.fn(async () => {
      throw new Error('closed')
    })
    await expect(carry.write(down)).rejects.toThrow('closed')
    await carry.undo(there.call)
    expect(there.chats.size).toBe(0)
  })

  it('leaves what somebody changed over there meanwhile', async () => {
    const there = engine()
    const carry = carryChat(
      () => written,
      () => {},
    )
    await carry.write(there.call)
    const [chat] = there.chats.values()
    chat.draft = 'some words, and theirs'
    await carry.undo(there.call)
    expect(there.chats.size).toBe(1)
  })

  it('never takes a slow answer for an engine without harnesses', async () => {
    const there = engine({
      'harness::harnesses::list': () => {
        throw new Error('timed out')
      },
    })
    await expect(
      carryDraft(draft({ harness: 'codex' }), there.call),
    ).rejects.toThrow('timed out')
    expect(created(there)).toBeUndefined()
  })

  it('takes words to a session-manager from before parked files', async () => {
    const old = { 'session::set-draft': () => ({ draft: 'some words' }) }
    await carryDraft(draft(), engine(old).call)
    await expect(
      carryDraft(draft({ attachments: [file('a.txt')] }), engine(old).call),
    ).rejects.toThrow('What you wrote didn’t arrive whole.')
  })

  it.each([
    '',
    '#/carried-chat/',
    '#/carried-chat/a/b',
    '#/chat',
    '#/chat/x',
    '#/traces',
  ])('finds no chat in %j', (hash) => expect(carriedChatId(hash)).toBeNull())
})
