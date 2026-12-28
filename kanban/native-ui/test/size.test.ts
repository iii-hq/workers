/**
 * The largest board there is a promise for: 40 projects, 200 milestones, 3 000 tickets in them, 40 things that wait
 * and 100 agents at work. Every page opens without one step that takes the host's limit (the test host stops it).
 */

import { decodeMessage, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { callsOf, type Payload, start } from './fake'
import { NOW, programme } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const DAY = 86_400_000
/** 40 projects of 5 milestones, 15 tickets each. */
function large() {
  const fake = programme((o) => {
    const [row] = o.projects
    const one = row.id !== 'p0' && o.projects.length === 1
    if (one) return
    const [, m] = row.milestones
    o.projects = Array.from({ length: 40 }, (_, p) => ({
      ...row,
      id: p ? `p${p}` : 'webhooks',
      name: `Project ${p} with a name of its own`,
      milestones: Array.from({ length: 5 }, (_, i) => ({
        ...m,
        id: p ? `p${p}-m${i}` : `m${i}`,
        n: i + 1,
        name: `Milestone ${i + 1} of project ${p}`,
        state: i ? 'active' : 'completed',
        start: NOW + (i - 2) * 10 * DAY,
        due: NOW + (i - 1) * 10 * DAY,
        lands: NOW + (i - 1) * 10 * DAY + 2 * DAY,
        counts: { done: 6, review: 2, doing: 2, todo: 5, total: 15 },
        tickets: Array.from({ length: 15 }, (_, t) => ({ ...m.tickets[t % m.tickets.length], id: `${p}-${i}-${t}` })),
      })),
    }))
    const times = (list: Payload[], n: number, change: (row: Payload, i: number) => Payload) =>
      Array.from({ length: n }, (_, i) =>
        change({ ...list[i % list.length], project_id: i % 40 ? `p${i % 40}` : 'webhooks' }, i),
      )
    o.for_you = times(o.for_you, 40, (n, i) => ({
      ...n,
      ticket: { ...n.ticket, id: `need-${i}`, key: `KAN-${5000 + i}` },
      question: n.question && { ...n.question, comment_id: `q-${i}` },
    }))
    o.working = times(o.working, 100, (w, i) => ({
      ...w,
      session_id: `s-${i}`,
      ticket: { ...w.ticket, id: `work-${i}`, key: `KAN-${6000 + i}` },
    }))
    // Tickets while the answer has room for them, as the worker (`LONGEST` in overview.rs).
    const all = (o.projects as Payload[]).flatMap((p) => p.milestones as Payload[])
    const given = all.map((m) => m.tickets)
    for (const m of all) m.tickets = null
    let left = 190_000 - JSON.stringify(o).length
    all.forEach((m, i) => {
      left -= JSON.stringify(given[i]).length
      if (left > 0) m.tickets = given[i]
    })
  })
  // The tickets themselves, for the board and the list.
  const base = { priority: 'medium', project_id: 'webhooks', labels: ['api'] }
  const lanes = ['backlog', 'todo', 'in_progress', 'in_review', 'done']
  for (let i = 0; i < 3_000; i++) fake.add({ ...base, title: `Ticket ${i} of a large board`, status: lanes[i % 5] })
  return fake
}

const WIDE = { windowClass: 'wide', width: 1320, height: 900 } as const
const PHONE = { windowClass: 'compact', width: 390, height: 844 } as const

describe('40 projects and 3 000 tickets', () => {
  for (const [name, env] of [
    ['a wide window', WIDE],
    ['a phone', PHONE],
  ] as const)
    for (const view of ['pulse', 'timeline', 'board', 'list'] as const)
      for (const projects of [[], ['webhooks']])
        it(`${view} of ${projects.length ? 'one' : 'every one'} in ${name}`, async () => {
          ;({ host } = await start({ fake: large(), now: NOW, env, storage: { view, filters: { projects } } }))
          await host.tick(1_000)
          expect(host.findAll({ type: 'Page' })).toHaveLength(1)
          expect(callsOf(host, 'overview::get').length).toBeLessThanOrEqual(2)
          // News is taken without starting over.
          const before = callsOf(host, 'overview::get').length
          await host.tick(5_000)
          expect(callsOf(host, 'overview::get')).toHaveLength(before)
        })

  it('six widgets', async () => {
    ;({ host } = await start({ fake: large(), now: NOW, mount: false }))
    for (const id of ['waits', 'far', 'lands', 'milestone', 'done', 'working'])
      await host.mountWidget(id, {}, { size: id === 'done' ? 'M' : 'L', w: 392, h: 278 })
    await host.settle()
    expect(callsOf(host, 'overview::get')).toHaveLength(1)
    expect(host.findAll({ type: 'Widget' })).toHaveLength(6)
  })
})

/**
 * What a step costs, by what it does and not by the clock: the nodes it makes, the rows it sends and the longest
 * answer it reads. With this much in each, none took more than about 40 ms alone on a slow server (2026-12-27); the
 * host stops the app at 250 ms, on a slow phone too.
 */
describe('no step does a lot at once', () => {
  /** The most that one message of the script holds since `from`, and the longest answer it was given. */
  const most = (from: { sent: number; said: number }) => {
    const told = host.messages.slice(from.sent).map((m) => decodeMessage(m, 'fromVm') as { op: string; items?: [] }[])
    const heard = host.transcript.slice(from.said).filter((m) => m.dir === 'toVm')
    return {
      nodes: Math.max(0, ...told.map((ops) => ops.filter((e) => e.op === 'create').length)),
      rows: Math.max(0, ...told.map((ops) => ops.reduce((n, e) => n + (e.items?.length ?? 0), 0))),
      answer: Math.max(0, ...heard.map((m) => m.message.length)),
    }
  }
  const now = () => ({ sent: host.messages.length, said: host.transcript.length })
  const check = (what: string, from = { sent: 0, said: 0 }, room = 160) => {
    const { nodes, rows, answer } = most(from)
    const over = [
      nodes > room && `${nodes} nodes`,
      rows > 130 && `${rows} rows`,
      answer > 450_000 && `${answer} characters`,
    ]
    expect(over.filter(Boolean), what).toEqual([])
  }

  for (const [name, env, bar] of [
    ['a wide window', WIDE, 'views-wide'],
    ['a phone', PHONE, 'views'],
  ] as const) {
    it(`opening, changing view and looking for words in ${name}`, async () => {
      for (const view of ['pulse', 'timeline', 'board', 'list']) {
        const s = await start({ fake: large(), now: NOW, env, storage: { view } })
        host = s.host
        await host.tick(1_000)
        check(`${view} opened`)
        for (const [i, to] of ['pulse', 'timeline', 'board', 'list'].entries()) {
          const from = now()
          await host.select(bar, i)
          await host.tick(1_000)
          // The rings that take the place of the lanes come at once: 15 ms with 3,000 tickets, measured.
          check(`${view}, then ${to}`, from, view === 'timeline' && to === 'pulse' ? 220 : undefined)
        }
        let from = now()
        await s.fake.elsewhere('ticket::update', { id: s.fake.tickets.at(-7)?.id, title: 'Another title' })
        await host.tick(5_000)
        check('a ticket changed', from)
        from = now()
        if (!host.findAll('search').length) await host.press('search-toggle')
        for (const words of ['t', 'ti', 'ticket 12', '']) {
          await host.type('search', words)
          await host.tick(1_000)
        }
        check('words looked for', from)
        from = now()
        s.answers.menus.push('Webhooks v2')
        await host.press('project')
        await host.tick(1_000)
        check('one project', from)
        if (view !== 'list') host.dispose()
      }
    })
  }
})
