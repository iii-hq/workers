/** Whose it was: a change nobody knows the end of, while somebody else made the same one, or another, at the same place. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { lasts } from '../src/model/became'
import { CASES, type Case, later, lossy, plain, WRITE } from './changes'
import { app, hold, type Worker, worker } from './fake'
import { asked, asking, feed, hand, mended, withHands } from './hands'
import { giveInside, inside } from './inside'
import { iso, type Json, NOW, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const sayings = () => said().slice(1).join(' ')

/** What Ana asks never gets there, and Leo does what `theirs` makes of the same request. */
const beside = async (c: Case, theirs: (mine: Json) => Json) => {
  const w = c.make ? c.make() : plain()()
  const was = w.more[WRITE]
  const mine: Json[] = []
  lossy(w, 'connection_lost', false)
  const lost = w.more[WRITE]
  w.more[WRITE] = (p, h) => {
    mine.push(p)
    return lost(p, h)
  }
  host = await app(w, {})
  await host.mount(...c.page)
  await host.tick(600)
  await c.ask(host)
  await host.tick(300)
  was({ ...theirs(mine[0]), idempotency_key: 'leo-1' }, host)
  await host.tick(lasts() + 60_000)
}

/** The same change, by Leo: what is said of it to Ana, whose own one never got there. */
const SAME: Record<string, string> = {
  'going back': 'Somebody else went back to #56 on courier production meanwhile, as #58',
  'a yes to a version that waits': 'support production got that commit meanwhile, as #89',
  'a restart': 'Somebody else restarted live on courier production meanwhile',
  'another size': 'Somebody else did it meanwhile: live gets 2 GiB on courier production',
  'what the workers are told':
    'Somebody else changed what the workers of courier production are told meanwhile: it is at version 10 now',
  'a new password': 'Somebody else gave Postgres on courier production a new password meanwhile',
  'a value taken away': 'Somebody else took WAREHOUSE_KEY away from shop production meanwhile',
  'a stop': 'Somebody else stopped courier production meanwhile',
  'a setting': 'courier production: Somebody changed it meanwhile: it is 15 s now',
  'a commit sent up': 'shop production got that commit meanwhile, as #215',
}

describe.each(Object.entries(CASES).filter(([name]) => name in SAME))('%s', (name, c) => {
  it('by somebody else is never said to be this one', async () => {
    await beside(c, (mine) => mine)
    expect([sayings(), said().at(-1)]).toEqual([SAME[name], SAME[name]])
  })
  it('is told by what is there where the record of who did it can’t be read', async () => {
    const w = c.make ? c.make() : plain()()
    lossy(w, 'connection_lost', true)
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) => {
      if (String(p.path).endsWith('/activity')) throw new HostError('timeout', 'x')
      return api(p, h)
    }
    host = await app(w, {})
    await host.mount(...c.page)
    await host.tick(600)
    await c.ask(host)
    await host.tick(lasts() + 60_000)
    // A restart and a stop show nowhere else: nobody can say then.
    const none = said().at(-1)?.includes('Still no answer') || name === 'a restart' || name === 'a stop'
    if (none) expect(sayings()).not.toMatch(/went through|Somebody/)
    else expect(said().at(-1)).toBe(later(c, `It went through. ${c.done}`))
  })
})

describe('what somebody else did at the same place', () => {
  it('is said with what it is now, and there is nothing of it to undo', async () => {
    const settings = { settings: { healthcheck: { path: '/healthz', timeout: '90s' } } }
    await beside(CASES['a setting'], (mine) => ({ ...mine, body: settings }))
    expect(said().at(-1)).toBe('courier production: Somebody changed it meanwhile: it is 90 s now')
    expect(host.findAll('put-back')).toEqual([])
  })
  it('is the same where iii cloud writes a minute as sixty seconds', async () => {
    const c = CASES['a setting']
    const w = plain()()
    lossy(w, 'connection_lost', true)
    host = await app(w, {})
    await host.mount(...c.page)
    await host.tick(600)
    await host.select('sentence:0', 'timeout' as never)
    await host.type('word', '1 min')
    const was = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) =>
      JSON.parse(JSON.stringify(was(p, h) ?? null).replace('"timeout":"1m"', '"timeout":"60s"'))
    await host.press('save')
    await host.tick(10_000)
    expect(said().at(-1)).toBe(later(c, `It went through. ${c.done}`))
    expect(host.findAll('put-back')).toHaveLength(1)
  })
  it('is another size', async () => {
    await beside(CASES['another size'], (mine) => ({ ...mine, body: { ...(mine.body as Json), size: '2x' } }))
    expect(said().at(-1)).toBe('courier production: Somebody changed it meanwhile: live has 4 GiB now')
  })
  it('is no computer of this person', async () => {
    const c = CASES['a new computer']
    const w = c.make?.() as Worker
    lossy(w, 'timeout', true)
    const was = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) =>
      JSON.parse(
        JSON.stringify(was(p, h) ?? null).replace(/("name":"ana-box".*?"created_by":\{"id":)"[^"]*"/, '$1"user-leo"'),
      )
    host = await app(w, {})
    await host.mount(...c.page)
    await host.tick(600)
    await c.ask(host)
    await host.tick(lasts() + 1000)
    expect(said().at(-1)).toBe('Somebody else made ana-box meanwhile')
  })
  it.each(['secret', 'variable'])('is no value of this person: a %s', async (type) => {
    const of = inside()
    const w = giveInside(worker(world()), of)
    w.more['iii-cloud::values::save'] = () => {
      throw new HostError('timeout', 'x')
    }
    host = await app(w, {})
    await host.mount('values', { id: 'shop-prod' })
    await host.tick(500)
    await host.press('missing-one')
    const name = String(host.prop('value-field', 'a11yLabel')).split(' ')[3]
    await host.type('value-field', 'made-up-and-typed')
    await hold(host, 'give')
    await host.tick(300)
    of.values['shop-prod'][name] = { type: type as 'secret', value: 'made-up-by-leo', at: Date.now(), by: 'Leo' }
    await host.tick(lasts(5) + 60_000)
    expect(said().at(-1)).toBe(`Somebody else changed ${name} on shop production meanwhile`)
  })
})

describe('what an agent was told meanwhile', () => {
  const ID = 'hand-courier-7c1e'
  const answered = (more: Json) => ({ question_id: 'q-1', at: iso(NOW + 60_000), ...more })
  /** The answer, or the stop, gets no answer; and then the hand-off is as `then` says. */
  const lost = async (fn: string, then: Json, press: () => Promise<unknown>) => {
    let [row, asks] = [asking(), [asked()]]
    const w = withHands(worker(mended(false)), () => [row], { feed: () => feed(asks) })
    w.more[fn] = () => {
      throw new HostError('timeout', 'x')
    }
    host = await app(w, {})
    await host.mount('agent', { id: ID })
    await host.tick(400)
    await press()
    await host.tick(300)
    ;[row, asks] = [hand(then), []]
    await host.tick(lasts() + 60_000)
    return said().at(-1)
  }
  const answer = (then: Json) =>
    lost('iii-cloud::agent::answer', then, async () => {
      await host.press('choice:0:5')
      await host.press('send-answer')
    })
  it.each([
    [
      'its answer',
      { answered: answered({ answers: [{ picked: ['7 days'] }] }) },
      'It went through. It has your answer',
    ],
    [
      'another one, given at the computer',
      { answered: answered({ answers: [{ picked: ['1 day'] }] }) },
      'It was answered “1 day” meanwhile',
    ],
    [
      'words of one’s own',
      { answered: answered({ answers: [{ picked: [], own_words: true }] }) },
      'It was answered in your own words meanwhile',
    ],
    [
      'nothing: it only had an answer to another question',
      { answered: answered({ question_id: 'q-0', answers: [{ picked: ['7 days'] }] }) },
      'It didn’t wait for that answer any more',
    ],
    ['what an older worker doesn’t say', { answered: null }, 'It went through. It has your answer'],
  ])('is %s', async (_, then, says) => {
    expect(await answer(then)).toBe(`courier production: ${says}`)
  })
  it.each([
    ['stopped', 'stopped', /^courier production: It went through\. Stopped\. /],
    ['done', 'changed', /^courier production: It was done before it could be stopped$/],
  ])('to stop, and it is %s', async (state, result, says) => {
    const then = { state, result, open: false }
    expect(await lost('iii-cloud::handoff::stop', then, () => host.press('stop'))).toMatch(says)
  })
})
