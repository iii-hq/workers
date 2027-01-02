import { expect, it } from 'vitest'
import { chatOriginDescription, resolveChatOrigin } from './chat-origin'

const started_by = { kind: 'session', session_id: 'starter', name: 'Plan' }

// Prevents: a fork of a sub-agent, whose metadata is a copy, standing under
// the sub-agent's parent instead of under the chat it was forked from.
it('takes the chat it is a copy of before the links that were copied', () => {
  expect(
    resolveChatOrigin({
      id: 'a',
      parentId: 'parent',
      forkedFrom: 'source',
      sessionMetadata: { started_by },
    }),
  ).toEqual({ kind: 'fork', sessionId: 'source' })
  expect(
    resolveChatOrigin({
      id: 'a',
      forkedFrom: 'main',
      sessionMetadata: { side_chat_of: 'main', started_by },
    }),
  ).toEqual({ kind: 'side-chat', sessionId: 'main' })
})

it('else takes the sub-agent’s parent, then the chat that started it', () => {
  expect(
    resolveChatOrigin({
      id: 'a',
      parentId: 'parent',
      sessionMetadata: { started_by },
    }),
  ).toEqual({ kind: 'parent', sessionId: 'parent' })
  expect(
    resolveChatOrigin({ id: 'a', sessionMetadata: { started_by } }),
  ).toEqual({ kind: 'launched', sessionId: 'starter', title: 'Plan' })
})

// Prevents: a crumb to nowhere, or to the chat itself.
it('is nothing for a chat no other one led to', () => {
  expect(resolveChatOrigin({ id: 'a' })).toBeNull()
  expect(resolveChatOrigin({ id: 'a', forkedFrom: 'a' })).toBeNull()
  expect(
    resolveChatOrigin({
      id: 'a',
      sessionMetadata: { started_by: { kind: 'schedule', name: 'Morning' } },
    }),
  ).toBeNull()
})

it('says how the two belong together', () => {
  expect(chatOriginDescription('parent', 'Plan')).toBe('Open parent chat: Plan')
  expect(chatOriginDescription('side-chat', 'Plan')).toBe(
    'Open parent chat: Plan',
  )
  expect(chatOriginDescription('fork', 'Plan')).toBe('Forked from Plan')
  expect(chatOriginDescription('launched', 'Plan')).toBe('Started by Plan')
})
