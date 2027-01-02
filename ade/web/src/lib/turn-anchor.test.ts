import { describe, expect, it } from 'vitest'
import type { Message } from '@/types/chat'
import { entryAnchorMessageId, turnAnchorMessageId } from './turn-anchor'

function user(id: string): Message {
  return { id, role: 'user', content: 'hi', createdAt: 1 }
}

function assistant(id: string): Message {
  return { id, role: 'assistant', content: 'ok', createdAt: 2 }
}

function notice(id: string): Message {
  return { id, role: 'system', content: 'note', createdAt: 2 }
}

describe('turnAnchorMessageId', () => {
  it('lands on the user row that started the turn', () => {
    const messages = [
      user('e_idem_msg-1'),
      assistant('e_t_aaa_0_assistant'),
      user('e_idem_msg-2'),
      assistant('e_t_bbb_0_assistant'),
    ]
    expect(turnAnchorMessageId(messages, 't_bbb')).toBe('e_idem_msg-2')
    expect(turnAnchorMessageId(messages, 't_aaa')).toBe('e_idem_msg-1')
  })

  it('skips local-only notices between the user row and the turn', () => {
    const messages = [
      user('e_idem_msg-1'),
      notice('local-uid-notice'),
      assistant('e_t_aaa_0_assistant'),
    ]
    expect(turnAnchorMessageId(messages, 't_aaa')).toBe('e_idem_msg-1')
  })

  it('stops the backward walk at another durable entry', () => {
    const messages = [
      user('e_idem_msg-1'),
      notice('e_t_aaa_stopped'),
      assistant('e_t_bbb_0_assistant'),
    ]
    // msg-1 belongs to turn aaa's exchange — land on turn bbb itself.
    expect(turnAnchorMessageId(messages, 't_bbb')).toBe('e_t_bbb_0_assistant')
  })

  it('skips a /compact sent while the turn generated, and its rows', () => {
    const command: Message = {
      id: 'e_idem_msg-2',
      role: 'user',
      content: '/compact',
      createdAt: 2,
      command: true,
    }
    // U, C, A: the turn's user row, not the command.
    expect(
      turnAnchorMessageId(
        [user('e_idem_msg-1'), command, assistant('e_t_aaa_0_assistant')],
        't_aaa',
      ),
    ).toBe('e_idem_msg-1')
    // With the compaction's start notice and marker between them.
    expect(
      turnAnchorMessageId(
        [
          user('e_idem_msg-1'),
          command,
          notice('e_cmp_a0bf_started'),
          notice('e_cmp_a0bf_outcome'),
          assistant('e_t_aaa_0_assistant'),
        ],
        't_aaa',
      ),
    ).toBe('e_idem_msg-1')
    // A turn with no user row of its own still lands on itself.
    expect(
      turnAnchorMessageId(
        [
          user('e_idem_msg-1'),
          assistant('e_t_aaa_0_assistant'),
          command,
          assistant('e_t_bbb_0_assistant'),
        ],
        't_bbb',
      ),
    ).toBe('e_t_bbb_0_assistant')
  })

  it('falls back to the turn entry when no user row precedes it', () => {
    const messages = [assistant('e_t_aaa_0_assistant')]
    expect(turnAnchorMessageId(messages, 't_aaa')).toBe('e_t_aaa_0_assistant')
  })

  it('returns null for an unknown turn or empty turn id', () => {
    const messages = [user('e_idem_msg-1'), assistant('e_t_aaa_0_assistant')]
    expect(turnAnchorMessageId(messages, 't_zzz')).toBeNull()
    expect(turnAnchorMessageId(messages, '')).toBeNull()
  })

  it('matches the turn id exactly, never a longer id sharing the prefix', () => {
    const messages = [assistant('e_t_aaab_0_assistant')]
    expect(turnAnchorMessageId(messages, 't_aaa')).toBeNull()
  })
})

describe('entryAnchorMessageId', () => {
  const call: Message = {
    id: 'e_t_ebf9_0_assistant:1',
    role: 'function-call',
    functionId: 'web::fetch',
    input: { url: 'https://nodejs.org/en/about/previous-releases' },
    output: { ok: true },
    functionCallId: 'toolu_f866',
    resultEntryId: 'e_t_ebf9_toolu_f866',
    createdAt: 3,
  }
  const messages = [
    user('e_idem_msg-1'),
    { ...assistant('e_t_ebf9_0_assistant:0') },
    call,
    assistant('e_t_ebf9_1_assistant:0'),
  ]

  it("lands on the entry's first row", () => {
    expect(entryAnchorMessageId(messages, 'e_t_ebf9_0_assistant')).toBe(
      'e_t_ebf9_0_assistant:0',
    )
    expect(entryAnchorMessageId(messages, 'e_idem_msg-1')).toBe('e_idem_msg-1')
  })

  it('lands a function result on the call row it was folded into', () => {
    // A fetched link's entry_id names the call's result (W3.4).
    expect(entryAnchorMessageId(messages, 'e_t_ebf9_toolu_f866')).toBe(
      'e_t_ebf9_0_assistant:1',
    )
  })

  it('finds nothing for an entry no loaded row holds', () => {
    expect(entryAnchorMessageId(messages, 'e_t_zzz_0_assistant')).toBeNull()
    expect(entryAnchorMessageId(messages, '')).toBeNull()
  })

  it('lands on the one text that is meant, or on the first when it is gone', () => {
    const texts = ['e1:1', 'e1:3'].map(
      (id): Message => ({ id, role: 'assistant', content: id, createdAt: 0 }),
    )
    const land = (id: string, content: string) =>
      entryAnchorMessageId(texts, 'e1', { id, content })
    expect(land('e1:3', 'e1:3')).toBe('e1:3')
    // Its number is another text's now.
    expect(land('e1:1', 'e1:3')).toBe('e1:3')
    expect(land('e1:3', 'gone')).toBe('e1:1')
  })
})
