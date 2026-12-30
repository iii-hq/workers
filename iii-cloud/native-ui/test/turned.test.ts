/** A phone on its side, and every other size a page is turned into while somebody uses it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { giveBegin } from './begin'
import { app, DESK, FOLD, PHONE, read, TURNED, tagged, throughEvery, worker } from './fake'
import { giveInside, inside } from './inside'
import { type Json, status, world } from './world'

type Node = { type: string; props?: Json; slots?: Record<string, Node[]> }
let host: TestHost
afterEach(() => host.dispose())
const there = (tag: string) => host.findAll(tag).length > 0
async function open(page: string, params = {}, env: object = TURNED) {
  host = await app(giveInside(worker(world()), inside()), { env })
  await host.mount(page, { id: 'cour-prod', ...params })
  await host.tick(400)
}

const turned = (read: () => unknown) => throughEvery(host, read)

describe('what a person began', () => {
  it('is still in a value’s field, whatever the page is turned into, and is gone with the page', async () => {
    const SECRET = 'made-up-0f9d'
    await open('values', { id: 'shop-prod' }, PHONE)
    await host.press('missing-one')
    await host.type('value-field', SECRET)
    await turned(() => [host.prop('value-field', 'value'), host.prop('value-field', 'a11yLabel')])
    // The wall is the same one all along: it stays where it was read.
    const wall = host.find('values-body').id
    await host.env(DESK)
    expect(host.find('values-body').id).toBe(wall)
    // One picked by hand is open on its own page again; another starts empty.
    await host.press('plate:WAREHOUSE_KEY:shop-prod')
    expect(host.prop('value-field', 'value')).toBe('')
    await host.env(PHONE)
    expect(read(host, 'worth-name')).toEqual(['WAREHOUSE_KEY'])
    expect(JSON.stringify(host.tree())).not.toContain(SECRET)
  })
  it('opens no page over the wall that nobody asked for', async () => {
    await open('values', { id: 'shop-prod' }, FOLD)
    expect(there('value-field')).toBe(true)
    await host.env(PHONE)
    expect(!!host.prop('values-panes', 'showDetail')).toBe(false)
  })
  it('is still in the word of a setting, and the word is open', async () => {
    await open('settings', { id: 'shop-prod' }, PHONE)
    await host.emit('sentence:0', 'select', ['branch'])
    await host.type('word', 'release')
    await turned(() => [host.prop('word', 'value'), there('editor:branch')])
    expect(host.prop('word-page', 'title')).toBe('The branch it follows')
    await host.emit('settings-panes', 'dismiss')
    expect(there('editor:branch')).toBe(false)
  })
})

describe('what a person chose', () => {
  it('is the same moment and the same hours in every room', async () => {
    await open('env', {}, DESK)
    await host.select('hours', 1)
    await host.tick(200)
    const [hours] = host.prop('hours', 'options') as string[]
    expect(hours).toBe('3 h')
    const chosen = () => (host.prop('hours', 'options') as string[])[Number(host.prop('hours', 'selected'))]
    expect(chosen()).toBe('6 h')
    await turned(chosen)
    // Six hours are no choice of a phone's: they are one there while they are chosen.
    await host.env(PHONE)
    expect(host.prop('hours', 'options')).toEqual(['3 h', '6 h', '24 h'])
    await host.select('hours', 2)
    expect(host.prop('hours', 'options')).toEqual(['3 h', '24 h'])
  })
  it('is the sheet a page was turned under, with what it had begun', async () => {
    host = await app(worker(world(), { without: new Set(['iii-cloud::clone']) }), { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    await host.press('hand')
    const sheets = () => host.findAll({ type: 'Sheet', title: 'Hand it to an agent', open: true }).length
    expect(sheets()).toBe(1)
    await turned(sheets)
  })
  it('is a value typed in a card of Home, and is nowhere once it is sent', async () => {
    const VALUE = 'made-up-77'
    host = await app(worker(world()), { env: PHONE })
    await host.mount('root')
    await host.tick(200)
    const field = 'value:CHAT_WEBHOOK_SECRET'
    await host.type(field, VALUE)
    for (const room of [TURNED, FOLD, DESK, PHONE]) {
      await host.env(room)
      await host.tick(200)
    }
    expect(host.prop(field, 'value')).toBe(VALUE)
    await host.press('give:CHAT_WEBHOOK_SECRET')
    await host.tick(200)
    expect(JSON.stringify(host.tree())).not.toContain(VALUE)
  })
  it('is a new project as it was put together', async () => {
    host = await app(giveBegin(worker(world())), { env: PHONE })
    await host.mount('new')
    await host.tick(300)
    await host.select('sentence', 'env')
    await host.press('name:other')
    await host.type('name', 'preview-7')
    await turned(() => [host.prop('name', 'value'), there('env-name')])
  })
  it('is the code of a sign-in that was copied, with the wait for it', async () => {
    const device = {
      user_code: 'ABCD-1234',
      verification_uri: 'https://cloud.example/device',
      expires_at: '2026-12-18T18:27:00Z',
    }
    const waits = status({ connection: { ...(status().connection as Json), status: 'waiting', teams: [], device } })
    host = await app(worker(world(), { status: waits }), { env: PHONE })
    await host.mount('root')
    await host.tick(200)
    await host.press('open-browser')
    await host.tick(50)
    expect(read(host, 'code')[0]).toBe('Waiting for you there')
    await turned(() => [read(host, 'code')[0], read(host, 'user-code').join('')])
  })
})

describe('what a person can do', () => {
  const words = () => read(host, 'steps')
  it('keeps all its words on an upright phone, whatever the size of its text', async () => {
    await open('env', {}, PHONE)
    // As wide as its words, and the next line where there is no room: a share of the line would cut them.
    expect(words()).toContain('Back to #56')
    expect(host.prop('back:cour-prod', 'weight')).toBeUndefined()
    await host.env(TURNED)
    expect(host.prop('back:cour-prod', 'weight')).toBe(1)
  })
  it('and on a small tablet, where they stand in the half beside the list, with the hours to choose from', async () => {
    host = await app(giveInside(worker(world()), inside()), { env: { ...FOLD, width: 744, height: 1133 } })
    await host.mount('root')
    await host.tick(400)
    /** Whether a Row it is in goes on in the next line. */
    const goesOn = (tag: string) => {
      const under = (n: Node): Node[] => [
        n,
        ...Object.values(n.slots ?? {})
          .flat()
          .flatMap(under),
      ]
      const rows = [host.tree()]
        .flat()
        .flatMap((n) => under(n as Node))
        .filter((n) => n.type === 'Row' && n.props?.wrap)
      return rows.some((n) => under(n).some((x) => x.props?.testTag === tag))
    }
    const wraps = () => [host.prop('back:cour-prod', 'weight') ?? null, goesOn('back:cour-prod'), goesOn('hours')]
    expect(wraps()).toEqual([null, true, true])
    // A larger one has room for both in a line.
    await host.env({ ...FOLD, width: 944 })
    expect(wraps()).toEqual([1, false, true])
  })
  it('chooses among rows where a phone has no room for long words side by side', async () => {
    await open('settings', { id: 'shop-prod' }, PHONE)
    await host.emit('sentence:0', 'select', ['trigger'])
    const rows = tagged(host, 'pick:').length
    expect(rows).toBeGreaterThan(1)
    await host.env(DESK)
    expect(host.prop('pick', 'options')).toHaveLength(rows)
  })
})

describe('a phone on its side', () => {
  it('is a phone, with its tabs in the bar', async () => {
    await open('env')
    // A desk has the side, a fold a wide bar over two columns: neither is here.
    expect(host.prop('tabs', 'compact')).toBe(true)
    // They take all they need: they slide in a width that leaves the project its name, in large text too.
    expect(host.prop('tabs-scroll', 'width')).toBe(844 - 360)
    expect(host.prop('tabs', 'width')).toBeUndefined()
    expect(tagged(host, 'tree')).toEqual([])
    host.dispose()
    for (const env of [PHONE, FOLD]) {
      await open('env', {}, env)
      expect([there('tabs-scroll'), host.prop('tabs', 'compact') ?? false], JSON.stringify(env)).toEqual([true, false])
      if (env !== FOLD) host.dispose()
    }
    await host.env(DESK)
    expect([there('tabs-scroll'), host.prop('tabs', 'compact')]).toEqual([false, true])
  })
  it('is told from a fold and a desk by its height, where the app says one', async () => {
    for (const [env, size] of [
      [TURNED, 28],
      [{ ...TURNED, width: 1200 }, 28],
      [FOLD, 26],
      [DESK, 26],
      // An older app says none.
      [{ ...TURNED, height: 0 }, 26],
    ] as const) {
      await open('env', {}, env)
      expect(host.prop('trouble', 'size'), JSON.stringify(env)).toBe(size)
      host.dispose()
    }
    await open('env')
  })
})
