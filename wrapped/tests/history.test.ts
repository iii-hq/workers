import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { buildHistory, isOfYear } from '../src/history.ts'
import { answered, at, chat, HOUR, MINUTE, sent, typed, woke } from './made-up.ts'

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

test('a prompt nobody answered yet belongs to the chat’s last model', () => {
  const { prompts, models } = history(chat('a', [typed(T), answered(T + 1, 'gpt-6-astra'), typed(T + 9)]))
  assert.deepEqual(
    prompts.map(({ family, m }) => [family, models[m!]?.name]),
    [
      ['gpt', 'GPT-6 Astra'],
      ['gpt', 'GPT-6 Astra'],
    ],
  )
})

test('only what a person typed is a prompt', () => {
  // The senders' own tests hold them to the same lines.
  const contract = JSON.parse(
    readFileSync(new URL('../../harness/contracts/typed-messages.json', import.meta.url), 'utf8'),
  ) as Record<'typed' | 'not_typed', { entry_id: string }[]>
  const from = (lines: { entry_id: string }[], start: number) =>
    lines.map(({ entry_id }, n) => ({ entry_id, message: { role: 'user', timestamp: start + n * MINUTE } }))
  const people = from(contract.typed, T + HOUR)
  assert.ok(people.length > 0 && contract.not_typed.length > 0)
  const { prompts, turns } = history(
    chat('a', [
      typed(T),
      answered(T + 1),
      ...from(contract.not_typed, T + 5),
      sent(T + 20),
      answered(T + 30),
      ...people,
    ]),
  )
  assert.deepEqual(
    prompts.map((prompt) => prompt.at),
    [T, ...people.map(({ message }) => message.timestamp)],
  )
  // The agent still worked on what an observer sent it.
  assert.equal(turns.length, 2)
})

test('messages that waited in the queue are one agent after the other', () => {
  const { turns } = history(
    chat('a', [
      typed(T),
      answered(T + 60 * MINUTE),
      typed(T + 10 * MINUTE),
      answered(T + 75 * MINUTE),
      typed(T + 11 * MINUTE),
      answered(T + 90 * MINUTE),
    ]),
  )
  assert.deepEqual(
    turns.map(([, from, until]) => [(from - T) / MINUTE, (until - T) / MINUTE]),
    [
      [0, 60],
      [60, 75],
      [75, 90],
    ],
  )
})

test('an agent does not work between its answer and the moment it wakes itself', () => {
  const { turns, prompts } = history(
    chat('a', [typed(T), answered(T + 5 * MINUTE), woke(T + 170 * MINUTE), answered(T + 171 * MINUTE)]),
  )
  assert.equal(prompts.length, 1)
  assert.deepEqual(
    turns.map(([, from, until]) => (until - from) / MINUTE),
    [5, 1],
  )
})

test('a message with a clock that runs behind is still the first of its chat', () => {
  assert.equal(history(chat('a', [typed(T - HOUR), answered(T)], { created_at: T })).prompts.length, 1)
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
  const copied = [
    { ...typed(T), entry_id: 'e_copy-1' },
    { ...answered(T + HOUR - 1, 'gpt-6-astra', 5), entry_id: 'e_copy-2' },
  ]
  // The clock of the browser that sent this runs behind.
  const own = [typed(T + HOUR - MINUTE), answered(T + HOUR + 1, 'gpt-6-astra', 1)]
  for (const origin of [{ forked_from: 'a' }, { metadata: { imported_at: T + HOUR } }]) {
    const { prompts, spend } = history(chat('b', [...copied, ...own], { created_at: T + HOUR, ...origin }))
    assert.equal(prompts.length, 1)
    assert.deepEqual(
      spend.map(({ usd }) => usd),
      [1],
    )
  }
})

test('a sub-agent’s chat that a person forked is the person’s own', () => {
  const { prompts, tasks } = history(
    chat('b', [typed(T), answered(T + 1)], { forked_from: 'a', metadata: { parent_session_id: 'p' } }),
  )
  assert.deepEqual([prompts.length, tasks.length], [1, 0])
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
