/**
 * What comes after what: the line on a card, a row and the small widgets, the two rows on a ticket's page, the picker
 * that sets it, and all of it kept right by what is heard of the other ticket alone. It is shown, and holds nothing back.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { boardOf, type Summary } from '../src/api'
import { appendPage, applyRead, applyWrite, newMemo } from '../src/board'
import { stagesOf } from '../src/stages'
import { afterWords, type Tie } from '../src/ties'
import {
  boardReads,
  callsOf,
  cards,
  type FakeKanban,
  itemOf,
  onTop,
  type Payload,
  type Started,
  start,
  TONE,
  talkOf,
  ticketList,
  topCard,
  unanswered,
} from './fake'
import { at, BOARD, card } from './pure'
import { NOW, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320 } as const
const ONE = { filters: { projects: ['webhooks'] } }

let host: TestHost
let answers: Started['answers']
let world: FakeKanban
afterEach(async () => {
  if (!host) return
  // What was written last is still being told.
  await world.told()
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  host = undefined as never
})

async function begin(fake: FakeKanban = programme(), options: Parameters<typeof start>[0] = {}): Promise<FakeKanban> {
  const started = await start({ fake, now: NOW, storage: ONE, ...options })
  host = started.host
  world = started.fake
  answers = started.answers
  await host.tick(10)
  return fake
}
async function openTicket(key: string, fake: FakeKanban = programme(), env: Payload = {}): Promise<FakeKanban> {
  const started = await start({ fake, now: NOW, storage: ONE, env })
  host = started.host
  world = started.fake
  answers = started.answers
  await host.itemPress(`lane:${fake.get(key)?.status}`, fake.get(key)?.id as string)
  await host.settle()
  return fake
}
const onCard = (key: string): Payload => {
  for (const lane of ['backlog', 'todo', 'in_progress', 'in_review', 'done']) {
    const found = cards(host, lane).find((c) => c.ticketKey === key)
    if (found) return found
  }
  throw new Error(`no card of ${key}`)
}
/** A ticket comes after others, by their numbers. */
const after = (fake: FakeKanban, key: number, ...others: number[]) => {
  const t = fake.get(`KAN-${key}`)
  if (t) t.after_ids = others.map((n) => `ticket-${n}`)
  return fake
}
const tie = (key: string, done = false): Tie => ({ id: key, key, title: key, done, stage: null })
/** The rows of the ticket on top, `heading: title`, as its list or its side has them. */
const ties = () => ticketList(host, onTop(host, 'conversation')).filter((i) => i.isTie)
const words = () => ties().map((i) => `${i.heading}: ${i.text}`)
const touchTie = async (key: string, node: 'tie' | 'tie-away') => {
  await host.itemEmit(onTop(host, 'conversation'), key, node, 'press', [])
  await host.settle()
}
const say = async (body: string) => {
  await host.type(onTop(host, 'composer'), body)
  await host.press(onTop(host, 'send'))
  await host.settle()
}
const updates = () => callsOf(host, 'ticket::update').map(({ actor, ...p }) => p)

describe('the words', () => {
  it('names one or two, then the first and how many more; what is over is not named', () => {
    expect(afterWords([])).toBe('')
    expect(afterWords([tie('KAN-58')])).toBe('After KAN-58')
    expect(afterWords([tie('KAN-70'), tie('KAN-72')])).toBe('After KAN-70 and KAN-72')
    expect(afterWords([tie('KAN-70'), tie('KAN-72'), tie('KAN-58')])).toBe('After KAN-70 and 2 more')
    expect(afterWords([tie('KAN-70', true), tie('KAN-72'), tie('KAN-58')])).toBe('After KAN-72 and KAN-58')
    expect(afterWords([tie('KAN-70', true)])).toBe('')
  })
})

describe('on a card and on a row', () => {
  it('says what it comes after, muted, where nothing stronger is said', async () => {
    await begin(after(programme(), 71, 58, 70, 72))
    expect(onCard('KAN-67')).toMatchObject({
      line: 'After KAN-58',
      lineIcon: 'corner-down-right',
      lineTone: TONE.muted,
      hasLine: true,
      hasLineIcon: true,
      hasAt: false,
      hasPlan: false,
      waits: false,
    })
    expect(onCard('KAN-73').line).toBe('After KAN-70 and KAN-72')
    expect(onCard('KAN-71').line).toBe('After KAN-58 and 2 more')
    // The one with nothing to say has no line, as before.
    expect(onCard('KAN-75')).toMatchObject({ line: '', hasLine: false })
  })

  it('a question, a ticket to check, an agent on it and one of the person’s say that instead', async () => {
    const fake = programme()
    for (const key of [58, 61, 62, 72]) after(fake, key, 71)
    fake.ask('KAN-58', {
      header: 'Overlap',
      question: 'How long should both keys work?',
      options: ['7 days', '30 days'],
    })
    await begin(fake)
    expect(onCard('KAN-58')).toMatchObject({ kind: 1, line: 'How long should both keys work?' })
    expect(onCard('KAN-61').line).toBe('Ready for you, 6 of 6 met')
    expect(onCard('KAN-62')).toMatchObject({ line: 'Writing the overlap test', busy: true, hasPlan: true })
    expect(onCard('KAN-72')).toMatchObject({ line: 'Yours, due Friday', lineTone: TONE.attention })
  })

  it('takes the place of whose subtask it is, so that no card has a line more; one that is done says neither', async () => {
    const fake = after(programme(), 75, 58)
    for (const key of ['KAN-75', 'KAN-76']) Object.assign(fake.get(key) as object, { parent_id: 'ticket-71' })
    after(fake, 51, 58)
    await begin(fake)
    expect(onCard('KAN-76').line).toBe('Part of KAN-71')
    expect(onCard('KAN-75').line).toBe('After KAN-58')
    expect(onCard('KAN-51')).toMatchObject({ line: '', hasLine: false })
  })

  it('the list says it where it says what happens now, on a phone and on a wide screen', async () => {
    await begin(programme(), { storage: { ...ONE, view: 'list' }, env: WIDE })
    const row = () => (host.items('list') as Payload[]).find((r) => r.ticketKey === 'KAN-67')
    expect(row()).toMatchObject({
      now: 'After KAN-58',
      nowTone: TONE.muted,
      nowIcon: 'corner-down-right',
      hasNowIcon: true,
    })
    // The mark is as muted as the words.
    const marks = host.findAll({ type: 'Icon' }, { templates: true }).map((n) => n.props as Payload)
    expect(marks.find((p) => p.name?.$item === 'nowIcon')?.tone).toEqual({ $item: 'nowTone' })
    host.dispose()
    await begin(programme(), { storage: { ...ONE, view: 'list' } })
    expect(row()).toMatchObject({ under: 'After KAN-58', nowTone: TONE.muted })
  })

  it('a worker without it draws as it did', async () => {
    const fake = programme()
    fake.ties = false
    await begin(fake)
    expect(onCard('KAN-67')).toMatchObject({ line: '', hasLine: false })
    await host.itemPress('lane:todo', 'ticket-67')
    await host.settle()
    expect(ties()).toEqual([])
    expect(host.prop(onTop(host, 'add-after'), 'visible')).toBe(false)
    expect(ticketList(host, onTop(host, 'conversation')).some((i) => i.key === '@links')).toBe(false)
  })
})

describe('what is heard of the other ticket', () => {
  it('done, open again, renamed, canceled, deleted and restored: the card follows, and nothing is read again', async () => {
    const fake = await begin()
    const reads = boardReads(host).length
    const line = async (fn: string, p: Payload) => {
      await fake.elsewhere(fn, { id: 'KAN-58', ...p })
      return onCard('KAN-67').line
    }
    expect(await line('ticket::move', { status: 'done' })).toBe('')
    expect(await line('ticket::move', { status: 'in_progress' })).toBe('After KAN-58')
    expect(await line('ticket::move', { status: 'canceled' })).toBe('')
    expect(await line('ticket::move', { status: 'todo' })).toBe('After KAN-58')
    expect(await line('ticket::delete', {})).toBe('')
    expect(await line('ticket::restore', {})).toBe('After KAN-58')
    expect(boardReads(host)).toHaveLength(reads)
  })

  it('one that was deleted before the board was read is there once it is restored', async () => {
    const fake = programme()
    fake.answer('kanban::ticket::delete', { id: 'KAN-70' })
    await begin(fake)
    expect(onCard('KAN-73').line).toBe('After KAN-72')
    await fake.elsewhere('ticket::restore', { id: 'KAN-70' })
    // In the order they were set.
    expect(onCard('KAN-73').line).toBe('After KAN-70 and KAN-72')
  })

  it('a card written before the other was done, and heard after it, says how it is now', async () => {
    const fake = await begin()
    expect(onCard('KAN-67')).toMatchObject({ line: 'After KAN-58', hasPriority: false })
    const first = fake.later(() =>
      fake.answer('kanban::ticket::update', { id: 'KAN-67', priority: 'high', actor: 'backend-engineer' }),
    )
    const second = fake.later(() =>
      fake.answer('kanban::ticket::move', { id: 'KAN-58', status: 'done', actor: 'backend-engineer' }),
    )
    await second()
    await first()
    expect(onCard('KAN-67')).toMatchObject({ line: '', hasPriority: true })
  })

  it('the same of one that is not among the cards that were read', () => {
    const memo = newMemo()
    memo.stages = stagesOf(BOARD)
    const lanes = [{ id: 'todo', label: 'To do', rows: [card('t1', 'todo', 1, { after: [tie('t9')] })], total: 1 }]
    const gone = card('t9', 'done', 1, { updated_at: at(9), deleted_at: at(9) })
    const without = applyWrite(lanes, gone, memo)
    expect(without[0].rows[0].after).toEqual([])
    // Its own card was written before that.
    const older = card('t1', 'todo', 1, { updated_at: at(8), title: 'Renamed', after: [tie('t9')] })
    expect(applyWrite(without, older, memo)[0].rows[0]).toMatchObject({
      title: 'Renamed',
      after: [],
      after_ids: ['t9'],
    })
  })

  it('a read or a page that was answered before the other was deleted, or done, says how it is now', () => {
    const lane = (id: string, ...rows: Summary[]) => ({ id, label: id, tickets: rows, total: rows.length })
    const waits = card('t1', 'todo', 1, { after: [tie('t9'), tie('t8')] })
    const gone = card('t9', 'doing', 1, { updated_at: at(30), deleted_at: at(30) })
    const read = (asOf: number) =>
      boardOf({ columns: [lane('todo', waits), lane('done', card('t8', 'done', 1))], updated_at: at(asOf) })
    const memo = newMemo()
    applyWrite([], gone, memo)
    const [todo] = applyRead(read(20), [{ summary: gone, kind: {} }], memo)
    expect(todo.rows[0].after.map((t) => t.id)).toEqual(['t8'])
    // Restored while nothing was heard: the read is the newer one.
    expect(applyRead(read(40), [], memo)[0].rows[0].after).toHaveLength(2)

    const lanes = [
      { id: 'todo', label: 'To do', rows: [], total: 1 },
      { id: 'done', label: 'Done', rows: [card('t8', 'done', 1)], total: 1 },
    ]
    const [paged] = appendPage(lanes, 'todo', [waits], 1, memo, false)
    expect(paged.rows[0].after.map((t) => [t.id, t.done])).toEqual([['t8', true]])
  })

  it('what it says nothing new to is the very same card, in the very same lane', () => {
    const memo = newMemo()
    memo.stages = stagesOf(BOARD)
    const rows = [card('t1', 'todo', 1, { after: [{ ...tie('t9'), title: 't9', key: 'KAN-9', stage: 'doing' }] })]
    const lanes = [
      { id: 'todo', label: 'To do', rows, total: 1 },
      { id: 'in_progress', label: 'In progress', rows: [card('t9', 'in_progress', 1)], total: 1 },
    ]
    const next = applyWrite(lanes, card('t9', 'in_progress', 1, { updated_at: at(5), priority: 'high' }), memo)
    expect(next[0].rows[0]).toBe(rows[0])
    const other = applyWrite(next, card('t8', 'in_progress', 2, { updated_at: at(6) }), memo)
    expect(other[0]).toBe(next[0])
  })

  it('a change of its own that is refused is taken back, though the other was heard of meanwhile', async () => {
    const fake = await begin(programme(), { storage: { ...ONE, group: 'milestone' }, env: WIDE })
    const lineIn = (lane: string) => cards(host, `ms:${lane}`).find((c) => c.ticketKey === 'KAN-67')?.line
    fake.hold('ticket::update')
    await host.drop('lane:ms:sa', 'ticket-67', 0, 'lane:ms:sp')
    expect([lineIn('sp'), lineIn('sa')]).toEqual([undefined, 'After KAN-58'])
    await fake.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    expect(lineIn('sa')).toBe('')
    fake.waiting('ticket::update')[0].reject(new Error('the board file is busy'))
    await host.settle()
    expect([lineIn('sp'), lineIn('sa')]).toEqual(['', undefined])
  })
})

describe('on the page of a ticket', () => {
  it('stands among what it is tied to, both ways, with the other’s title, and opens it', async () => {
    await openTicket('KAN-67')
    expect(words()).toEqual(['After KAN-58: Sign webhook payloads with HMAC-SHA256'])
    expect(ties()[0]).toMatchObject({ metIcon: 'corner-down-right', met: '', note: '', hasTie: true })
    await touchTie(ties()[0].key, 'tie')
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-58' } })
    expect(words()).toEqual(['KAN-67 waits for this one: Refuse a payload older than 5 minutes'])
    // That one is set on the other ticket.
    expect(ties()[0].hasTie).toBe(false)
  })

  it('has a check on one that is done, and the word of the board on one that was canceled', async () => {
    const fake = programme()
    fake.answer('kanban::ticket::move', { id: 'KAN-70', status: 'done' })
    fake.answer('kanban::ticket::move', { id: 'KAN-72', status: 'canceled' })
    await openTicket('KAN-73', fake)
    expect(ties().map((i) => [i.heading, i.metIcon, i.met, i.note])).toEqual([
      ['After KAN-70', 'circle-check', 'Done', ''],
      ['After KAN-72', 'corner-down-right', '', 'Canceled'],
    ])
  })

  it('nothing waits for one that is over', async () => {
    const fake = await openTicket('KAN-58')
    await fake.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    expect(words()).toEqual(['KAN-67 comes after this one: Refuse a payload older than 5 minutes'])
    await fake.elsewhere('ticket::move', { id: 'KAN-58', status: 'in_review' })
    await fake.elsewhere('ticket::move', { id: 'KAN-67', status: 'done' })
    expect(ties()[0]).toMatchObject({ heading: 'KAN-67 comes after this one', metIcon: 'circle-check' })
  })

  it('is said once: a ticket the text names too isn’t tied a second time', async () => {
    const fake = programme()
    Object.assign(fake.get('KAN-67') as object, { description: 'Once KAN-58 is in. See KAN-71 too.' })
    await openTicket('KAN-67', fake)
    const tied = ticketList(host).filter((i) => /^@(l|after|by):/.test(i.key))
    expect(tied.map((i) => i.open)).toEqual(['KAN-58', 'KAN-71'])
    // The text still links to it.
    expect(itemOf(host, '@d0')?.text).toContain('[KAN-58](#kanban-ticket/KAN-58')
  })

  it('follows both sides without reading the ticket again', async () => {
    const fake = await openTicket('KAN-58')
    const reads = callsOf(host, 'ticket::get').length
    await fake.elsewhere('ticket::update', { id: 'KAN-67', title: 'Refuse old payloads' })
    expect(words()).toEqual(['KAN-67 waits for this one: Refuse old payloads'])
    await fake.elsewhere('ticket::update', { id: 'KAN-71', after: ['KAN-58'] })
    expect(words()).toHaveLength(2)
    await fake.elsewhere('ticket::update', { id: 'KAN-67', after: [] })
    await fake.elsewhere('ticket::delete', { id: 'KAN-71' })
    expect(words()).toEqual([])
    await fake.elsewhere('ticket::restore', { id: 'KAN-71' })
    expect(words()).toEqual(['KAN-71 waits for this one: Keep a record of who read a signing key'])
    // What it comes after itself: set elsewhere, then heard of.
    await fake.elsewhere('ticket::update', { id: 'KAN-58', after: ['KAN-75', 'KAN-76'] })
    await fake.elsewhere('ticket::move', { id: 'KAN-75', status: 'canceled' })
    await fake.elsewhere('ticket::move', { id: 'KAN-76', status: 'done' })
    await fake.elsewhere('comment::create', { ticket_id: 'KAN-58', body: 'Both are over', author: 'qa-engineer' })
    expect(ties().map((i) => [i.heading, i.metIcon, i.note])).toEqual([
      ['After KAN-75', 'corner-down-right', 'Canceled'],
      ['After KAN-76', 'circle-check', ''],
      ['KAN-71 waits for this one', 'corner-down-right', ''],
    ])
    expect(callsOf(host, 'ticket::get')).toHaveLength(reads)
    expect(talkOf(host).some((r) => String(r.text).includes('changes'))).toBe(true)
  })

  it('says how many more wait than the worker listed, and asks again when one may have come or gone', async () => {
    const fake = programme()
    for (let n = 900; n < 962; n++)
      fake.add({ id: `t${n}`, key: `KAN-${n}`, title: `Late ${n}`, status: 'todo', after_ids: ['ticket-58'] })
    await openTicket('KAN-58', fake)
    const last = () => ticketList(host).find((i) => i.key === '@by-more')
    expect(ties()).toHaveLength(50)
    expect(last()?.note).toBe('and 13 more')
    const reads = () => callsOf(host, 'ticket::get').length
    const before = reads()
    const [first, end] = [ties()[1].open, fake.tickets.at(-1)?.key]
    await fake.elsewhere('ticket::update', { id: first, title: 'Heard of' })
    await fake.elsewhere('ticket::update', { id: end, title: 'Not one of the fifty' })
    await host.tick(1000)
    expect([ties()[1].text, reads()]).toEqual(['Heard of', before])
    await fake.elsewhere('ticket::update', { id: end, after: [] })
    await host.tick(1000)
    expect([last()?.note, reads()]).toEqual(['and 12 more', before + 1])
    await fake.elsewhere('ticket::delete', { id: fake.tickets.at(-2)?.key })
    await host.tick(1000)
    expect([last()?.note, reads()]).toEqual(['and 11 more', before + 2])
    // One of the fifty goes: the next one takes its place.
    await fake.elsewhere('ticket::update', { id: first, after: [] })
    await host.tick(1000)
    expect([ties().length, last()?.note, reads()]).toEqual([50, 'and 10 more', before + 3])
    // A write's answer has none of them.
    await say('Nearly there')
    expect([ties().length, last()?.note, reads()]).toEqual([50, 'and 10 more', before + 3])
  })

  it('stays as it is, both ways, whatever the person writes on the ticket', async () => {
    const fake = await openTicket('KAN-58', after(programme(), 58, 75, 76))
    const reads = callsOf(host, 'ticket::get').length
    const stands = (...others: string[]) => {
      expect(ties().map((i) => i.heading)).toEqual([...others.map((k) => `After ${k}`), 'KAN-67 waits for this one'])
      expect(host.prop(onTop(host, 'add-after'), 'visible')).not.toBe(false)
      expect(callsOf(host, 'ticket::get')).toHaveLength(reads)
    }
    stands('KAN-75', 'KAN-76')
    await say('Thirty days it is')
    expect(fake.get('KAN-58')?.comments.at(-1)?.body).toBe('Thirty days it is')
    stands('KAN-75', 'KAN-76')
    answers.menus.push('In progress')
    await host.select('state', 'status')
    await host.settle()
    expect(fake.get('KAN-58')?.status).toBe('in_progress')
    stands('KAN-75', 'KAN-76')
    answers.menus.push('Urgent')
    await host.select('state', 'priority')
    await host.settle()
    expect(fake.get('KAN-58')?.priority).toBe('urgent')
    stands('KAN-75', 'KAN-76')
    answers.menus.push('Remove “After KAN-75”')
    await touchTie(ties()[0].key, 'tie-away')
    stands('KAN-76')
    await host.press('add-after')
    await host.settle()
    await host.itemPress(onTop(host, 'pick-list'), 'ticket-71')
    fake.hold('ticket::get')
    await host.press(onTop(host, 'pick-save'))
    await host.settle()
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-76', 'After KAN-71', 'KAN-67 waits for this one'])
    fake.release('ticket::get')
    await host.settle()
    expect(ties()).toHaveLength(3)
  })

  it('goes once the ticket is read from a worker without it', async () => {
    const fake = await openTicket('KAN-58')
    fake.ties = false
    // A gap in what was heard: it is read again.
    fake.later(() => fake.answer('kanban::ticket::update', { id: 'KAN-58', title: 'Sign the payloads' }))
    await fake.elsewhere('ticket::update', { id: 'KAN-58', priority: 'low' })
    await host.tick(1000)
    expect(ties()).toEqual([])
    expect(host.prop(onTop(host, 'add-after'), 'visible')).toBe(false)
  })

  it('one deleted before the ticket’s own change is heard doesn’t come back with it', async () => {
    const fake = await openTicket('KAN-73')
    const heard = fake.later(() => fake.answer('kanban::ticket::update', { id: 'KAN-73', priority: 'high' }))
    await fake.elsewhere('ticket::delete', { id: 'KAN-70' })
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-72'])
    await heard()
    await host.tick(1000)
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-72'])
  })

  it('on a wide screen the side has them, and not the list', async () => {
    await openTicket('KAN-67', programme(), WIDE)
    expect(ties()).toEqual([])
    const [row] = host.findAll('tie')
    expect(row.props).toMatchObject({ title: 'After KAN-58', subtitle: 'Sign webhook payloads with HMAC-SHA256' })
    answers.menus.push('Remove “After KAN-58”')
    await host.press('tie-away')
    await host.settle()
    expect(updates()).toEqual([{ id: 'ticket-67', remove_after: ['ticket-58'] }])
    expect(host.findAll('tie')).toEqual([])
  })

  it('one is taken away while another is being added, which stays', async () => {
    const fake = await openTicket('KAN-73')
    const heard = fake.later(() =>
      fake.answer('kanban::ticket::update', { id: 'KAN-73', after: ['KAN-70', 'KAN-72', 'KAN-75'] }),
    )
    answers.menus.push('Remove “After KAN-70”')
    await touchTie(ties()[0].key, 'tie-away')
    await heard()
    expect(fake.get('KAN-73')?.after_ids).toEqual(['ticket-72', 'ticket-75'])
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-72', 'After KAN-75'])
  })

  it('set by somebody else to come after one that was over by the time it is heard, it says so', async () => {
    const fake = await openTicket('KAN-67')
    const heard = fake.later(() => fake.answer('kanban::ticket::update', { id: 'KAN-67', add_after: ['KAN-75'] }))
    await fake.elsewhere('ticket::move', { id: 'KAN-75', status: 'canceled' })
    await heard()
    expect(ties().map((i) => [i.heading, i.met, i.note])).toEqual([
      ['After KAN-58', '', ''],
      ['After KAN-75', '', 'Canceled'],
    ])
  })

  it('alone, before the board is read or when it can’t be, asks the worker what became of the other', async () => {
    const marks = () => ties().map((i) => [i.heading, i.met, i.note])
    const tab = async (key: string, fake: FakeKanban, begun: (f: FakeKanban) => void) => {
      const started = await start({ fake, now: NOW, mount: false, env: { width: 464 } })
      host = started.host
      world = started.fake
      begun(fake)
      await host.mount('ticket', { key, alone: true })
      await host.settle()
    }
    const fake = programme()
    // The columns come after what is heard.
    await tab('KAN-67', fake, (f) => f.hold('board::get'))
    await fake.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    fake.release('board::get')
    await host.tick(1000)
    expect(marks()).toEqual([['After KAN-58', 'Done', '']])
    host.dispose()
    // They never come.
    const without = programme()
    without.overrides['board::get'] = () => {
      throw new Error('the board file is busy')
    }
    await tab('KAN-67', without, () => {})
    expect(marks()).toEqual([['After KAN-58', '', '']])
    for (const [status, met, note] of [
      ['done', 'Done', ''],
      ['in_review', '', ''],
      ['canceled', '', 'Canceled'],
      ['todo', '', ''],
    ]) {
      await without.elsewhere('ticket::move', { id: 'KAN-58', status })
      await host.tick(1000)
      expect(marks()).toEqual([['After KAN-58', met, note]])
    }
    // Until it answers, what it said last stands.
    await without.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    await host.tick(1000)
    without.hold('ticket::get')
    await without.elsewhere('ticket::update', { id: 'KAN-58', title: 'Sign every payload' })
    await host.tick(1000)
    expect(ties()[0]).toMatchObject({ text: 'Sign every payload', met: 'Done' })
    without.release('ticket::get')
    await host.settle()
    // Set by somebody else: the card says that it is over, not how.
    without.answer('kanban::ticket::move', { id: 'KAN-75', status: 'canceled' })
    await without.elsewhere('ticket::update', { id: 'KAN-67', add_after: ['KAN-75'] })
    await host.tick(1000)
    expect(marks()).toEqual([
      ['After KAN-58', 'Done', ''],
      ['After KAN-75', '', 'Canceled'],
    ])
    host.dispose()
    // Heard while the ticket is read, which was answered before it.
    const early = programme()
    early.overrides['board::get'] = without.overrides['board::get']
    const before = structuredClone(early.answer('kanban::ticket::get', { id: 'KAN-67' }))
    await tab('KAN-67', early, (f) => f.hold('ticket::get'))
    await early.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    early.release('ticket::get', before)
    await host.tick(1000)
    expect(marks()).toEqual([['After KAN-58', 'Done', '']])
    host.dispose()
    // The other way: the one that waits is over.
    await tab('KAN-58', without, () => {})
    await without.elsewhere('ticket::move', { id: 'KAN-67', status: 'done' })
    await host.tick(1000)
    expect(marks()).toEqual([['KAN-67 comes after this one', 'Done', '']])
  })

  it('opens over a ticket that stands alone, in its tab', async () => {
    const started = await start({ fake: programme(), now: NOW, mount: false, env: { width: 464 } })
    host = started.host
    world = started.fake
    await host.mount('ticket', { key: 'KAN-67', alone: true })
    await host.settle()
    await touchTie(ties()[0].key, 'tie')
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-58', alone: true } })
  })

  it('one is taken away as a label is, and the others stay', async () => {
    const fake = await openTicket('KAN-73')
    await touchTie(ties()[0].key, 'tie-away')
    expect(host.menus.at(-1)).toMatchObject({
      title: 'After KAN-70',
      actions: [{ label: 'Remove “After KAN-70”', destructive: true }],
    })
    expect(updates()).toEqual([])
    answers.menus.push('Remove “After KAN-70”')
    await touchTie(ties()[0].key, 'tie-away')
    expect(updates()).toEqual([{ id: 'ticket-73', remove_after: ['ticket-70'] }])
    expect(words()).toEqual(['After KAN-72: Choose the audit firm'])
    expect(fake.get('KAN-73')?.after_ids).toEqual(['ticket-72'])
    expect(talkOf(host).at(-1)?.text).toContain('You took away “After KAN-70”')
  })
})

describe('the picker', () => {
  const rows = () => host.items(onTop(host, 'pick-list')) as Payload[]
  const touch = async (key: number) => {
    await host.itemPress(onTop(host, 'pick-list'), `ticket-${key}`)
    await host.settle()
  }
  const save = async () => {
    await host.press(onTop(host, 'pick-save'))
    await host.settle()
  }
  const text = (tag: string) => String(host.prop(onTop(host, tag), 'text') ?? '')
  async function pick(key: string, fake?: FakeKanban) {
    const f = await openTicket(key, fake)
    await host.press('add-after')
    await host.settle()
    return f
  }

  it('chooses several by a word or a number, the ones that are set first, and saves them at once', async () => {
    await pick('KAN-67')
    expect(host.prop(onTop(host, 'pick'), 'title')).toBe('KAN-67 comes after')
    expect(rows()[0]).toMatchObject({ title: 'KAN-58  Sign webhook payloads with HMAC-SHA256', selected: true })
    // Never itself; what is over is at the end; of another project, it says which.
    expect(rows().some((r) => r.key === 'ticket-67')).toBe(false)
    const over = rows().findIndex((r) => r.subtitle === 'Done')
    expect(
      rows()
        .slice(over)
        .some((r) => /^(To do|In )/.test(r.subtitle)),
    ).toBe(false)
    expect(host.prop(onTop(host, 'pick-save'), 'enabled')).toBe(false)
    await host.type(onTop(host, 'pick-search'), 'audit firm')
    await host.tick(300)
    expect(rows().map((r) => r.key)).toEqual(['ticket-72'])
    await touch(72)
    await host.type(onTop(host, 'pick-search'), '71')
    await host.tick(300)
    await touch(71)
    expect(text('pick-chosen')).toBe('After KAN-58, KAN-72 and KAN-71')
    await touch(71)
    await touch(71)
    await save()
    expect(updates()).toEqual([{ id: 'ticket-67', add_after: ['ticket-72', 'ticket-71'] }])
    expect(topCard(host)?.name).toBe('ticket')
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-58', 'After KAN-72', 'After KAN-71'])
    expect(talkOf(host).at(-1)?.text).toContain('You put this after KAN-72 and KAN-71')
  })

  it('says why the worker refuses, in its words, and keeps the choice; another one can go', async () => {
    const fake = await pick('KAN-58')
    await touch(67)
    await save()
    expect(topCard(host)?.name).toBe('pick')
    expect(text('pick-refused')).toBe("KAN-58 can't come after KAN-67: KAN-67 already comes after KAN-58")
    expect(text('pick-chosen')).toBe('After KAN-67')
    expect(host.toasts).toEqual([])
    await touch(67)
    expect(host.prop(onTop(host, 'pick-refused'), 'visible')).toBe(false)
    await touch(71)
    await save()
    expect(fake.get('KAN-58')?.after_ids).toEqual(['ticket-71'])
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('what somebody else set meanwhile stays, and what they took away stays away', async () => {
    const fake = await pick('KAN-73')
    await touch(71)
    await touch(72)
    // Not heard of yet when it is saved.
    const heard = fake.later(() => fake.answer('kanban::ticket::update', { id: 'KAN-73', after: ['KAN-72', 'KAN-75'] }))
    await save()
    expect(updates()).toEqual([{ id: 'ticket-73', add_after: ['ticket-71'], remove_after: ['ticket-72'] }])
    await heard()
    expect(fake.get('KAN-73')?.after_ids).toEqual(['ticket-75', 'ticket-71'])
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-75', 'After KAN-71'])
  })

  it('no answer is said there too, and saved again it is once; with no engine there is no Save', async () => {
    const fake = await pick('KAN-67')
    await touch(71)
    fake.overrides['ticket::update'] = () => {
      throw unanswered()
    }
    await save()
    expect(text('pick-refused')).toBe("It isn't known whether it was saved. The engine didn't answer in time")
    delete fake.overrides['ticket::update']
    await host.env({ online: false })
    expect(host.prop(onTop(host, 'pick-save'), 'enabled')).toBe(false)
    await host.env({ online: true })
    await save()
    expect(topCard(host)?.name).toBe('ticket')
    expect(fake.get('KAN-67')?.after_ids).toEqual(['ticket-58', 'ticket-71'])
  })

  it('a ticket deleted while the person chooses is not written on, and is once it is back', async () => {
    const fake = await pick('KAN-67')
    await touch(71)
    await fake.elsewhere('ticket::delete', { id: 'KAN-67' })
    await save()
    expect(text('pick-refused')).toBe('KAN-67 was deleted')
    expect(updates()).toEqual([])
    await fake.elsewhere('ticket::restore', { id: 'KAN-67' })
    await save()
    expect(updates()).toEqual([{ id: 'ticket-67', add_after: ['ticket-71'] }])
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('one that is deleted is not seen, and what the person saves leaves it where it was', async () => {
    const fake = programme()
    fake.answer('kanban::ticket::delete', { id: 'KAN-70' })
    await pick('KAN-73', fake)
    expect(text('pick-chosen')).toBe('After KAN-72')
    await touch(71)
    await save()
    expect(updates()).toEqual([{ id: 'ticket-73', add_after: ['ticket-71'] }])
    await fake.elsewhere('ticket::restore', { id: 'KAN-70' })
    expect(ties().map((i) => i.heading)).toEqual(['After KAN-70', 'After KAN-72', 'After KAN-71'])
  })

  it('one that is deleted takes no place among the ten, and doesn’t come back once it was taken away', async () => {
    const fake = programme()
    const ten = [70, 72, 74, 76, 77, 78, 79, 80, 81, 82].filter((n) => fake.get(`KAN-${n}`))
    for (let n = 900; ten.length < 10; n++) {
      fake.add({ id: `ticket-${n}`, key: `KAN-${n}`, title: `Late ${n}`, status: 'todo' })
      ten.push(n)
    }
    after(fake, 73, ...ten)
    fake.answer('kanban::ticket::delete', { id: `KAN-${ten[9]}` })
    await pick('KAN-73', fake)
    await touch(71)
    await touch(70)
    await touch(75)
    await fake.elsewhere('ticket::delete', { id: 'KAN-70' })
    await save()
    expect(topCard(host)?.name).toBe('ticket')
    expect(fake.get('KAN-73')?.after_ids).toHaveLength(11)
    await fake.elsewhere('ticket::restore', { id: 'KAN-70' })
    expect(ties()).toHaveLength(10)
    expect(ties().map((i) => i.heading)).not.toContain('After KAN-70')
  })

  it('the board these tests write on refuses what the worker refuses', () => {
    const fake = programme()
    const update = (changes: Payload) => () => fake.answer('kanban::ticket::update', { id: 'KAN-67', ...changes })
    expect(update({ remove_after: ['KAN-58', 'KAN-999'] })).toThrow(
      "KAN-67 doesn't come after KAN-999: there is no such ticket",
    )
    expect(update({ remove_after: [' '] })).toThrow("KAN-67 doesn't come after a ticket without a key")
    expect(update({ add_after: ['KAN-999'] })).toThrow("KAN-67 can't come after KAN-999: there is no such ticket")
    expect(fake.get('KAN-67')?.after_ids).toEqual(['ticket-58'])
    // One that isn't in the list, and a deleted one.
    fake.answer('kanban::ticket::delete', { id: 'KAN-58' })
    update({ remove_after: ['KAN-71', 'KAN-58'] })()
    expect(fake.get('KAN-67')?.after_ids).toEqual([])
  })

  it('a refusal through others, for a deleted one and for too many is the worker’s own sentence', async () => {
    const fake = programme()
    after(fake, 71, 67)
    await pick('KAN-58', fake)
    await touch(71)
    await save()
    const through = "KAN-58 can't come after KAN-71: KAN-71 already comes after KAN-58, through KAN-67"
    expect(text('pick-refused')).toBe(through)
    await touch(71)
    await touch(75)
    await fake.elsewhere('ticket::delete', { id: 'KAN-75' })
    await save()
    expect(text('pick-refused')).toBe("KAN-58 can't come after KAN-75: it is deleted")
    await touch(75)
    const free = rows().filter((r) => !['ticket-67', 'ticket-71', 'ticket-73', 'ticket-75'].includes(r.key))
    for (const r of free.slice(0, 11)) await host.itemPress(onTop(host, 'pick-list'), r.key)
    await save()
    expect(text('pick-refused')).toBe("KAN-58 can't come after more than 10 tickets")
    expect(fake.get('KAN-58')?.after_ids).toEqual([])
    // One less, and they go.
    await host.itemPress(onTop(host, 'pick-list'), free[0].key)
    await save()
    expect(topCard(host)?.name).toBe('ticket')
    expect(fake.get('KAN-58')?.after_ids).toHaveLength(10)
  })

  it('Back leaves everything as it was, and nothing is touched while it is saved', async () => {
    const fake = await pick('KAN-67')
    await touch(71)
    await host.back()
    await host.tick(500)
    expect(updates()).toEqual([])
    await host.press('add-after')
    await host.settle()
    expect(text('pick-chosen')).toBe('After KAN-58')
    await touch(58)
    expect(text('pick-chosen')).toBe('After no ticket')
    fake.hold('ticket::update')
    await host.press(onTop(host, 'pick-save'))
    // While it is on its way the choice stands.
    expect(host.prop(onTop(host, 'pick-save'), 'loading')).toBe(true)
    await touch(71)
    expect(text('pick-chosen')).toBe('After no ticket')
    fake.release('ticket::update')
    await host.settle()
    expect(updates()).toEqual([{ id: 'ticket-67', remove_after: ['ticket-58'] }])
  })
})

describe('where a milestone’s tickets are listed', () => {
  it('the Timeline’s cards say it under the title, and follow', async () => {
    const fake = programme()
    after(fake, 72, 71)
    await begin(fake, { storage: { ...ONE, view: 'timeline' }, env: WIDE })
    await host.tick(50)
    const said = (key: string) => {
      const [piece] = host.findAll(`piece-${key}`)
      return host.findAll({ type: 'Text' }, { within: piece.id }).map((n) => String(n.props?.text ?? ''))
    }
    const lane = (id: string) => host.select('milestones', id)
    if (!host.findAll('piece-KAN-67').length) await lane('sp')
    await host.settle()
    expect(said('KAN-67')).toContain('After KAN-58')
    await fake.elsewhere('ticket::move', { id: 'KAN-58', status: 'done' })
    await host.tick(2000)
    expect(said('KAN-67').join()).not.toContain('After')
  })

  it('and not on one that asks or is worked on, though the overview had no room to say so', async () => {
    const fake = programme()
    for (const key of [58, 62]) after(fake, key, 71)
    const { overview } = fake
    fake.overview = (p) => ({ ...(overview?.(p) as Payload), for_you: [], working: [] })
    await begin(fake, { storage: { ...ONE, view: 'timeline' }, env: WIDE })
    await host.tick(50)
    const texts = (key: string) =>
      host.findAll({ type: 'Text' }, { within: host.find(`piece-${key}`).id }).map((n) => String(n.props?.text ?? ''))
    if (!host.findAll('piece-KAN-67').length) await host.select('milestones', 'sp')
    await host.settle()
    expect(texts('KAN-67')).toContain('After KAN-58')
    for (const key of ['KAN-58', 'KAN-62']) expect(texts(key).join()).not.toContain('After')
  })

  it('so does the milestone on Home, the large one, but for what asks, is worked on or waits', async () => {
    const fake = programme()
    for (const key of [58, 62, 72]) after(fake, key, 71)
    const started = await start({ fake, mount: false, now: NOW })
    host = started.host
    world = started.fake
    await host.mountWidget('milestone', { milestone: 'sa' }, { size: 'L', w: 296, h: 246 } as never)
    await host.settle()
    const said = Object.fromEntries((host.items('pieces') as Payload[]).map((r) => [r.key, r.after]))
    expect(said).toMatchObject({ 'KAN-73': 'After KAN-70 and KAN-72', 'KAN-58': '', 'KAN-62': '', 'KAN-72': '' })
    // Those words are cut before the title, and take no room where there are none.
    const room = Object.fromEntries((host.items('pieces') as Payload[]).map((r) => [r.key, [r.share, r.follows]]))
    expect(room).toMatchObject({ 'KAN-73': [0, true], 'KAN-58': [1, false], 'KAN-62': [1, false] })
  })
})
