/** The iii app lets this script go a minute after it was left: what nobody knew the end of by then is still one change. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { lasts, VALUE } from '../src/model/became'
import { CASES, type Case, plain, WRITE } from './changes'
import { app, called, hold, read, type Worker, worker } from './fake'
import { giveInside, inside } from './inside'
import { type Json, NOW, status, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const said = () => host.toasts.map((t) => t.text)
const waits = (tag: string) =>
  host.findAll(tag).map((b) => [b.props?.text, b.props?.enabled]) as unknown as [string, boolean][]
const KEPT = 'changes'
const kept = () => (host.storage.get(KEPT) ?? []) as Json[]
const cap = (text: string) => `${text.charAt(0).toUpperCase()}${text.slice(1)}`

/** The first one is taken when `take` is called, and its answer never comes. The same key is one change, as iii cloud has it. */
const slow = (w: Worker) => {
  const was = w.more[WRITE]
  const did = new Map<unknown, unknown>()
  const once = (p: Json, h: TestHost) => {
    if (!did.has(p.idempotency_key)) did.set(p.idempotency_key, was(p, h))
    return did.get(p.idempotency_key)
  }
  let first: (() => unknown) | null = null
  w.more[WRITE] = (p, h) => {
    if (first) return once(p, h)
    first = () => once(p, h)
    return new Promise(() => undefined)
  }
  return () => first?.()
}
const start = async (c: Case, w: Worker, storage: Record<string, unknown> = {}, later = 0) => {
  host = await app(w, { storage, now: NOW + later } as never)
  await host.mount(...c.page)
  await host.tick(600)
}
/** The script is let go, and the page is opened again `later` ms after the world's now, with what the device kept. */
const again = async (c: Case, w: Worker, later: number) => {
  const storage = Object.fromEntries(host.storage)
  host.dispose()
  await start(c, w, storage, later)
}

const ALONE = Object.entries(CASES).filter(([, c]) => c.alone)
describe.each(ALONE)('%s, and the script starts again', (name, c) => {
  const tag = c.alone as string
  it('is still waited for at its button, and said to have been done once it was', async () => {
    const w = c.make ? c.make() : plain()()
    const take = slow(w)
    await start(c, w)
    await c.ask(host)
    await host.tick(31_000)
    await again(c, w, 40_000)
    if (name === 'a new computer') await host.type('name', 'ana-box')
    expect(waits(tag)).toEqual([['No answer yet. Looking for up to 3 minutes.', false]])
    take()
    await host.tick(61_000)
    expect(w.cloud.writes).toHaveLength(1)
    // A computer has no place to say it with but its own name, and nobody looks at the list for it.
    if (name === 'a new computer') return
    expect(said().at(-1)).toContain(`${cap(c.about)}: it went through`)
    expect([kept(), host.storage.has(KEPT)]).toEqual([[], false])
  })
  it('is free again once it is sure that it wasn’t, and is the same change for ten minutes more', async () => {
    const w = c.make ? c.make() : plain()()
    slow(w)
    await start(c, w)
    await c.ask(host)
    await host.tick(31_000)
    const { key } = kept()[0]
    await again(c, w, 40_000)
    await host.tick(150_000)
    if (name === 'a new computer') return expect(said().at(-1)).toMatch(/^No answer came about ana-box/)
    expect(said().at(-1)).toContain(`${cap(c.about)}: it didn’t go through`)
    // And once more: the key is kept until then.
    await again(c, w, 300_000)
    expect(waits(tag).every(([text]) => !/answer/.test(text))).toBe(true)
    await c.ask(host)
    await host.tick(300)
    expect(called(host, WRITE).map((p) => p.idempotency_key)).toEqual([key])
    expect(kept()).toEqual([])
  })
})

describe('what this device keeps of a change', () => {
  it.each(Object.entries(CASES))('is its name, its key and until when, never what is in it: %s', async (name, c) => {
    const w = c.make ? c.make() : plain()()
    w.more[WRITE] = () => {
      throw new HostError('timeout', 'x')
    }
    await start(c, w)
    await c.ask(host)
    await host.tick(300)
    expect(kept()).toHaveLength(1)
    const [it] = kept()
    expect(Object.keys(it).sort()).toEqual(
      ['about', 'by', 'find', 'key', 'lock', 'on', 'over', 'sent', 'until', 'what', 'who'].sort(),
    )
    // What a name alone doesn't tell apart is kept under its place, without a key.
    const blind = ['another size', 'a setting'].includes(name)
    if (blind) expect(it.what).toBe(it.by)
    expect([it.key === null, it.find === null]).toEqual([blind, blind || name === 'a new computer'])
    expect(JSON.stringify(it)).not.toMatch(/2gb|2 GiB|"15"|15s|body|commit"/)
    // It asks nothing of the person while it says nothing yet: after its answer nothing stays.
    await host.tick(12 * 60_000)
    expect(kept().every((x) => x.over !== null)).toBe(true)
  })
  it('is nothing once it was answered, or refused', async () => {
    const c = CASES['a restart']
    const w = plain()()
    await start(c, w)
    await c.ask(host)
    await host.tick(300)
    expect(host.storage.has(KEPT)).toBe(false)
    w.cloud.refused['/groups/live/restart'] = { status: 409, code: 'CONFLICT', message: 'It restarts already.' }
    await c.ask(host)
    await host.tick(300)
    expect([said().length, host.storage.has(KEPT)]).toEqual([2, false])
  })
  it('is dropped a day later, and what can’t be read is as if it weren’t there', async () => {
    const c = CASES['a restart']
    const rec = {
      ...{ what: 'restart cour-prod live', key: 'k', by: 'restart cour-prod live', about: 'restarting live' },
      ...{ on: 'courier production', lock: 'restart cour-prod live', find: null, over: null },
      ...{ sent: NOW - 25 * 3_600_000, until: NOW - 25 * 3_600_000 + 180_000 },
    }
    await start(c, plain()(), { [KEPT]: [rec, null, 'x', { what: 'half' }] })
    expect([waits('restart')[0][0], said(), host.storage.has(KEPT)]).toEqual(['Restart tracker', [], false])
  })
})

describe('a value that was given, and the script starts again', () => {
  const page: Case['page'] = ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }]
  const c = { page } as Case
  const NAME = 'CHAT_WEBHOOK_SECRET'
  const SECRET = 'made-up-and-typed-once'
  const lost = () => {
    const w = giveInside(worker(world()), inside())
    let asked = 0
    const gone = () => {
      asked++
      throw new HostError('timeout', 'x')
    }
    w.more['iii-cloud::values::save'] = gone
    w.more['iii-cloud::secret::provide'] = gone
    return { w, asked: () => asked }
  }
  /** The field and the button of the page where it is given. */
  const type = async () => {
    await host.press(`type:${NAME}`)
    await host.type(`field:${NAME}`, SECRET)
  }
  it('waits its time, for nobody can prove that it is the same, and then says to look at it', async () => {
    const { w, asked } = lost()
    await start(c, w)
    await type()
    await hold(host, `set:${NAME}`)
    await host.tick(500)
    expect(asked()).toBe(1)
    expect(JSON.stringify([...host.storage])).not.toContain(SECRET)
    expect(kept()[0]).toMatchObject({ key: null, find: null })
    await again(c, w, 40_000)
    const LOOKS = Math.ceil(lasts(VALUE) / 60_000)
    expect(host.prop(`type:${NAME}`, 'enabled')).toBe(false)
    expect(waits(`make:${NAME}`)[0] ?? [`No answer yet. Looking for up to ${LOOKS} minutes.`, false]).toEqual([
      `No answer yet. Looking for up to ${LOOKS} minutes.`,
      false,
    ])
    await host.tick(lasts(VALUE) + 60_000)
    expect(said().at(-1)).toMatch(
      /^(support production: )?No answer came about CHAT_WEBHOOK_SECRET( on support production)?\. Look at it before you try again\.$/,
    )
    expect([host.prop(`type:${NAME}`, 'enabled'), asked(), host.storage.has(KEPT)]).toEqual([true, 1, false])
  })
})

describe('another person signs in', () => {
  const c = CASES['a restart']
  const connection = status().connection as Json
  const as = (w: Worker, name: string | null) => {
    const user = name && { id: `user-${name.toLowerCase()}`, email: `${name.toLowerCase()}@acme.example`, name }
    w.status = status({ connection: { ...connection, user, ...(name ? {} : { status: 'signed_out', teams: [] }) } })
  }
  /** Ana restarted it and got no answer. */
  const asked = async () => {
    const w = plain()()
    slow(w)
    await start(c, w)
    await c.ask(host)
    await host.tick(31_000)
    expect(kept()).toMatchObject([{ who: 'user-ana' }])
    return w
  }
  const free = () => {
    expect([host.prop('restart', 'text'), host.prop('restart', 'enabled') === false]).toEqual([
      'Restart tracker',
      false,
    ])
    expect([kept(), host.storage.has(KEPT)]).toEqual([[], false])
  }

  it('on the same device later: nothing is waited for, and nothing said', async () => {
    const w = await asked()
    as(w, 'Leo')
    await again(c, w, 40_000)
    free()
    await host.tick(12 * 60_000)
    expect(said()).toEqual([])
  })
  it('and is read after what is kept: it waits only until then', async () => {
    const w = await asked()
    as(w, 'Leo')
    let go = () => {}
    const now = { can: ['iii-cloud::api', WRITE, 'iii-cloud::handoffs'], ...w.status }
    w.more['iii-cloud::status'] = () =>
      new Promise((on) => {
        go = () => on(now)
      })
    await again(c, w, 40_000)
    expect(kept()).toHaveLength(1)
    go()
    await host.tick(600)
    free()
  })
  it('while the app is open: what they press is a change of their own', async () => {
    const w = await asked()
    const [{ key }, toasts] = [kept()[0], said().length]
    as(w, 'Leo')
    await host.tick(35_000)
    free()
    await host.tick(12 * 60_000)
    expect(said()).toHaveLength(toasts)
    w.more[WRITE] = () => {
      throw new HostError('timeout', 'x')
    }
    await c.ask(host)
    await host.tick(300)
    expect(kept()).toMatchObject([{ who: 'user-leo' }])
    expect(kept()[0].key).not.toBe(key)
  })
  it('and is read before what is kept: it is never waited for', async () => {
    const w = await asked()
    as(w, 'Leo')
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    host = await app(w, { storage, now: NOW + 40_000 } as never)
    const of = host as unknown as { _request: (id: number, method: number, args: unknown) => unknown }
    const was = of._request.bind(host)
    let late = () => {}
    // Method 40 reads what is kept.
    of._request = (id, method, args) => {
      if (method !== 40 || (args as { key?: string }).key !== KEPT) return was(id, method, args)
      late = () => void was(id, method, args)
      return undefined
    }
    await host.mount(...c.page)
    await host.tick(1000)
    late()
    await host.tick(600)
    free()
    await host.tick(12 * 60_000)
    expect(said()).toEqual([])
  })
  it('while a change without a key is looked for: it isn’t told either', async () => {
    const size = CASES['another size']
    const w = plain()()
    slow(w)
    await start(size, w)
    await size.ask(host)
    await host.tick(31_000)
    expect(kept()).toMatchObject([{ key: null, who: 'user-ana' }])
    const toasts = said().length
    as(w, 'Leo')
    await host.tick(12 * 60_000)
    expect([said().length, kept()]).toEqual([toasts, []])
  })
  it('is not somebody who only signed out, nor the same one again', async () => {
    const w = await asked()
    as(w, null)
    await again(c, w, 40_000)
    expect(kept()).toHaveLength(1)
    as(w, 'Ana')
    await again(c, w, 50_000)
    expect(waits('restart')[0]).toEqual(['No answer yet. Looking for up to 3 minutes.', false])
  })
})

describe('a device that keeps nothing', () => {
  /** Method 40 reads, 41 writes. */
  const broken = async (how: 'fails' | 'never answers', w: Worker) => {
    const c = CASES['a restart']
    host = await app(w, {})
    const of = host as unknown as {
      pending: Map<number, unknown>
      _request: (id: number, method: number, args: unknown) => unknown
      _error: (id: number, code: string, message: string) => unknown
    }
    const was = of._request.bind(host)
    of._request = (id, method, args) => {
      if (method < 40 || method > 43) return was(id, method, args)
      of.pending.set(id, { method })
      return how === 'fails' ? of._error(id, 'quota', 'full') : undefined
    }
    await host.mount(...c.page)
    return c
  }
  it('that fails is as before: nothing waits', async () => {
    const w = plain()()
    const c = await broken('fails', w)
    await host.tick(600)
    await c.ask(host)
    await host.tick(300)
    expect(w.cloud.writes).toHaveLength(1)
  })
  it('that never answers holds a button for two seconds, and a change for as long again', async () => {
    const w = plain()()
    const c = await broken('never answers', w)
    await host.tick(1500)
    expect(host.prop('restart', 'enabled')).toBe(false)
    await host.tick(600)
    expect(host.prop('restart', 'enabled')).toBe(true)
    await c.ask(host)
    await host.tick(2100)
    expect(w.cloud.writes).toHaveLength(1)
  })
})

it('what is typed while the change of before is still looked for says so at its field, and at a foot that waits', async () => {
  const of = inside()
  const w = giveInside(worker(world()), of)
  slow(w)
  const page: Case['page'] = ['config', { id: 'cour-prod' }]
  await start({ page } as Case, w)
  await host.press('field:notify near_km')
  await host.edit('exact', [], 3)
  await host.tick(2000)
  await again({ page } as Case, w, 40_000)
  await host.press('field:notify greeting')
  await host.edit('exact', [], 'Almost there soon')
  await host.tick(1500)
  const late = 'No answer yet. Looking for up to 3 minutes.'
  expect(read(host, 'typed')).toEqual([late])
  expect([read(host, 'foot').slice(0, 2), host.prop('apply', 'enabled')]).toEqual([['No change yet', late], false])
  // Once it is known that it never got there, the one that waited goes.
  await host.tick(180_000)
  expect(of.config['cour-prod'].draft).toEqual([['notify', 'greeting', 'Almost there soon']])
  expect(read(host, 'typed')).toEqual(['Nothing reads it until it is applied.'])
})
