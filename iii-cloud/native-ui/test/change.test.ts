/** What became of a change, for every change there is: it was done, it was refused, or nobody knows, and then a reading says it. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { lasts } from '../src/model/became'
import { CASES, type Case, later, lossy, plain, WRITE } from './changes'
import { app, called, hold, read, type Worker, worker } from './fake'
import { hand, mended, withHands } from './hands'
import { giveInside, inside } from './inside'
import { world } from './world'

let host: TestHost
let page: number
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const MAYBE = 'It may have gone through.'

const open = async (c: Case, code: string, took: boolean, edit?: (w: Worker) => void) => {
  const w = c.make ? c.make() : plain()()
  edit?.(w)
  const did = lossy(w, code, took)
  host = await app(w, {})
  page = await host.mount(...c.page)
  await host.tick(600)
  await c.ask(host)
  await host.tick(300)
  return { w, did }
}
/** What it says at once, where it says it. */
const first = (c: Case) => (c.tag ? read(host, c.tag)[0] : said()[0])

describe.each(Object.entries(CASES))('%s, whose answer got lost', (_, c) => {
  it.each(['timeout', 'connection_lost', 'CLOUD_UNREACHABLE'])('is never said to have failed: %s', async (code) => {
    const { did } = await open(c, code, true)
    expect([first(c), did.length]).toEqual([`No answer about ${c.about}. ${MAYBE}`, 1])
    // And then it is read again, and said.
    await host.tick(10_000)
    expect(said().at(-1)).toBe(later(c, `It went through. ${c.done}`))
    // Nothing more is said of it, however long it stays.
    const all = said().length
    await host.tick(6 * 60_000)
    expect([said().length, did.length]).toEqual([all, 1])
  })
  it('is said not to have gone through once that is sure, and may be asked for again', async () => {
    const { did } = await open(c, 'connection_lost', false)
    expect([first(c), did]).toEqual([`No answer about ${c.about}. ${MAYBE}`, []])
    // The worker may still be at it.
    await host.tick(lasts() - 2000)
    expect(said().at(-1) ?? '').not.toContain('didn’t go through')
    await host.tick(2000)
    expect(said().at(-1)).toBe(later(c, `${c.not}: it didn’t go through`))
    await host.unmount(page)
    page = await host.mount(...c.page)
    await host.tick(600)
    await c.ask(host)
    await host.tick(300)
    // Should iii cloud take the first one after all, it is still one.
    const keys = called(host, WRITE).map((p) => p.idempotency_key)
    expect([did.length, keys.length, new Set(keys).size]).toEqual([1, 2, 1])
  })
})

describe('a reading that can’t be made out', () => {
  it.each(Object.entries(CASES))('is no sign that it wasn’t done: %s', async (_name, c) => {
    const { w } = await open(c, 'timeout', true, (w) => {
      const api = w.more['iii-cloud::api']
      // What is still on its way when the change is sent is answered as ever.
      w.more['iii-cloud::api'] = (p, h) =>
        called(h, WRITE).length ? { status: 200, body: { changed: 'its shape' } } : api(p, h)
    })
    await host.tick(6 * 60_000)
    expect(called(host, WRITE)).toHaveLength(1)
    expect(w.cloud.writes.length).toBeLessThanOrEqual(1)
    expect(said().join(' ')).not.toContain('didn’t go through')
    expect(said().join(' ')).not.toContain('It went through')
  })
})

describe('what is said after the page was left', () => {
  /** Every one that says where it is, but by its answer and not by a later reading. */
  const placed = Object.entries(CASES).filter(([, c]) => later(c, '') !== '')
  const slowly = async (c: Case, end: 'yes' | 'no', leave: boolean) => {
    const w = c.make ? c.make() : plain()()
    const was = w.more[WRITE]
    let answer = () => {}
    w.more[WRITE] = (p, h) =>
      new Promise((yes, no) => {
        answer = () => (end === 'yes' ? yes(was(p, h)) : no(new HostError('CONFLICT', 'iii cloud says no')))
      })
    host = await app(w, {})
    page = await host.mount(...c.page)
    await host.tick(600)
    await c.ask(host)
    if (leave) {
      await host.unmount(page)
      await host.mount('env', { id: Object.values(c.page[1]).includes('cour-prod') ? 'shop-prod' : 'cour-prod' })
    }
    await host.tick(2000)
    answer()
    await host.tick(500)
    return said().at(-1) ?? ''
  }
  it.each(placed)('names its environment: %s', async (_, c) => {
    for (const end of ['yes', 'no'] as const) {
      const text = await slowly(c, end, true)
      expect([text, text === '']).toEqual([later(c, text), false])
      host.dispose()
    }
  })
  it('is said as ever to who stayed', async () => {
    expect(await slowly(CASES['going back'], 'yes', false)).toBe(CASES['going back'].done)
  })
})

describe('the key of a change', () => {
  const back = CASES['a restart']
  it('is the same while nobody knows, so that a second yes is no second change', async () => {
    const size = CASES['another size']
    const { did } = await open(size, 'timeout', false)
    await size.ask(host)
    await host.tick(300)
    const keys = called(host, WRITE).map((p) => p.idempotency_key)
    expect([did.length, keys.length, new Set(keys).size]).toEqual([1, 2, 1])
    expect(said().at(-1)).toBe(size.done)
    // The first try has nothing more to say.
    await host.tick(4 * 60_000)
    expect(said()).toHaveLength(2)
  })
  it('is of one thing: another change of the same place hides nothing of the one before', async () => {
    const w = plain()()
    lossy(w, 'timeout', true)
    host = await app(w, {})
    await host.mount('settings', { id: 'cour-prod' })
    await host.tick(600)
    await host.select('sentence:1', 'power' as never)
    await hold(host, 'power')
    await host.tick(1000)
    await host.select('sentence:0', 'timeout' as never)
    await host.type('word', '15')
    await host.press('save')
    await host.tick(10_000)
    expect(said()).toEqual([
      `No answer about stopping courier production. ${MAYBE}`,
      'Saved. It counts from the next deploy on.',
      'It went through. courier production is stopping',
    ])
  })
  it('stays with the first try when the second one isn’t sent', async () => {
    const { did } = await open(CASES['going back'], 'timeout', true)
    const button = host
      .findAll({ type: 'Button' })
      .find((b) => /^(Hold to go )?[Bb]ack to #56/.test(String(b.props?.text)))
    if (button) await hold(host, String(button.props?.testTag))
    await host.tick(10_000)
    expect(did).toHaveLength(1)
    expect(said().at(-1)).toBe('courier production: It went through. #56 is coming back. #57 serves until it is live.')
  })
  it('ends once a reading showed what became of it: the next restart is a restart', async () => {
    const { did } = await open(back, 'timeout', true)
    await host.tick(10_000)
    await hold(host, 'restart')
    await host.tick(300)
    expect([did.length, said().at(-1)]).toEqual([2, 'live restarts on courier production'])
  })
  it('ends by itself where nothing can be read', async () => {
    const w = plain()()
    const did = lossy(w, 'timeout', true)
    host = await app(w, {})
    await host.mount(...back.page)
    await host.tick(600)
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) => {
      if (String(p.path).endsWith('/activity')) throw new HostError('timeout', 'x')
      return api(p, h)
    }
    await hold(host, 'restart')
    // As long as its button said, and no longer.
    await host.tick(170_000)
    expect(said()).toHaveLength(1)
    await host.tick(11_000)
    expect(said().at(-1)).toBe(
      'courier production: No answer came about restarting live. Look at it before you try again.',
    )
    await hold(host, 'restart')
    await host.tick(300)
    expect(did).toHaveLength(2)
  })
})

describe('a refusal', () => {
  it('is said with its reason, and nothing more is read about it', async () => {
    const w = plain()()
    w.cloud.refused['/groups/live/restart'] = { status: 409, code: 'CONFLICT', message: 'It restarts already.' }
    host = await app(w, {})
    await host.mount('machine', { id: 'cour-prod', group: 'live' })
    await host.tick(400)
    await hold(host, 'restart')
    await host.tick(70_000)
    expect(said()).toEqual(['Couldn’t restart live: It restarts already'])
  })
  it('with a code nobody here knows leaves it open, and says what was said', async () => {
    const w = plain()()
    w.more[WRITE] = () => {
      throw new HostError('SOMETHING_NEW', 'The tide is out.')
    }
    host = await app(w, {})
    await host.mount('machine', { id: 'cour-prod', group: 'live' })
    await host.tick(400)
    await hold(host, 'restart')
    await host.tick(300)
    expect(said()).toEqual([`No clear answer about restarting live: The tide is out. ${MAYBE}`])
  })
})

describe('a restart of two', () => {
  const two = async () => {
    const of = inside()
    of.applies = 'after_restart:app,live'
    const w = giveInside(worker(world()), of)
    host = await app(w, {})
    await host.mount('values', { id: 'shop-prod' })
    await host.tick(500)
    await host.press('missing-one')
    await host.type('value-field', 'made-up-and-typed')
    await hold(host, 'give')
    await host.tick(300)
    return w
  }
  const asked = (w: Worker) => w.cloud.writes.map((x) => x.path.split('/groups/')[1])
  it('says which did and which didn’t, and keeps the button for the rest', async () => {
    const w = await two()
    expect(host.prop('restart', 'text')).toBe('Hold to restart app and live')
    w.cloud.refused['/groups/live/restart'] = { status: 409, code: 'CONFLICT', message: 'It restarts already.' }
    await hold(host, 'restart')
    await host.tick(300)
    expect(said().at(-1)).toBe('app restarts on shop production. Couldn’t restart live: It restarts already.')
    expect(host.prop('restart', 'text')).toBe('Hold to restart live')
    w.cloud.refused = {}
    await hold(host, 'restart')
    await host.tick(300)
    expect([asked(w), said().at(-1)]).toEqual([['app/restart', 'live/restart'], 'live restarts on shop production'])
    expect(host.findAll('restart')).toHaveLength(0)
  })
  it('asks nothing of the second when the first said no', async () => {
    const w = await two()
    w.cloud.refused['/groups/app/restart'] = { status: 409, code: 'CONFLICT', message: 'It restarts already.' }
    await hold(host, 'restart')
    await host.tick(300)
    expect(said().at(-1)).toBe('Couldn’t restart app: It restarts already. Nothing was asked of live.')
    expect([asked(w), host.prop('restart', 'text')]).toEqual([[], 'Hold to restart app and live'])
  })
})

describe('production given to an agent, and the answer lost', () => {
  const agent = async (code: string, took: boolean) => {
    let row = hand({ reach: 'prepare' })
    const w = withHands(worker(mended()), () => [row])
    w.more['iii-cloud::handoff::reach'] = (p) => {
      if (p.reach === 'production' && p.confirm) {
        if (took) row = { ...row, reach: 'production' }
        throw new HostError(code, 'The connection dropped')
      }
      return { handoff_id: p.handoff_id, reach: 'prepare', told: false, confirm: 'w1' }
    }
    host = await app(w, {})
    await host.mount('agent', { id: String(row.id) })
    await host.tick(400)
    await host.press('reach')
    await hold(host, 'reach:production')
    await host.tick(300)
  }
  it.each(['timeout', 'connection_lost'])('is never said not to have been given: %s', async (code) => {
    await agent(code, true)
    expect(read(host, 'reach-note')).toEqual([`No answer about whether it may act on production. ${MAYBE}`])
    await host.tick(10_000)
    expect(said().at(-1)).toBe('courier production: It went through. It may act on production now')
    // What the sheet said isn't so any more, and it goes.
    expect(host.findAll({ type: 'Sheet', open: true })).toHaveLength(0)
  })
  it('says on the sheet that it goes as far as before, once that is known', async () => {
    await agent('timeout', false)
    await host.tick(lasts())
    expect(read(host, 'reach-note')).toEqual(['It goes as far as before: it didn’t go through.'])
  })
})
