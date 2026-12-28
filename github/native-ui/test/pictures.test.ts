/** The pictures: which ones the device keeps and for whom, how wide they are asked for, and what is read before a press. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, files, itemOf, type Json, pressed, read, WIDE, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const MEDIA = 'github::pr::artifact-media'
const PULL = { repo: 'acme/shop', number: 482 }
const ITS = JSON.stringify({ number: 482, repo: 'acme/shop' })
const LIST = `github::pr::artifacts ${ITS}`
const FIRST = 'github::pr::artifact {"artifact":1,"number":482,"repo":"acme/shop"}'
const SHOT = 'https://github.com/user-attachments/assets/'
const PHONE = { env: { platform: 'android', width: 390, height: 844 } }
const DESK = { env: { ...WIDE.env, platform: 'macos' } }

async function open(page: string, params: Json, w: World = world(), options: Json = PHONE) {
  host = await app(w, options)
  await host.mount(page, params)
  await host.settle()
}
/** What the script itself asked of a picture: how large it is, and to have it there. */
const asked = () => called(host, MEDIA)
const pictures = () => files(host).filter((f) => f.fn === MEDIA && f.payload.login)
/** gh signs in as somebody else. */
const signIn = (w: World, login: string) => {
  w.reader = login
  for (const answer of Object.values(w.day)) if (answer.viewer) answer.viewer = { login, name: null, bot: false }
}
const sized = (w: World, width: number, height: number) => {
  for (const [key, answer] of Object.entries(w.day))
    if (key.startsWith('github::pr::artifact'))
      for (const m of [answer, ...(answer.artifacts ?? [])].flatMap((a: Json) => a.media ?? []))
        if (m.kind === 'picture') Object.assign(m, { width, height })
  w.shapes = new Proxy({}, { get: () => ({ width, height }) })
  return w
}

describe('what the device keeps', () => {
  it('a picture of who was signed in before is on no page of who is now', async () => {
    const w = world()
    await open('item', { ...PULL, tab: 'artifacts' }, w)
    expect(pictures().length).toBeGreaterThan(3)
    for (const f of pictures()) expect([f.key, f.payload.login]).toEqual(['ana', 'ana'])
    const before = host.findAll({ type: 'Image' }).map((n) => n.id)
    signIn(w, 'leo')
    await host.tick(180_000)
    await host.settle()
    expect(pictures().length).toBeGreaterThan(3)
    for (const f of pictures()) expect([f.key, f.payload.login]).toEqual(['leo', 'leo'])
    // Nor stands one in for the new one while that is on its way.
    for (const n of host.findAll({ type: 'Image' })) expect(before).not.toContain(n.id)
  })

  it('and when only the worker knows of it, none is answered, and the list says who it is', async () => {
    const w = world()
    // Between the page and its pictures.
    const calls = {
      [LIST.split(' ')[0]]: () => {
        const answer = JSON.parse(JSON.stringify(w.day[LIST]))
        signIn(w, 'leo')
        return answer
      },
    }
    await open('item', { ...PULL, tab: 'artifacts' }, w, { ...PHONE, calls })
    expect(asked().filter((p) => p.login === 'ana').length).toBeGreaterThan(0)
    expect(called(host, 'github::pending').length).toBeGreaterThan(0)
    expect(pictures().length).toBeGreaterThan(3)
    for (const f of pictures()) expect([f.key, f.payload.login]).toEqual(['leo', 'leo'])
  })

  it('is nothing while it is not known who reads at github.com', async () => {
    const w = world()
    const far = 'ghe.example.com/acme/shop'
    const ghe = { host: 'ghe.example.com', viewer: { login: 'ana-corp', name: 'Ana', bot: false } }
    const there = JSON.parse(JSON.stringify(w.day).replaceAll('"repo":"acme/shop"', `"repo":"${far}"`))
    for (const key of [LIST, FIRST, `github::item ${ITS}`])
      w.day[key.replace('acme/shop', far)] = { ...there[key], ...ghe }
    await open('item', { repo: far, number: 482, tab: 'artifacts' }, w)
    const all = files(host).filter((f) => f.fn === MEDIA)
    expect(all.length).toBeGreaterThan(3)
    for (const f of all) expect([f.key, f.payload.login]).toEqual([undefined, undefined])
    expect(asked().every((p) => !('login' in p))).toBe(true)
  })

  it('is no file of a branch, which changes', async () => {
    const w = world()
    itemOf(w, 482).body = '![a](https://github.com/acme/shop/raw/main/a.png)\n\nSee it.'
    await open('item', PULL, w)
    const [file] = files(host).filter((f) => /raw/.test(f.payload.url))
    expect(file.payload.login).toBe('ana')
    expect(file.key).toBeUndefined()
  })
})

describe('how wide a picture is asked for', () => {
  const widths = () => pictures().map((f) => f.payload.width)
  it.each([
    ['a phone’s screen in a tile, on a phone', 1170, 2532, PHONE, 384],
    ['a wide one there, which goes as wide', 2560, 1440, PHONE, 1152],
    ['the same where a point has two pixels', 2560, 1440, DESK, 768],
    ['one that is no wider than that', 384, 800, PHONE, undefined],
  ])('%s', async (_, width, height, options, wants) => {
    await open('item', PULL, sized(world(), width, height), options)
    expect(new Set(widths())).toEqual(new Set([wants]))
    expect(widths().length).toBeGreaterThan(2)
  })

  it('one the device has wider is not fetched again', async () => {
    const w = sized(world(), 1170, 2532)
    itemOf(w, 482).body = `![a](${w.day[LIST].artifacts[0].media[0].url})\n\nSee it.`
    await open('item', PULL, w)
    // In the text it is wider than in its tile.
    const [first] = pictures()
    expect(first.payload.width).toBeGreaterThan(384)
    const same = pictures().filter((f) => f.payload.url === first.payload.url)
    expect(same.length).toBe(2)
    await host.mount('item', PULL)
    await host.settle()
    const again = pictures().filter((f) => f.payload.url === first.payload.url)
    expect(again.map((f) => f.payload.width)).toEqual([first.payload.width, first.payload.width])
  })

  it('has its place, and nothing is fetched twice, until its shape is known', async () => {
    const w = world()
    let answer = () => {}
    const held = new Promise<void>((ok) => {
      answer = ok
    })
    const calls = {
      [MEDIA]: () => held.then(() => ({ data: 'iQ==', size: 9, mime: 'image/png', width: 2560, height: 1440 })),
    }
    await open('item', PULL, w, { ...PHONE, calls })
    expect(pictures()).toHaveLength(0)
    answer()
    await new Promise((ok) => setTimeout(ok, 5))
    await host.settle()
    expect(new Set(widths())).toEqual(new Set([1152]))
  })
})

describe('the picture on the stage', () => {
  const stage = () => host.findAll('picture').map((n) => n.props?.file as Json)
  it('is the one of its tile at once, then the whole one, and that at once when it comes back', async () => {
    const w = sized(world(), 1170, 2532)
    await open('root', {}, w, DESK)
    const tile = pictures().find((f) => f.payload.url.endsWith('5e5f303')) ?? pictures()[1]
    await host.mount('artifact', { ...PULL, artifact: 1, url: tile.payload.url })
    await host.settle()
    expect(stage()).toEqual([tile])
    await host.tick(150)
    const { width: _, ...payload } = tile.payload
    expect(stage()).toEqual([{ ...tile, payload }])
    await host.tick(4000)
    await pressed(host, 'frame-3')
    await pressed(host, 'frame-1')
    expect(stage()).toEqual([{ ...tile, payload }])
  })

  it('beside the one that is looked at, waits longer', async () => {
    const w = sized(world(), 1170, 2532)
    await open('picture', { ...PULL, artifact: 1, url: w.day[FIRST].media[2].url }, w)
    const width = () => pictures().map((f) => f.payload.width)
    expect(width()).toEqual([384, 384, 384])
    await host.tick(700)
    expect(width()).toEqual([384, undefined, 384])
    await host.tick(900)
    expect(width()).toEqual([undefined, undefined, undefined])
  })

  it('is the whole one again only after it had time to come', async () => {
    const w = sized(world(), 1170, 2532)
    await open('artifact', { ...PULL, artifact: 1, url: `${SHOT}2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303` }, w, DESK)
    const small = stage()[0]
    expect(small.payload.width).toBe(384)
    const leave = async (after: number) => {
      await host.tick(after)
      expect(stage()[0].payload.width).toBeUndefined()
      await pressed(host, 'frame-3')
      await host.tick(10_000)
      await pressed(host, 'frame-1')
    }
    // It was asked for, and the person went on at once: nobody knows that it is here.
    await leave(500)
    expect(stage()).toEqual([small])
    await leave(5000)
    expect(stage()[0].payload.width).toBeUndefined()
  })

  it('that has no smaller one is the whole one, and only that one failing is said', async () => {
    const w = sized(world(), 1170, 2532)
    await open('picture', { ...PULL, artifact: 1, url: w.day[FIRST].media[2].url }, w)
    const image = () => host.findAll({ type: 'Image' })[1]
    const { url } = (image().props?.file as Json).payload
    await host.emit(image().id, 'error', ['storage_failure: the media folder: no space left'])
    await host.settle()
    expect((image().props?.file as Json).payload).toEqual({ ...PULL, url, login: 'ana' })
    expect(read(host).join(' ')).not.toContain('can’t be shown')
    await host.emit(image().id, 'error', ['not_found: gone'])
    await host.settle()
    expect(read(host)).toEqual(expect.arrayContaining(['This picture can’t be shown', 'not_found: gone']))
  })

  it('is whole at once when its tile has it whole', async () => {
    const w = sized(world(), 300, 600)
    await open('root', {}, w, DESK)
    const { url } = pictures()[1].payload
    await host.mount('artifact', { ...PULL, artifact: 1, url })
    await host.settle()
    expect(stage()[0].payload.width).toBeUndefined()
  })
})

describe('before the press', () => {
  /** Holds each call for a picture until it is let go. */
  const slow = () => {
    const waiting: (() => void)[] = []
    const answer = { data: 'iQ==', size: 9, mime: 'image/png', width: 390, height: 844 }
    return {
      waiting,
      calls: { [MEDIA]: () => new Promise((ok) => waiting.push(() => ok(answer))) },
      go: async () => {
        for (const one of waiting.splice(0)) one()
        await new Promise((ok) => setTimeout(ok, 5))
        await host.settle()
      },
    }
  }
  /** More pictures than a strip shows. */
  const many = () => {
    const w = world()
    const media = Array.from({ length: 30 }, (_, i) => ({
      ...w.day[FIRST].media[0],
      before: false,
      url: `${SHOT}many-${i}`,
    }))
    w.day[FIRST].media = media
    w.day[LIST].artifacts[0].media = media.slice(0, 12)
    return w
  }

  it('the first artifact of an open pull request is read, and its pictures are brought to the worker', async () => {
    await open('item', PULL)
    expect(called(host, 'github::pr::artifact')).toEqual([{ ...PULL, artifact: 1 }])
    const all = world().day[FIRST].media.filter((m: Json) => m.kind === 'picture')
    expect(new Set(asked().map((p) => p.url))).toEqual(new Set(all.map((m: Json) => m.url)))
    expect(asked().every((p) => p.length === 1)).toBe(true)
    // Each once, also when its page opens.
    const before = asked().length
    expect(before).toBe(all.length)
    await host.mount('picture', { ...PULL, artifact: 1, url: world().day[FIRST].media[1].url })
    await host.settle()
    expect(asked().length).toBe(before)
    expect(called(host, 'github::pr::artifact')).toHaveLength(1)
  })

  it('no more than two at a time, twelve in all, and none once the page is left', async () => {
    const s = slow()
    await open('item', PULL, many(), { ...PHONE, calls: s.calls })
    // Eight tiles ask how large they are; two more are read ahead.
    expect(asked().length).toBe(8 + 2)
    await s.go()
    expect(asked().length).toBe(8 + 4)
    await s.go()
    expect(asked().length).toBe(12)
    host.dispose()
    const t = slow()
    await open('item', PULL, many(), { ...PHONE, calls: t.calls })
    await host.mount('file', { ...PULL, path: 'web/src/stock.ts' })
    await t.go()
    expect(asked().length).toBe(8 + 2)
  })

  it('a pull request without artifacts asks for nothing more', async () => {
    const w = world()
    w.day[LIST] = { ...w.day[LIST], artifacts: [] }
    await open('item', PULL, w)
    expect(called(host, 'github::pr::artifact')).toEqual([])
    expect(asked()).toEqual([])
  })

  it('in the gallery, the ones beside it and how they were', async () => {
    const w = sized(world(), 1170, 2532)
    // The worker does not have how the last ones were yet.
    const later = w.day[FIRST].media.filter((m: Json) => m.before).at(-1)
    for (const m of w.day[FIRST].media) if (m.url === later.url) Object.assign(m, { width: null, height: null })
    await open('artifact', { ...PULL, artifact: 1 }, w, DESK)
    const near = () => asked().filter((p) => p.url === later.url).length
    expect(near()).toBe(0)
    await pressed(host, 'frame-2')
    expect(near()).toBe(1)
    expect(asked().at(-1)).toMatchObject({ length: 1, width: 384, login: 'ana' })
  })
})

describe('the second time', () => {
  it('the worker says how large each is, and nobody asks', async () => {
    await open('item', PULL, sized(world(), 1170, 2532))
    await host.mount('picture', { ...PULL, artifact: 1, url: world().day[FIRST].media[1].url })
    await host.settle()
    expect(asked()).toEqual([])
  })
})
