import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Ajv } from 'ajv'
import { REQUEST, RESPONSE } from '../src/schema.ts'
import { createWrapped } from '../src/wrapped.ts'
import { answered, at, chat, HOUR, madeUpYear, typed } from './made-up.ts'

const check = new Ajv({ strict: true, allowUnionTypes: true }).compile(RESPONSE)

const countOf = (chats: ReturnType<typeof chat>[]) =>
  createWrapped(
    async (id, payload) =>
      id === 'session::list'
        ? { sessions: chats.map(({ session }) => session).sort((a, b) => b.updated_at - a.updated_at) }
        : { messages: chats.find(({ session }) => session.session_id === payload.session_id)?.entries },
    () => at('2026-12-26T12:00:00Z'),
  )({ time_zone: 'Europe/Zurich' })

test('the registered request refuses what the worker refuses', () => {
  const takes = new Ajv({ strict: true }).compile(REQUEST)
  assert.ok(takes({ year: 2026, time_zone: 'Europe/Zurich', _caller_worker_id: 'w1' }))
  assert.ok(!takes({ timezone: 'Europe/Zurich' }))
})

test('what the worker answers is what it registered', async () => {
  const start = at('2026-05-04T08:00:00Z')
  // Prompted mostly on one family, paid mostly for another.
  const contrast = Array.from({ length: 30 }, (_, n) =>
    n < 20
      ? chat(`c${n}`, [typed(start + n * HOUR), answered(start + n * HOUR + 9, 'gpt-6-astra', 0.1)])
      : chat(`c${n}`, [typed(start + n * HOUR), answered(start + n * HOUR + 9, 'claude-opus-5-6', 5)]),
  )
  const answers = await Promise.all([countOf([]), countOf(contrast), countOf(madeUpYear(2026))])
  assert.ok(answers[1].report.spend?.contrast)
  for (const answer of answers) assert.ok(check(answer), JSON.stringify(check.errors))
  // Every optional part the contract knows, however deep, is in one of the answers: none is only written down.
  const unseen = new Set<string>()
  walk(RESPONSE, answers, '', unseen)
  assert.deepEqual([...unseen], [])
})

type Schema = { properties?: Record<string, Schema>; required?: string[]; items?: Schema }

function walk(schema: Schema, values: readonly any[], path: string, unseen: Set<string>) {
  for (const [name, inner] of Object.entries(schema.properties ?? {})) {
    const found = values.flatMap((value) => (value?.[name] === undefined ? [] : [value[name]]))
    if (found.length === 0) unseen.add(`${path}.${name}`)
    else walk(inner, found, `${path}.${name}`, unseen)
  }
  if (schema.items) walk(schema.items, values.flat(), `${path}[]`, unseen)
}
