import { expect, it } from 'vitest'
import type { ModelPickerItem } from './picker-rows'
import { modelsUsedLast, newestOfEach, topModels } from './top-models'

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

it('knows the newest of each line of models by its name, in any order', () => {
  const names = [
    'GPT-6.2 Astra',
    'GPT-6 Luna',
    'GPT-6.3 Astra',
    'Claude 4.6 Opus',
    'Opus 4.10',
    'Claude Opus 5.6',
    'Claude Opus 5',
    'Opus 4.9',
    'GPT-6.3 Astra 2026-04-23',
    'GPT-6 Luna (20260423)',
    'Automatic',
  ]
  expect(
    newestOfEach(names.map((name) => ({ name }))).map(({ name }) => name),
  ).toEqual([
    'GPT-6 Luna',
    'GPT-6.3 Astra',
    'Opus 4.10',
    'Claude Opus 5.6',
    'Automatic',
  ])
})

it('starts with both rows of a model that two providers serve', () => {
  const rows = [
    { name: 'Astra 6.3', slug: 'one::astra' },
    { name: 'Astra 6.3', slug: 'two::astra' },
    { name: 'Astra 6.2', slug: 'two::astra-old' },
  ]
  expect(newestOfEach(rows).map(({ slug }) => slug)).toEqual([
    'one::astra',
    'two::astra',
  ])
})

it('starts with the automatic choice, then every star or as many as a look wants', () => {
  const item = (slug: string, isFixed = false) =>
    ({ instanceId: 'iii', slug, name: slug, isFixed }) as ModelPickerItem
  const slugs = Array.from({ length: 12 }, (_, n) => `m${n}`)
  const models = [...slugs.map((slug) => item(slug)), item(':automatic', true)]
  const stars = new Set(slugs.slice(0, 9).map((slug) => `iii:${slug}`))
  const top = (limit?: number) =>
    topModels(models, stars, [], () => true, {
      short: 5,
      first: 5,
      stars: limit,
    })?.map(({ slug }) => slug)
  expect(top()).toEqual([':automatic', ...slugs.slice(0, 9)])
  expect(top(5)).toEqual([':automatic', ...slugs.slice(0, 5)])
})
