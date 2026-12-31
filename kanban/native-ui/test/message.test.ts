/** What the Chat shows for tickets that were made or moved: from what the calls said, then from the board. */
import type { JsonValue } from '@iii-dev/native-ui'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, inject, it } from 'vitest'
import { placesOf, words } from '../src/told'

const COLUMNS = [
  ['backlog', 'Backlog'],
  ['todo', 'To do'],
  ['in_progress', 'In progress'],
  ['in_review', 'In review'],
  ['done', 'Done'],
  ['canceled', 'Canceled'],
].map(([id, label]) => ({ id, label }))

const CRITERIA = ['Card number checked', 'Balance on the receipt', 'Works on a phone'].map((text, i) => ({
  id: `c${i}`,
  text,
  met: i === 0,
}))

const ticket = (n: number, status: string, more: Record<string, JsonValue> = {}) => ({
  id: `id-${n}`,
  key: `ACME-${n}`,
  title: n === 23 ? 'Gift cards at checkout' : `Ticket ${n}`,
  status,
  priority: 'low',
  assignee: null,
  criteria: [],
  comments: [],
  activity: [],
  children: [],
  ...more,
})

const call = (fn: 'create' | 'move', output: JsonValue) => ({ fn: `kanban::ticket::${fn}`, input: {}, output })

type Asked = [string, Record<string, unknown>]

/** A board whose ticket 23 is `now`; `down`: it can't be asked. */
async function chat(now: ReturnType<typeof ticket> | null, { down = false } = {}) {
  const asked: Asked[] = []
  let board = now
  const says = (fn: string, answer: (a: Record<string, unknown>) => unknown) => ({
    [fn]: (a: unknown) => {
      asked.push([fn, a as Record<string, unknown>])
      if (down) throw new Error('No board')
      return answer(a as Record<string, unknown>)
    },
  })
  const h = await createTestHost({
    bundle: inject('bundle'),
    ns: 'kanban',
    calls: {
      ...says('kanban::config::info', () => ({ columns: COLUMNS })),
      ...says('kanban::ticket::get', () => board),
      ...says('kanban::ticket::move', (a) => (board = { ...board, status: a.status } as never)),
      ...says('kanban::ticket::criterion', (a) => {
        board = {
          ...board,
          criteria: board?.criteria.map((c: { id: string }) => (c.id === a.criterion ? { ...c, met: a.met } : c)),
        } as never
        return {}
      }),
    },
  })
  return { h, asked, set: (t: ReturnType<typeof ticket>) => (board = t) }
}

const texts = (h: TestHost) => h.findAll({ type: 'Text' }).map((n) => h.prop(n.id, 'text'))

describe('a ticket', () => {
  it('is declared for the two functions that put one in a column, and only reads by itself', async () => {
    const { h } = await chat(null)
    expect(h.ready.messages).toEqual([
      {
        id: 'ticket',
        of: ['kanban::ticket::create', 'kanban::ticket::move'],
        when: 'done',
        catalog: 10,
        reads: ['kanban::ticket::get', 'kanban::config::info'],
      },
    ])
  })

  it('is in its column, with whose it is and how much of it is true', async () => {
    const made = ticket(23, 'todo', { assignee: 'user', criteria: CRITERIA })
    const { h } = await chat(made)
    await h.mountMessage('ticket', [call('create', made)])
    expect(h.prop('places', 'titles')).toEqual(['To do', 'In progress', 'Done'])
    expect(h.prop('places', 'at')).toBe(0)
    expect(h.prop('head', 'code')).toBe('ACME-23')
    expect(texts(h)).toEqual(expect.arrayContaining(['Gift cards at checkout', 'You', '1 of 3', 'Works on a phone']))
  })

  it('that moved since the call is where it is now, and in another column that one is there too', async () => {
    const { h } = await chat(ticket(23, 'in_review'))
    await h.mountMessage('ticket', [call('create', ticket(23, 'todo'))])
    expect(h.prop('places', 'titles')).toEqual(['To do', 'In progress', 'In review', 'Done'])
    expect(h.prop('places', 'at')).toBe(2)
  })

  it('stays as the call said when the board can’t be asked', async () => {
    const { h } = await chat(null, { down: true })
    await h.mountMessage('ticket', [call('create', ticket(23, 'todo')), call('move', ticket(23, 'in_progress'))])
    expect(h.prop('places', 'titles')).toEqual(['To do', 'In progress', 'Done'])
    expect(h.prop('places', 'at')).toBe(1)
    expect(h.errors).toEqual([])
  })

  it('goes where the person presses, once the board said so', async () => {
    const { h, asked } = await chat(ticket(23, 'todo'))
    await h.mountMessage('ticket', [call('create', ticket(23, 'todo'))])
    expect(asked.map(([fn]) => fn)).not.toContain('kanban::ticket::move')
    await h.select('places', 2)
    expect(asked.at(-1)).toEqual(['kanban::ticket::move', { id: 'id-23', status: 'done', actor: 'user' }])
    expect(h.prop('places', 'at')).toBe(2)
  })

  it('pressed twice quickly goes to the column that was pressed, though the others moved', async () => {
    const { h, asked } = await chat(ticket(23, 'in_review'))
    await h.mountMessage('ticket', [call('create', ticket(23, 'in_review'))])
    // The board's own columns came after the usual ones, in another order.
    await h.tick(700)
    expect(h.prop('places', 'titles')).toEqual(['To do', 'In progress', 'In review', 'Done'])
    const moves = () =>
      asked.filter(([fn]) => fn === 'kanban::ticket::move').map(([, a]) => (a as { status: string }).status)
    await h.select('places', 1)
    await h.settle()
    await h.tick(150)
    // Three columns share the width now: the pointer that was on the second of four is on the first.
    expect(h.prop('places', 'titles')).toEqual(['To do', 'In progress', 'Done'])
    await h.select('places', 0).catch(() => {})
    await h.settle()
    expect(moves()).toEqual(['in_progress'])
    expect(h.prop('places', 'at')).toBe(1)
    await h.tick(700)
    await h.select('places', 0)
    await h.settle()
    expect(moves()).toEqual(['in_progress', 'todo'])
  })

  it('has a box for each thing that has to be true, which the person ticks', async () => {
    const made = ticket(23, 'todo', { criteria: CRITERIA })
    const { h, asked } = await chat(made)
    await h.mountMessage('ticket', [call('create', made)])
    const [, second] = h.findAll({ type: 'Checkbox' })
    await h.toggle(second.id)
    expect(asked).toContainEqual([
      'kanban::ticket::criterion',
      { id: 'id-23', criterion: 'c1', met: true, actor: 'user' },
    ])
    expect(h.prop('met', 'text')).toBe('2 of 3')
  })

  it('follows what anybody does with it, and nothing else', async () => {
    const { h, asked, set } = await chat(ticket(23, 'todo'))
    await h.mountMessage('ticket', [call('create', ticket(23, 'todo'))])
    const before = asked.length
    const heard = (t: JsonValue) =>
      h.emitObserved('kanban::on-change', { event: 'ticket.moved', ticket: t, activity: null, comment: null })
    await heard(ticket(9, 'done'))
    expect(asked.length).toBe(before)
    set(ticket(23, 'done'))
    await heard(ticket(23, 'done'))
    expect(h.prop('places', 'at')).toBe(2)
  })

  it('its key opens it on the board', async () => {
    const { h } = await chat(ticket(23, 'todo'))
    await h.mountMessage('ticket', [call('create', ticket(23, 'todo'))])
    await h.press('head')
    expect(JSON.stringify(h.messages)).toContain('ACME-23')
  })

  it('a compact answer and one that isn’t a ticket: the first is a ticket, the second keeps its row', async () => {
    const { criteria: _, ...compact } = ticket(23, 'todo')
    const { h } = await chat(null, { down: true })
    await h.mountMessage('ticket', [call('create', compact)])
    expect(h.prop('places', 'at')).toBe(0)
    await h.mountMessage('ticket', [call('create', null)])
    const roots = h.findAll({ type: 'Message' })
    expect(h.prop(roots[1].id, 'left')).toEqual([0])
  })
})

describe('several tickets of one answer', () => {
  it('are a list, each where the calls left it', async () => {
    const { h } = await chat(null, { down: true })
    const calls = [23, 24, 25].map((n) => call('create', ticket(n, 'todo')))
    await h.mountMessage('ticket', [...calls, call('move', ticket(24, 'in_progress'))])
    const rows = h.findAll({ type: 'ListRow' })
    expect(rows.map((r) => [h.prop(r.id, 'title'), h.prop(r.id, 'subtitle')])).toEqual([
      ['Gift cards at checkout', 'ACME-23, To do'],
      ['Ticket 24', 'ACME-24, In progress'],
      ['Ticket 25', 'ACME-25, To do'],
    ])
  })
})

describe('the words and the columns', () => {
  it('each ticket is a line, as it was left', () => {
    const t = (n: number, status: string) => ({
      id: `${n}`,
      key: `ACME-${n}`,
      title: `T${n}`,
      status,
      assignee: null,
      criteria: null,
      deleted: false,
    })
    expect(words([t(1, 'todo'), t(2, 'in_review'), t(1, 'done')])).toBe('ACME-1 T1: Done\nACME-2 T2: In review')
  })

  it('of a board with columns of its own, the first, the middle and the last, and where it is', () => {
    const own = ['new', 'cooking', 'plating', 'served', 'paid'].map((id) => ({ id, label: id.toUpperCase() })) as never
    expect(placesOf(own, 'cooking').map((c) => c.id)).toEqual(['new', 'cooking', 'plating', 'paid'])
    expect(placesOf(own, 'eaten').at(-1)).toMatchObject({ id: 'eaten', label: 'Eaten' })
  })
})
