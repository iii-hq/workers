import assert from 'node:assert/strict'
import { test } from 'node:test'
import { buildHistory, isOfYear } from '../src/history.ts'
import { answered, at, chat, HOUR, MINUTE, sent, typed } from './made-up.ts'

const FROM = at('2026-01-01T00:00:00Z')
const UNTIL = at('2027-01-01T00:00:00Z')
const T = at('2026-05-04T10:00:00Z')
const history = (...chats: ReturnType<typeof chat>[]) => buildHistory(chats, FROM, UNTIL)

test('a prompt belongs to the model that answered it', () => {
  const { prompts, models } = history(
    chat('a', [typed(T), answered(T + 1, 'gpt-6-astra'), typed(T + 9), answered(T + 10)]),
  )
  assert.deepEqual(
    prompts.map(({ family, m }) => [family, models[m!]?.name]),
    [
      ['gpt', 'GPT-6 Astra'],
      ['claude', 'Opus 5.6'],
    ],
  )
})

test('only what a person typed is a prompt', () => {
  const card = { entry_id: 'e_idem_ask~3Aq1', message: { role: 'user', timestamp: T + 5 } }
  const { prompts, turns } = history(chat('a', [typed(T), answered(T + 1), card, sent(T + 7), answered(T + 9)]))
  assert.equal(prompts.length, 1)
  // The agent still worked on what an observer sent it.
  assert.equal(turns.length, 2)
})

test('a model that is not public is counted without a name', () => {
  const { prompts, models, spend } = history(chat('a', [typed(T), answered(T + 1, 'claude-secret-9', 3)]))
  assert.deepEqual(models, [])
  assert.equal(prompts[0]?.family, 'claude')
  assert.equal(prompts[0]?.m, undefined)
  assert.equal(spend[0]?.usd, 3)
  assert.ok(!JSON.stringify({ prompts, models, spend }).includes('secret'))
})

test('a copied or imported past is not counted twice', () => {
  const { prompts } = history(
    chat('fork', [typed(T), answered(T + 1), typed(T + HOUR), answered(T + HOUR + 1)], { created_at: T + HOUR }),
  )
  assert.deepEqual(
    prompts.map((prompt) => prompt.at),
    [T + HOUR],
  )
})

test('what happened outside the year is not counted', () => {
  const { prompts, settled } = history(
    chat('a', [typed(FROM - 1), answered(FROM - 1), typed(FROM), answered(FROM + 1), typed(UNTIL)], {
      metadata: { archived_at: UNTIL },
    }),
  )
  assert.equal(prompts.length, 1)
  assert.equal(settled.length, 0)
})

test('a sub-agent is a task from the model that started it', () => {
  const { tasks, models, prompts } = history(
    chat('child', [sent(T + 5 * MINUTE), answered(T + 9 * MINUTE, 'gpt-6-luna')], {
      metadata: { parent_session_id: 'parent' },
    }),
    chat('parent', [typed(T), answered(T + 1), typed(T + HOUR), answered(T + HOUR + 1, 'gpt-6-astra')]),
  )
  assert.equal(prompts.length, 2)
  assert.deepEqual(
    tasks.map(({ from, to }) => [models[from!]?.name, models[to!]?.name]),
    [['Opus 5.6', 'GPT-6 Luna']],
  )
})

test('automations and test runs are no part of a person’s year', () => {
  const { session } = chat('a', [typed(T)])
  assert.ok(isOfYear(session, FROM, UNTIL))
  assert.ok(!isOfYear({ ...session, kind: 'automation' }, FROM, UNTIL))
  assert.ok(!isOfYear({ ...session, created_at: UNTIL }, FROM, UNTIL))
  assert.ok(!isOfYear({ ...session, updated_at: FROM - 1 }, FROM, UNTIL))
})
