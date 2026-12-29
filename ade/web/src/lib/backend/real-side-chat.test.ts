import { describe, expect, it } from 'vitest'
import { buildLockedSendRequest } from './real'

describe('the send of an engine side chat', () => {
  it('names the provider the person let read the conversation, and nothing else', () => {
    const plain = buildLockedSendRequest('Why five?', 's_side', 'm_1')
    expect(plain.options).toEqual({
      metadata: { session_id: 's_side', message_id: 'm_1' },
    })
    const agreed = buildLockedSendRequest('Why five?', 's_side', 'm_1', {
      sideChatLocked: true,
      sideChatAgreed: 'openai',
    })
    expect(agreed.options).toEqual({
      ...plain.options,
      consult: { agreed: 'openai' },
    })
    expect(agreed).not.toHaveProperty('model')
  })
})
