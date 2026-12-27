// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { emptyConversation } from '@/hooks/use-conversations'
import type { Conversation } from '@/types/chat'
import { beginChatStart } from './chat-start'
import { listedRows, startingKey } from './starting-rows'

describe('starting chats in the list', () => {
  const chat = (over: Partial<Conversation> = {}): Conversation => ({
    ...emptyConversation('a::one', 'high'),
    ...over,
  })

  it('lists a draft from the moment it starts until it is one again', () => {
    const draft = chat()
    const other = chat({ draft: false })
    expect(listedRows([draft, other])).toEqual([other])
    const begun = beginChatStart(draft.id)
    expect(startingKey([draft, other])).toBe(draft.id)
    expect(listedRows([draft, other])).toEqual([
      { ...draft, status: 'working' },
      other,
    ])
    begun?.end()
    expect(listedRows([draft, other])).toEqual([other])
  })
})
