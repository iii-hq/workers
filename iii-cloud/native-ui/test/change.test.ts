/** What became of a change, for every change there is: it was done, it was refused, or nobody knows, and then a reading says it. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { computer, farm, giveComputers } from './computers'
import { app, called, hold, read, type Worker, worker } from './fake'
import { hand, mended, withHands } from './hands'
import { giveInside, type Inside, inside } from './inside'
import { giveUp, rising } from './up'
import { type Json, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const WRITE = 'iii-cloud::api::write'
const said = () => host.toasts.map((t) => t.text)
const MAYBE = 'It may have gone through.'

/**
 * iii cloud under a connection that drops: the same key is the same change,
 * answered with what was said the first time. `took`: whether the first one
 * got there. Its answer never comes, either way.
 */
function lossy(w: Worker, code: string, took: boolean): Json[] {
  const did: Json[] = []
  const was = w.more[WRITE]
  const stored = new Map<unknown, unknown>()
  let first = true
  w.more[WRITE] = (p, h) => {
    if (stored.has(p.idempotency_key)) return stored.get(p.idempotency_key)
    const lost = first
    first = false
    if (!lost || took) {
      did.push(p)
      stored.set(p.idempotency_key, was(p, h))
    }
    if (lost) throw new HostError(code, 'The connection dropped')
    return stored.get(p.idempotency_key)
  }
  return did
}

interface Case {
  /** What was asked, after `No answer about`. */
  about: string
  /** What is said once it is seen that it was done. */
  done: string
  /** The same once it is seen that it wasn't, before `it didn’t go through`. */
  not: string
  page: [string, Record<string, string>]
  /** What is on the screen and in iii cloud before. */
  make?: () => Worker
  /** Up to the last press. */
  ask: () => Promise<unknown>
  /** Said at another place than in passing. */
  tag?: string
}
const plain = (edit?: (of: Inside, w: Worker) => void) => () => {
  const of = inside()
  const w = giveInside(worker(world()), of)
  edit?.(of, w)
  return w
}
const APPROVED = plain((of, w) => {
  w.cloud.deployments['supp-prod'][0].plan_issues = []
  of.values['supp-prod'].CHAT_WEBHOOK_SECRET = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
})
const oneBranch = () => {
  const w = worker(rising())
  for (const p of w.cloud.projects) if (p.name === 'shop') for (const e of p.envs) e.branch = 'main'
  const of = inside()
  of.values['shop-prod'].CARD_SIGNING_KEY = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
  of.values['shop-prod'].GIFT_CARD_SIGNING_KEY = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
  return giveUp(w, of) as Worker
}
const CASES: Record<string, Case> = {
  'going back': {
    about: 'going back to #56',
    done: '#56 is coming back. #57 serves until it is live.',
    not: 'Couldn’t go back to #56',
    page: ['env', { id: 'cour-prod' }],
    ask: () => hold(host, 'back:cour-prod'),
  },
  'a yes to a version that waits': {
    about: 'sending #88 again',
    done: 'You approved it. It goes up as #89',
    not: 'Couldn’t send #88 again',
    page: ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
    make: APPROVED,
    ask: () => hold(host, 'send:dep-supp-prod-88'),
  },
  'a restart': {
    about: 'restarting live',
    done: 'live restarts on courier production',
    not: 'Couldn’t restart live',
    page: ['machine', { id: 'cour-prod', group: 'live' }],
    ask: () => hold(host, 'restart'),
  },
  'another size': {
    about: 'the size of live',
    done: 'live gets 2 GiB on courier production',
    not: 'live keeps its size',
    page: ['machine', { id: 'cour-prod', group: 'live' }],
    ask: async () => {
      await host.slide('size', [2])
      await hold(host, 'resize')
    },
  },
  'what the workers are told': {
    about: 'applying the changes',
    done: 'courier production takes the changes',
    not: 'Nothing changed',
    page: ['config', { id: 'cour-prod' }],
    make: plain((of) => of.config['cour-prod'].draft.push(['notify', 'near_km', 1])),
    ask: () => hold(host, 'apply'),
  },
  'a new password': {
    about: 'Postgres’s new password',
    done: 'Postgres gets a new password. The old one works until everybody has it.',
    not: 'Postgres’s password stays',
    page: ['store', { id: 'cour-prod', store: 'store-main' }],
    ask: () => hold(host, 'change:store-main:main'),
  },
  'a value taken away': {
    about: 'taking WAREHOUSE_KEY away',
    done: 'shop production has no WAREHOUSE_KEY any more',
    not: 'shop production keeps WAREHOUSE_KEY',
    page: ['values', { id: 'shop-prod' }],
    ask: async () => {
      await host.press('plate:WAREHOUSE_KEY:shop-prod')
      await host.tick(50)
      await host.press('away')
      await hold(host, 'away-yes')
    },
  },
  'a stop': {
    about: 'stopping courier production',
    done: 'courier production is stopping',
    not: 'courier production goes on running',
    page: ['settings', { id: 'cour-prod' }],
    ask: async () => {
      await host.select('sentence:1', 'power' as never)
      await hold(host, 'power')
    },
  },
  'a setting': {
    about: 'the change',
    done: 'Saved. It counts from the next deploy on.',
    not: 'It stays as it was',
    page: ['settings', { id: 'cour-prod' }],
    ask: async () => {
      await host.select('sentence:0', 'timeout' as never)
      await host.type('word', '15')
      await host.press('save')
    },
  },
  'a new computer': {
    about: 'ana-box',
    done: 'ana-box is being made',
    not: 'ana-box isn’t made',
    page: ['computer-new', { team: 'team-acme' }],
    make: () => giveComputers(worker(world()), farm({ computers: [computer('studio')] })),
    ask: async () => {
      await host.type('name', 'ana-box')
      await host.press('make')
    },
    tag: 'failed',
  },
  'a commit sent up': {
    about: 'sending it to shop production',
    done: 'shop production gets it as #215',
    not: 'Couldn’t send it',
    page: ['up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }],
    make: oneBranch,
    ask: () => hold(host, 'send-up'),
  },
}
const open = async (c: Case, code: string, took: boolean, edit?: (w: Worker) => void) => {
  const w = c.make ? c.make() : plain()()
  edit?.(w)
  const did = lossy(w, code, took)
  host = await app(w, {})
  await host.mount(...c.page)
  await host.tick(600)
  await c.ask()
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
    expect(said().at(-1)).toBe(`It went through. ${c.done}`)
    // Nothing more is said of it, however long it stays.
    const all = said().length
    await host.tick(6 * 60_000)
    expect([said().length, did.length]).toEqual([all, 1])
  })
  it('is said not to have gone through once that is sure, and may be asked for anew', async () => {
    const { did } = await open(c, 'connection_lost', false)
    expect([first(c), did]).toEqual([`No answer about ${c.about}. ${MAYBE}`, []])
    await host.tick(30_000)
    // It may still be on its way there.
    expect(said().at(-1) ?? '').not.toContain('didn’t go through')
    await host.tick(30_000)
    expect(said().at(-1)).toBe(`${c.not}: it didn’t go through`)
    const [, key] = called(host, WRITE).map((p) => p.idempotency_key)
    expect(key).toBeUndefined()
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

describe('the key of a change', () => {
  const back = CASES['a restart']
  it('is the same while nobody knows, so that a second yes is no second change', async () => {
    const { did } = await open(back, 'timeout', true)
    await hold(host, 'restart')
    await host.tick(300)
    const keys = called(host, WRITE).map((p) => p.idempotency_key)
    expect([did.length, keys.length, new Set(keys).size]).toEqual([1, 2, 1])
    expect(said().at(-1)).toBe('live restarts on courier production')
    // The first try has nothing more to say.
    await host.tick(60_000)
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
    expect(said().at(-1)).toBe('It went through. #56 is coming back. #57 serves until it is live.')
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
    await host.tick(6 * 60_000)
    expect(said().at(-1)).toBe('Still no answer about restarting live. Look at it before you try again.')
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
    expect(said().at(-1)).toBe('It went through. It may act on production now')
    // What the sheet said isn't so any more, and it goes.
    expect(host.findAll({ type: 'Sheet', open: true })).toHaveLength(0)
  })
  it('says on the sheet that it goes as far as before, once that is known', async () => {
    await agent('timeout', false)
    await host.tick(60_000)
    expect(read(host, 'reach-note')).toEqual(['It goes as far as before: it didn’t go through.'])
  })
})
