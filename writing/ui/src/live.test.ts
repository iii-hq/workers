import type { ExtensionIii } from '@iii-dev/console-ui'
import { expect, it } from 'vitest'
import { find } from './live'

/** An engine that answers these functions and no other. */
function engine(answers: Record<string, unknown>) {
  const call = async (id: string) => {
    if (id in answers) return answers[id]
    throw { code: 'function_not_found', message: `${id} not found` }
  }
  return { call } as unknown as Pick<ExtensionIii, 'call'>
}

it('reads models as the worker names them', async () => {
  const found = await find(
    engine({
      'writing::kinds': { kinds: [], refused: [], automatic_model: 'openai::gpt-6-luna', complete: true },
      'router::models::list': { models: [{ id: 'gpt-6-luna', provider: 'openai', display_name: 'GPT-6 Luna' }] },
    }),
  )
  expect(found.automaticModel).toBe('openai::gpt-6-luna')
  expect(found.models.list).toMatchObject([{ id: 'openai::gpt-6-luna', label: 'GPT-6 Luna' }])
  expect(found.models.error).toBeNull()
})

it('has no projects without a harness, or with an older one', async () => {
  expect((await find(engine({}))).projects).toBeNull()
  const old = { projects: [{ path: '/work/atlas', name: 'atlas' }] }
  expect((await find(engine({ 'harness::projects::list': old }))).projects).toBeNull()
  const projects = [{ id: 'p1', name: 'Atlas' }]
  const now = await find(engine({ 'harness::projects::list': { version: 2, projects } }))
  expect(now.projects?.list).toEqual(projects)
})

it('says what could not be read', async () => {
  const found = await find(engine({}))
  expect(found.kinds.error).toContain('not found')
  expect(found.models.error).toContain('not found')
  const old = { kinds: [{ id: 'commit', running: false }], refused: [], automatic_model: 'a::b', complete: false }
  const silent = await find(engine({ 'writing::kinds': old }))
  expect(silent.kinds).toMatchObject({ list: [], error: expect.stringContaining('did not list') })
  expect(silent.automaticModel).toBe('a::b')
})

it('says of a kind that is not there whether its description is wrong', async () => {
  const kinds = [
    { id: 'commit', running: true },
    { id: 'email', running: false },
    { id: 'note', running: false },
  ]
  const refused = [
    { id: 'commit', problem: 'ide::draft already brings this kind' },
    { id: 'email', problem: 'unknown field `max_char`' },
    { id: null, problem: 'missing field `id`' },
  ]
  const found = await find(engine({ 'writing::kinds': { kinds, refused, automatic_model: null, complete: true } }))
  expect(found.kinds.list.map((kind) => kind.refused)).toEqual([undefined, 'unknown field `max_char`', undefined])
})
