import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Ajv } from 'ajv'
import { RESPONSE } from '../src/schema.ts'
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
  // Every part the contract knows is in the full year, so none is only written down.
  const { properties, required } = RESPONSE.properties.report as { properties: object; required: string[] }
  const optional = Object.keys(properties).filter((name) => !required.includes(name))
  for (const part of optional) assert.ok(part in answers[2].report, part)
})
