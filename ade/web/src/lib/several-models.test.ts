import { expect, it } from 'vitest'
import { emptyConversation } from '@/hooks/use-conversations'
import {
  chatsFor,
  type ModelChoice,
  setSeveralModels,
  severalModels,
  toggleModel,
  withOwn,
} from './several-models'

const one: ModelChoice = {
  harness: 'iii',
  model: 'a::one',
  thinkingLevel: 'high',
  modelOptions: [{ id: 'window', value: '1m' }],
}
const two: ModelChoice = {
  harness: 'acp-made',
  model: 'acp-made::two',
  thinkingLevel: 'default',
}

it('adds a model, and takes it out again', () => {
  expect(toggleModel([one], two)).toEqual([one, two])
  expect(toggleModel([one, two], { ...one, thinkingLevel: 'low' })).toEqual([
    two,
  ])
})

it('is kept for each chat, and one model alone is not several', () => {
  setSeveralModels('c1', [one, two])
  expect(severalModels('c1')).toEqual([one, two])
  expect(severalModels('c2')).toBeNull()
  setSeveralModels('c1', [one])
  expect(severalModels('c1')).toBeNull()
})

it('gives every chat its own harness, model and options, and the rest of the chat', () => {
  const agentProfile = { id: 'reviewer', name: 'Reviewer' } as never
  const chat = {
    ...emptyConversation('a::one', 'low', undefined, 'fast'),
    harness: 'iii',
    workingDir: '/w/acme',
    projectId: 'prj_a',
    agentProfile,
    modelOptions: [{ id: 'window', value: '1m' }],
  }
  const [first, second] = chatsFor(chat, [one, two], (id) => id === 'iii')
  expect(new Set([chat.id, first.id, second.id]).size).toBe(3)
  expect(first).toMatchObject({ ...one, workingDir: '/w/acme', agentProfile })
  expect(second).toMatchObject({ ...two, projectId: 'prj_a' })
  // Neither the other model's options nor a profile its harness refuses.
  expect(second.modelOptions).toBeUndefined()
  expect(second.speed).toBeUndefined()
  expect(second.agentProfile).toBeUndefined()
})

it('takes the chat’s own model as it is set now', () => {
  const now = { ...one, thinkingLevel: 'low', modelOptions: undefined }
  expect(withOwn([one, two], now)).toEqual([now, two])
})
