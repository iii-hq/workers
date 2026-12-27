/** A field is the person's while they type: what they typed so far starts something, and nothing of it takes the field away. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { begun, file, giveBegin, REPOS, repo } from './begin'
import { lossy, WRITE } from './changes'
import { farm, giveComputers } from './computers'
import { app, called, DESK, FOLD, hold, PHONE, provided, read, tagged, type Worker, worker } from './fake'
import { asked, asking, feed, line, mended, withHands } from './hands'
import { giveInside, type Inside, inside } from './inside'
import { answerSaid, LOGS, show } from './logs'
import { edits, keys, pass, shown, slowly, types } from './typing'
import { giveUp, rising } from './up'
import { type Json, status, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const there = (tag: string) => tagged(host, tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const sent = () => called(host, WRITE).map((p) => p.body)
const near = (value: unknown) => ({ workers: { notify: { near_km: value } } })
const isConfig = (p: Json) => String(p.path).endsWith('/config')
const refuses = (w: Worker, message: string, code = 'INVALID') => {
  const was = w.more[WRITE]
  w.more[WRITE] = () => ({ status: 422, body: { error: { code, message } } })
  return () => {
    w.more[WRITE] = was
  }
}
async function open(of: Inside = inside(), w = giveInside(worker(world()), of), id = 'cour-prod', env: Json = FOLD) {
  host = await app(w, { env })
  await host.mount('config', { id })
  await host.tick(300)
  return w
}
const draft = (of: Inside, id = 'cour-prod') => of.config[id].draft
/** What stands beside the hold, and whether it can be held. */
const foot = () => [read(host, 'foot')[1], host.prop('apply', 'enabled') ?? true]

describe('what a worker is told, typed with pauses', () => {
  // The answer comes before the next key, between two of them, and after more than one.
  it.each([50, 700, 3000])('keeps its field while each value is saved, which takes %i ms', async (ms) => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const saves = slowly(w, WRITE, ms)
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [3, 30, 3, 32, 325])
    await pass(host, w, 10_000)
    expect(draft(of)).toEqual([['notify', 'near_km', 325]])
    // One at a time, and of what was typed meanwhile only the newest.
    expect([saves.most(), sent().at(-1)]).toEqual([1, near(325)])
    expect(sent().length).toBe(ms > 2000 ? 3 : 5)
    expect([said(), foot()]).toEqual([[], ['app restarts', true]])
  })
  it('is the same field when it is typed back to the value in use', async () => {
    const of = inside()
    const w = await open(of)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [3, 2, 25, 2])
    await pass(host, w, 1000)
    expect([draft(of), there('foot'), there('exact')]).toEqual([[], false, true])
  })
  it('has every row of a list that was typed in', async () => {
    const of = inside()
    of.config['cour-prod'].workers[1].fields.push({
      key: 'zones',
      from: ['a', 'b'],
      source: 'default',
      applies: 'live',
    })
    const w = giveInside(worker(world()), of)
    slowly(w, WRITE, 2000)
    await open(of, w)
    await host.press('all-fields')
    await host.press('field:api zones')
    await edits(host, w, 'exact', [0], ['n', 'north'])
    await edits(host, w, 'exact', [1], ['s', 'south'])
    await pass(host, w, 10_000)
    expect(draft(of)).toEqual([['api', 'zones', ['north', 'south']]])
  })
  it('may be a field after another: each value gets there, one at a time', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const saves = slowly(w, WRITE, 2000)
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    const first = host.find('exact').id
    await host.press('field:http timeout_ms')
    // Its own: the app would go on showing what was typed in the one before.
    expect([host.find('exact').id === first, shown(host, 'exact')]).toEqual([false, 8000])
    await edits(host, w, 'exact', [], [900])
    await host.press('field:notify near_km')
    expect(shown(host, 'exact')).toBe(30)
    await pass(host, w, 10_000)
    expect([draft(of).sort(), saves.most()]).toEqual([
      [
        ['http', 'timeout_ms', 900],
        ['notify', 'near_km', 30],
      ],
      1,
    ])
  })
  it.each<[string, number, number[]]>([
    ['each reading takes 900 ms', 900, [0, 1, 2]],
    ['the one of the minute 2 seconds', 2000, [1]],
  ])('is what the field shows, whatever was read before it was saved and comes after: %s', async (_, ms, which) => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    await open(of, w)
    await host.press('field:notify near_km')
    // One after `3` is saved, then the one that is due, and one after `30` is.
    let nth = 0
    slowly(w, 'iii-cloud::api', ms, { of: (p) => isConfig(p) && which.includes(nth++) })
    // The minute is over: it is read again just as the person types.
    await pass(host, w, 59_300)
    await edits(host, w, 'exact', [], [3, 30])
    for (let i = 0; i < 30; i++) {
      await pass(host, w, 100)
      expect([shown(host, 'exact'), host.prop('ruler', 'value')]).toEqual([30, 30])
    }
    expect(nth).toBe(3)
  })
  it('keeps its field also when what is typed looks like a secret, and it is told there', async () => {
    const of = inside()
    const w = await open(of)
    await host.press('field:notify greeting')
    const text = 'https://maps.example/?token=made-up-0f9d'
    await edits(host, w, 'exact', [], ['https://maps.example', text.slice(0, -4), text])
    await pass(host, w, 1000)
    expect(draft(of)).toEqual([['notify', 'greeting', text]])
    expect(read(host, 'row:notify greeting').join()).toContain('It may be a secret, so it isn’t shown')
    // Once it is left it is shown nowhere.
    await host.press('field:notify greeting')
    expect([there('exact'), JSON.stringify(host.tree()).includes('0f9d')]).toEqual([false, false])
  })
})

describe('the ruler of what a worker is told', () => {
  it('stays where the finger left it, and can be moved again at once', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const saves = slowly(w, WRITE, 1500)
    await open(of, w)
    await host.press('field:notify near_km')
    const ruler = host.find('ruler').id
    const is = () => [host.find('ruler').id, host.prop('ruler', 'enabled') ?? true, host.prop('ruler', 'value')]
    for (const [i, km] of [3, 1, 4, 0].entries()) {
      await host.slide('ruler', km)
      await pass(host, w, i % 2 ? 1200 : 400)
      expect(is()).toEqual([ruler, true, km])
      expect(shown(host, 'exact')).toBe(km)
    }
    // A finger still on it when the answer comes.
    await host.emit(ruler, 'change', [2])
    await pass(host, w, 5000)
    expect(host.prop('ruler', 'value')).toBe(2)
    expect([draft(of), saves.most()]).toEqual([[['notify', 'near_km', 0]], 1])
  })
  it('and a value it had put another one in the field that has the cursor', async () => {
    const w = await open()
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    const field = host.find('exact').id
    await host.press('had:7')
    // The app leaves its own text in a field with the cursor: it is another field.
    expect([host.find('exact').id === field, shown(host, 'exact')]).toEqual([false, 4])
    const next = host.find('exact').id
    await host.slide('ruler', 3)
    expect([host.find('exact').id === next, shown(host, 'exact')]).toEqual([false, 3])
  })
})

describe('the hold, while something typed isn’t saved', () => {
  it('is closed and says why, and opens with what iii cloud has by then', async () => {
    const of = inside()
    draft(of).push(['http', 'timeout_ms', 1000])
    const w = giveInside(worker(world()), of)
    slowly(w, WRITE, 900)
    await open(of, w)
    expect(foot()).toEqual(['Read at once, nothing restarts', true])
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [3])
    expect(foot()).toEqual(['Saving what you typed', false])
    // The finger that comes down just then, and what is typed while it stays.
    await edits(host, w, 'exact', [], [30])
    expect(foot()).toEqual(['Saving what you typed', false])
    await pass(host, w, 5000)
    expect([foot(), read(host, 'changes')]).toEqual([
      ['app restarts', true],
      ['http timeout_ms', '8000 →', '1000 ms', 'notify near_km', '2 →', '30 km'],
    ])
    await hold(host, 'apply')
    await pass(host, w, 3000)
    expect([sent().at(-1), of.config['cour-prod'].versions.at(-1)?.set]).toEqual([
      { expected_version: 9 },
      [
        ['http', 'timeout_ms', 1000],
        ['notify', 'near_km', 30],
      ],
    ])
  })
  it('closes the way back to a version as well', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    slowly(w, WRITE, 2000)
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    await host.select('version', (host.prop('version', 'options') as string[]).indexOf('7'))
    await pass(host, w, 100)
    expect([read(host, 'foot')[1], host.prop('go-back', 'enabled')]).toEqual(['Saving what you typed', false])
    await pass(host, w, 5000)
    expect([read(host, 'foot')[1], host.prop('go-back', 'enabled')]).toEqual(['app restarts', true])
  })
  it('sends nothing when the finger is on it as something is typed', async () => {
    const of = inside()
    draft(of).push(['notify', 'near_km', 3])
    const w = await open(of)
    await host.hold('apply', ['start'])
    await host.edit('exact', [], 30)
    await pass(host, w, 2000)
    expect(sent()).toEqual([near(30)])
    expect(said()).toEqual(['It changed meanwhile. Nothing was sent.'])
  })
  it.each(['apply', 'drop'])('where a press is enough, it is said that it came too early: %s', async (tag) => {
    const of = inside()
    of.config['cour-stg'] = { ...inside().config['cour-prod'], draft: [['notify', 'near_km', 3]] }
    const w = giveInside(worker(world()), of)
    slowly(w, WRITE, 900)
    await open(of, w, 'cour-stg')
    const { id } = host.find(tag)
    // The app sends what is in the field, and then the press.
    await host.edit('exact', [], 30)
    await host.emit(id, 'press', [])
    await pass(host, w, 3000)
    expect([sent(), said()]).toEqual([[near(30)], ['Saving what you typed. Nothing was sent.']])
    expect(shown(host, 'exact')).toBe(30)
  })
})

describe('a value that couldn’t be saved', () => {
  const WHY = 'What you typed in notify near_km isn’t saved: workers.notify.near_km must be under 100.'
  const refused = async (of = inside()) => {
    const w = giveInside(worker(world()), of)
    const takes = refuses(w, 'workers.notify.near_km must be under 100.')
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [3, 300])
    return { w, takes }
  }
  it('stays in its field, which says why, and keeps the hold closed until it is saved', async () => {
    const of = inside()
    draft(of).push(['http', 'timeout_ms', 1000])
    const { w, takes } = await refused(of)
    expect([read(host, 'typed'), host.prop('typed', 'tone'), said()]).toEqual([[WHY], 'danger', []])
    expect(foot()).toEqual(['What you typed in notify near_km isn’t saved', false])
    await pass(host, w, 120_000)
    expect([shown(host, 'exact'), foot()[1]]).toEqual([300, false])
    takes()
    await host.press('save-again')
    await pass(host, w, 1000)
    expect([draft(of).at(-1), foot(), there('save-again')]).toEqual([
      ['notify', 'near_km', 300],
      ['app restarts', true],
      false,
    ])
  })
  it('or taken back', async () => {
    const of = inside()
    draft(of).push(['http', 'timeout_ms', 1000])
    await refused(of)
    const { id } = host.find('exact')
    await host.press('take-back')
    expect([shown(host, 'exact'), host.find('exact').id === id]).toEqual([2, false])
    expect([foot(), draft(of), there('take-back')]).toEqual([
      ['Read at once, nothing restarts', true],
      [['http', 'timeout_ms', 1000]],
      false,
    ])
  })
  it('gives way to the next key', async () => {
    const of = inside()
    const { w, takes } = await refused(of)
    takes()
    await edits(host, w, 'exact', [], [30])
    await pass(host, w, 1000)
    expect([read(host, 'typed').join().includes('isn’t saved'), draft(of)]).toEqual([
      false,
      [['notify', 'near_km', 30]],
    ])
  })
  it('is told in its row as well, once another one is open', async () => {
    await refused()
    await host.press('field:http timeout_ms')
    expect(read(host, 'typed').join()).not.toContain('isn’t saved')
    expect(read(host, 'field:notify near_km')[1]).toBe('not saved')
    await host.press('field:notify near_km')
    expect([read(host, 'typed'), shown(host, 'exact')]).toEqual([[WHY], 300])
  })
  it('without the engine waits for the person as well', async () => {
    const of = inside()
    const w = await open(of)
    await host.press('field:notify near_km')
    await host.env({ online: false })
    await edits(host, w, 'exact', [], [30])
    expect(read(host, 'typed')).toEqual(['What you typed in notify near_km isn’t saved: the engine isn’t connected.'])
    await host.env({ online: true })
    await host.press('save-again')
    await pass(host, w, 1000)
    expect([draft(of), said()]).toEqual([[['notify', 'near_km', 30]], []])
  })
  it('somebody else changed at that moment is not taken for theirs', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const was = w.more[WRITE]
    w.more[WRITE] = (p, h) => {
      const gave = was(p, h)
      of.config['cour-prod'].draft = [['notify', 'near_km', 7]]
      return gave
    }
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    expect(read(host, 'typed')).toEqual(['What you typed in notify near_km isn’t saved: it is 7 km in the draft now.'])
    expect([shown(host, 'exact'), foot()[1]]).toEqual([30, false])
  })
})

describe('a value nobody answered about', () => {
  it.each([true, false])('is asked for again, as the same change, before the next goes: taken %s', async (took) => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const did = lossy(w, 'connection_lost', took)
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [3, 30], [1000])
    expect(there('apply')).toBe(false)
    await pass(host, w, 20_000)
    const all = called(host, WRITE)
    // The first is settled before the next: else it might come after it, and be what is applied.
    const threes = all.filter((p) => JSON.stringify(p.body).includes(':3}'))
    expect(new Set(threes.map((p) => p.idempotency_key)).size).toBe(1)
    expect([all.at(-1)?.body, draft(of), did]).toEqual([near(30), [['notify', 'near_km', 30]], expect.anything()])
    expect(foot()).toEqual(['app restarts', true])
  })
  it('for as long as nobody knows it stays, and is said', async () => {
    const w = giveInside(worker(world()), inside())
    w.more[WRITE] = () => {
      throw new HostError('connection_lost', 'The connection dropped')
    }
    await open(inside(), w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    expect(read(host, 'typed')).toEqual(['No answer yet. It is asked again.'])
    await pass(host, w, 10 * 60_000)
    expect(read(host, 'typed')).toEqual(['What you typed in notify near_km isn’t saved: it didn’t go through.'])
    expect([shown(host, 'exact'), there('save-again')]).toEqual([30, true])
  })
})

describe('what is typed while the changes are applied', () => {
  it.each(['answered', 'lost'])('waits until that is known: %s', async (how) => {
    const of = inside()
    draft(of).push(['notify', 'near_km', 3])
    const w = giveInside(worker(world()), of)
    await open(of, w)
    if (how === 'lost') lossy(w, 'connection_lost', false)
    else slowly(w, WRITE, 2000)
    await host.hold('apply', ['start'])
    await host.tick(1000)
    await host.press('field:http timeout_ms')
    await edits(host, w, 'exact', [], [900])
    expect(sent()).toEqual([{ expected_version: 9 }])
    await pass(host, w, how === 'lost' ? 100_000 : 0)
    // It might still come through, and would take along what nobody held a finger for.
    if (how === 'lost') expect([sent().length, foot()]).toEqual([1, [expect.stringMatching(/^No answer yet/), false]])
    await pass(host, w, 100_000)
    expect(sent()).toEqual([{ expected_version: 9 }, { workers: { http: { timeout_ms: 900 } } }])
    expect(shown(host, 'exact')).toBe(900)
  })
})

describe('what was typed, once the page is left', () => {
  const typed = async (w: Worker, of: Inside) => {
    host = await app(w, { env: FOLD })
    const page = await host.mount('config', { id: 'cour-prod' })
    await host.tick(300)
    await host.press('field:notify near_km')
    await host.edit('exact', [], 3)
    await host.edit('exact', [], 30)
    expect(draft(of)).toEqual([])
    await host.unmount(page)
  }
  it('is still sent, the newest too', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    slowly(w, WRITE, 900, { end: true })
    await typed(w, of)
    await pass(host, w, 5000)
    expect([draft(of), said()]).toEqual([[['notify', 'near_km', 30]], []])
  })
  it('or said, with where it was, and is there for who comes back', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    refuses(w, 'workers.notify.near_km must be under 10.')
    slowly(w, WRITE, 900)
    await typed(w, of)
    await host.mount('config', { id: 'supp-prod' })
    await pass(host, w, 5000)
    expect(said()).toEqual([
      'courier production: What you typed in notify near_km isn’t saved: workers.notify.near_km must be under 10.',
    ])
    await host.mount('config', { id: 'cour-prod' })
    await host.tick(300)
    expect(read(host, 'field:notify near_km')[1]).toBe('not saved')
    await host.press('field:notify near_km')
    expect([shown(host, 'exact'), there('take-back')]).toEqual([30, true])
  })
  it('is asked for no more once another person signs in, who can type', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    const was = w.more[WRITE]
    w.more[WRITE] = () => {
      throw new HostError('timeout', 'No answer')
    }
    // Each try takes 25 seconds, and then nobody knows.
    slowly(w, WRITE, 25_000)
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    const { connection } = status() as { connection: Json }
    w.status = status({
      connection: { ...connection, user: { id: 'user-leo', name: 'Leo', email: 'leo@acme.example' } },
    })
    await pass(host, w, 31_000)
    const asked = sent().length
    w.more[WRITE] = was
    await pass(host, w, 120_000)
    expect([sent().length, draft(of)]).toEqual([asked, []])
    if (!there('exact')) await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [44])
    await pass(host, w, 10_000)
    expect([sent().slice(asked), draft(of)]).toEqual([[near(44)], [['notify', 'near_km', 44]]])
  })
  it('is another person’s to nobody', async () => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    refuses(w, 'No.')
    await open(of, w)
    await host.press('field:notify near_km')
    await edits(host, w, 'exact', [], [30])
    const { connection } = status() as { connection: Json }
    w.status = status({
      connection: { ...connection, user: { id: 'user-leo', name: 'Leo', email: 'leo@acme.example' } },
    })
    await pass(host, w, 40_000)
    expect([shown(host, 'exact'), read(host, 'typed').join().includes('isn’t saved')]).toEqual([2, false])
  })
})

describe('every other field', () => {
  const NAME = 'CHAT_WEBHOOK_SECRET'
  type Case = [text: string, tag: string, word: string, get: (env: Json) => Promise<Worker>]
  /** All that is read takes a moment, and what the page reads again comes while the person types. */
  const at = async (w: Worker, env: Json, page: string, params: Json, wait = 6000) => {
    for (const fn of Object.keys(w.more)) if (fn !== WRITE) slowly(w, fn, 700)
    host = await app(w, { env })
    await host.mount(page, params as never)
    await pass(host, w, wait)
    return w
  }
  const press = async (w: Worker, ...tags: string[]) => {
    for (const tag of tags) {
      if (there(tag)) await host.press(tag)
      await pass(host, w, 2500)
    }
  }
  const all = () => {
    const w = giveInside(worker(world(), { without: new Set() }), inside())
    Object.assign(w.more, LOGS, { 'iii-cloud::logs::said': (p: unknown) => answerSaid(p as Json) })
    return w
  }
  const begins = (tag: string) => async (env: Json) => {
    const many = Array.from({ length: 30 }, (_, i) => repo(`tool-${i}`, [file('worker-compose.yaml', ['api'])]))
    const w = await at(giveBegin(worker(world()), begun({ repos: [...REPOS, ...many] })), env, 'new', {})
    await host.select('sentence', tag as never)
    await press(w, 'name:other')
    return w
  }
  /** Every view of the log has the field in it, but the short one of a phone; and side by side they stand where there is room. */
  const looks = (view: Parameters<typeof show>[1]) => async (env: Json) => {
    const w = await at(all(), env, 'logs', { id: 'cour-prod' })
    if (view !== 'In short') await show(host, view)
    await pass(host, w, 3000)
    if (!there('search-field')) await press(w, 'search')
    return w
  }
  const setting = (word: string) => async (env: Json) => {
    const w = await at(all(), env, 'settings', { id: 'cour-prod' })
    for (let i = 0; !host.findAll('word').length && i < 6; i++)
      if (there(`sentence:${i}`)) await host.select(`sentence:${i}`, word as never).catch(() => undefined)
    return w
  }
  const CASES: Case[] = [
    [
      'a secret',
      'value-field',
      'made-up-0f9d',
      async (env) => {
        const w = await at(all(), env, 'values', { id: 'supp-prod' })
        await press(w, 'missing-one')
        return w
      },
    ],
    [
      'a value a version waits for',
      `field:${NAME}`,
      'made-up-0f9d',
      async (env) => {
        const w = await at(all(), env, 'deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' })
        await press(w, `type:${NAME}`)
        return w
      },
    ],
    [
      'the same on the first page',
      `value:${NAME}`,
      'made-up-0f9d',
      async (env) => {
        const w = await at(all(), env, 'root', {})
        if (!there(`value:${NAME}`)) await press(w, 'env:supp-prod')
        return w
      },
    ],
    [
      'the same on the way to production',
      'field:GIFT_CARD_SIGNING_KEY',
      'made-up-0f9d',
      async (env) => {
        const of = inside()
        const w = worker(rising())
        giveUp(w, of)
        await at(w, env, 'up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' })
        await press(w, 'stop:6b12ef9', 'type:GIFT_CARD_SIGNING_KEY')
        return w
      },
    ],
    ['the command that builds it', 'word', 'pnpm build:all', setting('build')],
    ['how long it may take', 'word', '45s', setting('timeout')],
    ['its name', 'word', 'courier-live', setting('name')],
    [
      'an address',
      'host',
      'https://shop.example/',
      async (env) => {
        const w = await at(all(), env, 'domains', { id: 'cour-prod' })
        await press(w, 'add')
        return w
      },
    ],
    [
      'an answer to an agent, who goes on writing',
      'own:0',
      'Keep them for two days',
      async (env) => {
        const row = asking()
        let n = 0
        const lines = () => Array.from({ length: ++n }, (_, i) => line(`l${i}`, 'assistant', `Read file ${i}`))
        const w = withHands(worker(mended(false)), () => [row], { feed: () => feed([asked()], lines()) })
        await at(w, env, 'agent', { id: row.id })
        await press(w, 'write:0')
        return w
      },
    ],
    [
      'the folder its code goes to',
      'path',
      '~/code/courier',
      (env) =>
        at(
          giveInside(worker(world(), { without: new Set(), status: status({ folders: [] }) }), inside()),
          env,
          'code',
          { env: 'cour-prod' },
        ),
    ],
    [
      'the name of a computer',
      'name',
      'workshop',
      (env) => {
        const w = worker(world())
        giveComputers(w, farm({}))
        return at(w, env, 'computer-new', { team: 'team-acme' })
      },
    ],
    ['one of many repositories', 'find-repo', 'loyal', begins('repo')],
    ['the name of a first environment', 'name', 'production-eu', begins('env')],
    ['the words a log is searched for, in short', 'search-field', 'push service', looks('In short')],
    ['the same in every line', 'search-field', 'parcels', looks('Every line')],
    ['the same side by side', 'search-field', 'parcels', looks('Side by side')],
  ]
  describe.each([
    ['a phone', PHONE],
    ['a foldable', FOLD],
    ['a desk', DESK],
  ] as const)('on %s', (_, env) => {
    const not = env === PHONE ? 'in short' : env === FOLD ? 'side by side' : 'nowhere'
    const here = CASES.filter(([text]) => !text.endsWith(not))
    it.each(here)('is the same one all along: %s', async (_, tag, word, get) => {
      const w = await get(env)
      if (!host.findAll(tag).length) throw new Error(`no ${tag} in ${tagged(host, '').join(' ')}`)
      await types(host, w, tag, keys(word))
      const field = host.find(tag).id
      // And all that is read again within two minutes.
      await pass(host, w, 130_000)
      expect([host.find(tag).id, host.prop(tag, 'value'), host.prop(tag, 'enabled') ?? true]).toEqual([
        field,
        word,
        true,
      ])
      expect(called(host, WRITE)).toEqual([])
    })
  })
  it.each<[string, string, number[], () => Promise<Worker>]>([
    [
      'the size of a machine',
      'size',
      [2, 3, 2, 4],
      () => at(giveInside(worker(world()), inside()), PHONE, 'machine', { id: 'cour-prod', group: 'live' }),
    ],
    [
      'the disk of a computer',
      'disk',
      [30, 60, 40],
      () => {
        const w = worker(world())
        giveComputers(w, farm({}))
        return at(w, PHONE, 'computer-new', { team: 'team-acme' })
      },
    ],
  ])('stays where the finger left it: %s', async (_, tag, stops, get) => {
    const w = await get()
    const { id } = host.find(tag)
    for (const [i, stop] of stops.entries()) {
      await host.slide(tag, stop)
      await pass(host, w, i % 2 ? 1200 : 400)
      expect([host.find(tag).id, host.prop(tag, 'enabled') ?? true, host.prop(tag, 'value')]).toEqual([id, true, stop])
    }
    await pass(host, w, 130_000)
    expect([host.find(tag).id, host.prop(tag, 'value')]).toEqual([id, stops.at(-1)])
  })
  it('has what is typed in it while another value is given', async () => {
    const w = giveInside(worker(world(), { without: new Set() }), inside())
    const [waits] = w.cloud.deployments['supp-prod']
    const [issue] = waits.plan_issues as Json[]
    const path = 'containers.inbox.environment.CHAT_TOKEN'
    waits.plan_issues = [issue, { ...issue, location: { file: 'worker-compose.yaml', path } }]
    w.more['iii-cloud::secret::provide'] = (p) => provided({ name: p.name, environment_id: p.environment_id })
    await at(w, PHONE, 'root', {})
    await host.type(`value:${NAME}`, 'made-up-0f9d')
    await host.press(`give:${NAME}`)
    await types(host, w, 'value:CHAT_TOKEN', keys('another-made-up'))
    expect([there(`value:${NAME}`), host.prop('value:CHAT_TOKEN', 'value')]).toEqual([false, 'another-made-up'])
  })
})
