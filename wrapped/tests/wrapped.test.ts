import assert from 'node:assert/strict'
import { test } from 'node:test'
import { familyOf, publicName } from '../src/models.ts'
import { createWrapped } from '../src/wrapped.ts'
import { currentYear, knownTimeZone, yearBounds } from '../src/year.ts'
import { answered, at, chat, HOUR, typed, woke } from './made-up.ts'

const NOW = at('2026-12-26T12:00:00Z')

/** A session store with pages of two. */
function store(chats: ReturnType<typeof chat>[], broken: string[] = [], meanwhile?: (calls: number) => void) {
  const calls: { id: string; payload: Record<string, any> }[] = []
  const page = <T>(list: T[], cursor?: string) => {
    const start = Number(cursor ?? 0)
    return { list: list.slice(start, start + 2), next_cursor: start + 2 < list.length ? String(start + 2) : undefined }
  }
  const call = async (id: string, payload: Record<string, any>) => {
    calls.push({ id, payload })
    meanwhile?.(calls.length)
    if (id === 'session::list') {
      const newest = chats.map(({ session }) => session).sort((a, b) => b.updated_at - a.updated_at)
      const { list, next_cursor } = page(newest, payload.cursor)
      return { sessions: list, next_cursor }
    }
    assert.equal(id, 'session::messages')
    if (broken.includes(payload.session_id)) throw new Error('gone at "a sentence"')
    const found = chats.find(({ session }) => session.session_id === payload.session_id)
    const asked = (found?.entries ?? []).filter(({ message }) => payload.roles.includes(message?.role))
    const { list, next_cursor } = page(asked, payload.cursor)
    return { messages: list, next_cursor }
  }
  return { call, calls }
}

const prompts = (id: string, start: number, count: number) =>
  chat(id, Array.from({ length: count }, (_, n) => [typed(start + n * HOUR), answered(start + n * HOUR + 1)]).flat())

test('reads every page of the year, and never asks for text', async () => {
  const { call, calls } = store([
    prompts('a', at('2026-03-01T08:00:00Z'), 5),
    prompts('b', at('2026-04-01T08:00:00Z'), 3),
    prompts('c', at('2026-05-01T08:00:00Z'), 1),
    prompts('old', at('2025-03-01T08:00:00Z'), 9),
    prompts('older', at('2025-02-01T08:00:00Z'), 9),
    prompts('oldest', at('2025-01-01T08:00:00Z'), 9),
  ])
  const { report } = await createWrapped(call, () => NOW)({})
  assert.equal(report.year, 2026)
  assert.equal(report.prompts, 9)
  const messages = calls.filter(({ id }) => id === 'session::messages')
  assert.ok(messages.every(({ payload }) => payload.content === 'usage'))
  assert.deepEqual([...new Set(messages.map(({ payload }) => payload.session_id))].sort(), ['a', 'b', 'c'])
  // The list is not read to its end once it is past the year.
  assert.deepEqual(
    calls.filter(({ id }) => id === 'session::list').map(({ payload }) => [payload.cursor, payload.kinds]),
    [
      [undefined, ['user']],
      ['2', ['user']],
      // Once more from the front, for a chat that moved there meanwhile.
      [undefined, ['user']],
    ],
  )
})

test('a chat that did not change is not read again', async () => {
  const a = prompts('a', at('2026-03-01T08:00:00Z'), 1)
  const b = prompts('b', at('2026-04-01T08:00:00Z'), 1)
  const { call, calls } = store([a, b])
  const wrapped = createWrapped(call, () => NOW)
  await wrapped({})
  a.session.updated_at += 1
  calls.length = 0
  await wrapped({})
  assert.deepEqual(
    calls.filter(({ id }) => id === 'session::messages').map(({ payload }) => payload.session_id),
    ['a'],
  )
})

test('a chat that cannot be read is said to be missing', async () => {
  const chats = [prompts('a', at('2026-03-01T08:00:00Z'), 2), prompts('b', at('2026-04-01T08:00:00Z'), 1)]
  const { report, unread_chats } = await createWrapped(store(chats, ['b']).call, () => NOW)({})
  assert.deepEqual([report.prompts, unread_chats], [2, 1])
  await assert.rejects(createWrapped(store(chats, ['a', 'b']).call, () => NOW)({}), /No chat of this year/)
})

test('a chat that moves to the front while the list is read is found', async () => {
  const chats = [1, 2, 3, 4].map((month) => prompts(`c${month}`, at(`2026-0${month}-01T08:00:00Z`), 1))
  const { call } = store(chats, [], (calls) => {
    // Between the first page and the second, the oldest chat goes on.
    if (calls === 2) chats[0]!.session.updated_at = NOW
  })
  assert.equal((await createWrapped(call, () => NOW)({})).report.prompts, 4)
})

test('asks for the moments an agent woke itself', async () => {
  const start = at('2026-03-01T08:00:00Z')
  const day = Array.from({ length: 20 }, (_, n) =>
    chat(`c${n}`, [typed(start + n), answered(start + HOUR), woke(start + 2.5 * HOUR), answered(start + 2.9 * HOUR)]),
  )
  const { report } = await createWrapped(store(day).call, () => NOW)({})
  assert.equal(Math.round(report.workday!.agentHours), 28)
})

test('two windows that ask at once cost one count', async () => {
  const { call, calls } = store([prompts('a', at('2026-03-01T08:00:00Z'), 1)])
  const wrapped = createWrapped(call, () => NOW)
  const [one, two] = await Promise.all([wrapped({}), wrapped({})])
  assert.equal(one, two)
  assert.equal(calls.length, 2)
})

test('names the chats the story shows, and no other', async () => {
  const { call } = store([prompts('a', at('2026-03-01T08:00:00Z'), 45), prompts('b', at('2026-05-01T08:00:00Z'), 9)])
  assert.deepEqual((await createWrapped(call, () => NOW)({})).titles, { a: 'Chat a' })
})

test('refuses a year that is none', async () => {
  const wrapped = createWrapped(store([]).call, () => NOW)
  for (const year of [1999, 2028, 2026.5]) await assert.rejects(wrapped({ year }), /whole number/)
  assert.equal((await wrapped({ year: 2025 })).report.year, 2025)
})

test('a year begins and ends on the person’s clock', () => {
  assert.equal(yearBounds(2026, 'UTC').from, at('2026-01-01T00:00:00Z'))
  assert.equal(yearBounds(2026, 'Europe/Zurich').from, at('2025-12-31T23:00:00Z'))
  assert.equal(yearBounds(2026, 'America/Los_Angeles').until, at('2027-01-01T08:00:00Z'))
  assert.equal(yearBounds(2026, 'Asia/Kolkata').from, at('2025-12-31T18:30:00Z'))
})

test('January looks back', () => {
  assert.equal(currentYear(at('2026-12-26T12:00:00Z'), 'UTC'), 2026)
  assert.equal(currentYear(at('2027-01-20T12:00:00Z'), 'UTC'), 2026)
  assert.equal(currentYear(at('2027-02-01T12:00:00Z'), 'UTC'), 2027)
})

test('names only public models, whatever their id carries', () => {
  assert.equal(publicName('anthropic/claude-opus-5-6[1m]'), 'Opus 5.6')
  assert.equal(publicName('claude-haiku-4-5-20251001'), 'Haiku 4.5')
  assert.equal(publicName('gpt-6-astra-high'), 'GPT-6 Astra')
  assert.equal(publicName('gemini-4-neon-xhigh'), 'Gemini 4 Neon')
  assert.equal(publicName('grok-4.7'), 'Grok 4.7')
  assert.equal(publicName('claude-something-new'), null)
  assert.equal(publicName('constructor'), null)
  assert.equal(familyOf('composer-3', 'cursor'), 'other')
  assert.equal(familyOf('some-model', 'provider-xai'), 'grok')
})

test('refuses a time zone nobody knows, and takes UTC only without one', async () => {
  const wrapped = createWrapped(store([]).call, () => NOW)
  for (const time_zone of ['Europe/Zurch', 'Etc/Unknown', '']) await assert.rejects(wrapped({ time_zone }), /IANA/)
  assert.equal(knownTimeZone(undefined), 'UTC')
  assert.equal(knownTimeZone('America/Los_Angeles'), 'America/Los_Angeles')
})

test('refuses a field it does not know, also while the same year is being counted', async () => {
  const wrapped = createWrapped(store([]).call, () => NOW)
  const counting = wrapped({})
  await assert.rejects(wrapped({ timezone: 'Europe/Zurich' } as object), /takes year and time_zone, not "timezone"/)
  await counting
  // The engine's own.
  await wrapped({ year: 2026, _caller_worker_id: 'w1' } as object)
})

test('a chat is read again after a while, because another branch of it leaves no trace', async () => {
  let now = NOW
  const { call, calls } = store([prompts('a', at('2026-03-01T08:00:00Z'), 1)])
  const wrapped = createWrapped(call, () => now)
  const reads = () => calls.filter(({ id }) => id === 'session::messages').length
  await wrapped({})
  now += 9 * 60_000
  await wrapped({})
  assert.equal(reads(), 1)
  now += 2 * 60_000
  await wrapped({})
  assert.equal(reads(), 2)
})

test('the year is chosen before a count is shared', async () => {
  let now = at('2027-01-31T23:59:59Z')
  const wrapped = createWrapped(store([]).call, () => now)
  const before = wrapped({})
  now += 2_000
  const after = wrapped({})
  assert.deepEqual([(await before).report.year, (await after).report.year], [2026, 2027])
})

test('says why no chat could be read', async () => {
  const { call } = store([prompts('a', at('2026-03-01T08:00:00Z'), 1)], ['a'])
  await assert.rejects(createWrapped(call, () => NOW)({}), /session-manager.*: gone at "…"$/)
})

test('counts for two time zones take turns, and the second reads no chat again', async () => {
  const { call, calls } = store([
    prompts('a', at('2026-03-01T08:00:00Z'), 1),
    prompts('b', at('2026-04-01T08:00:00Z'), 1),
  ])
  let open = 0
  let most = 0
  const slow = async (id: string, payload: Record<string, any>) => {
    if (id === 'session::list') most = Math.max(most, ++open)
    await new Promise(setImmediate)
    const answer = await call(id, payload)
    if (id === 'session::list') open -= 1
    return answer
  }
  const wrapped = createWrapped(slow, () => NOW)
  const zones = ['Europe/Zurich', 'Asia/Tokyo']
  const reports = await Promise.all(zones.map((time_zone) => wrapped({ time_zone })))
  assert.deepEqual(
    reports.map(({ report }) => report.prompts),
    [2, 2],
  )
  assert.equal(most, 1)
  assert.equal(calls.filter(({ id }) => id === 'session::messages').length, 2)
})

test('a count that fails does not hold up the next one', async () => {
  const { call } = store([prompts('a', at('2026-03-01T08:00:00Z'), 1)], ['a'])
  const wrapped = createWrapped(call, () => NOW)
  const [broken, empty] = await Promise.allSettled([wrapped({}), wrapped({ year: 2025 })])
  assert.deepEqual([broken.status, empty.status], ['rejected', 'fulfilled'])
})
