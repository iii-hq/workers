import { describe, expect, it } from 'vitest'
import { EMPTY, follow, give, isOwn, keepWritten, openDraft, type, writtenIn } from './answer-box'
import type { ThreadMessage } from './types'

const said = (role: string, text: string): ThreadMessage => ({ id: text, role, text, at: 1 })
const thread = (over: Partial<Parameters<typeof openDraft>[0]> = {}) => ({ item_id: 'i1', draft_state: 'ready', draft: 'Yes, at 6.', messages: [said('contact', 'Does the shop open today?')], ...over })

describe('the draft the box opens with', () => {
  it('is the one of the message that waits', () => {
    expect(openDraft(thread())).toBe('Yes, at 6.')
    expect(openDraft(thread({ draft_state: 'preparing' }))).toBeNull()
    expect(openDraft(thread({ item_id: null }))).toBeNull()
  })
  it('is never one that was sent, nor one of a question that was answered', () => {
    const answered = [said('contact', 'Does the shop open today?'), said('person', 'Yes, at 6. ')]
    expect(openDraft(thread({ messages: answered }))).toBeNull()
    expect(openDraft(thread({ messages: [...answered, said('contact', 'And is the shipping note live?')] }))).toBeNull()
    expect(openDraft(thread({ messages: [said('contact', 'Does it open?'), said('agent', 'It does.')] }))).toBeNull()
  })
})

describe('the box has one text', () => {
  it('a suggestion takes the place of another, and of a draft', () => {
    expect(give("Not yet, it isn't live.", false).text).toBe("Not yet, it isn't live.")
    expect(isOwn(give('Yes, at 6.', true))).toBe(false)
  })
  it('what the person wrote or edited is theirs, until they empty the box', () => {
    expect(isOwn(type(EMPTY, 'Let me check'))).toBe(true)
    expect(isOwn(type(give('Yes, at 6.', true), 'Yes, at 7.'))).toBe(true)
    expect(isOwn(type(type(EMPTY, 'Let me check'), ''))).toBe(false)
    expect(isOwn(type(EMPTY, '  '))).toBe(false)
  })
})

describe('the box follows the draft', () => {
  const draft = give('Yes, at 6.', true)
  it('empties when a new message or an answer spends it', () => {
    expect(follow(draft, 'Yes, at 6.', null)).toEqual(EMPTY)
  })
  it('shows a new one, over an empty box or the draft of before', () => {
    expect(follow(EMPTY, null, 'It is live.')).toEqual(give('It is live.', true))
    expect(follow(draft, 'Yes, at 6.', 'It is live.')).toEqual(give('It is live.', true))
  })
  it('leaves alone what the person wrote, edited or chose', () => {
    const edited = type(draft, 'Yes, at 7.')
    const chosen = give("Not yet, it isn't live.", false)
    for (const next of [null, 'It is live.']) for (const box of [type(EMPTY, 'Let me check'), edited, chosen]) expect(follow(box, 'Yes, at 6.', next)).toBe(box)
  })
})

describe('coming back to a conversation', () => {
  it('finds what the person wrote there, and nothing that was put there for them', () => {
    keepWritten('t1', type(EMPTY, 'Let me check'))
    keepWritten('t2', give('Yes, at 6.', true))
    expect(writtenIn('t1').text).toBe('Let me check')
    expect(writtenIn('t2')).toEqual(EMPTY)
    keepWritten('t1', EMPTY)
    expect(writtenIn('t1')).toEqual(EMPTY)
  })
})
