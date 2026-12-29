import { expect, it } from 'vitest'
import { modelsUsedLast } from './top-models'

const chat = (model: string | null, updatedAt: number, over = {}) => ({
  model,
  updatedAt,
  ...over,
})

it('takes the models of the person’s own chats, the last one first, each once', () => {
  expect(
    modelsUsedLast([
      chat('a::1', 10),
      chat('a::2', 30),
      chat('a::1', 20),
      chat('a::1', 5, { harness: 'acp-codex' }),
      chat(null, 90),
      chat('a::draft', 80, { draft: true }),
      chat('a::run', 70, { kind: 'automation' }),
    ]),
  ).toEqual([
    { instanceId: 'iii', model: 'a::2' },
    { instanceId: 'iii', model: 'a::1' },
    { instanceId: 'acp-codex', model: 'a::1' },
  ])
})
