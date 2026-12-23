/** A phone on its side, and every other size a page is turned into while somebody uses it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, FOLD, TURNED, tagged, worker } from './fake'
import { giveInside, inside } from './inside'
import { world } from './world'

let host: TestHost
afterEach(() => host.dispose())
const there = (tag: string) => host.findAll(tag).length > 0
async function open(page: string, params = {}, env: object = TURNED) {
  host = await app(giveInside(worker(world()), inside()), { env })
  await host.mount(page, { id: 'cour-prod', ...params })
  await host.tick(400)
}

const PHONE = { windowClass: 'compact', width: 390, height: 844 }
/** Every size a page can be turned into, and back to the first. */
const ROOMS = [FOLD, DESK, TURNED, FOLD, PHONE, DESK, PHONE, TURNED, PHONE] as const
/** Through every size: what is read there is said to be the same as before. */
async function turned(read: () => unknown) {
  const before = read()
  for (const room of ROOMS) {
    await host.env(room)
    await host.tick(100)
    expect(read(), JSON.stringify(room)).toEqual(before)
  }
}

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
    expect(host.prop('worth', 'title')).toBe('WAREHOUSE_KEY')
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

describe('a phone on its side', () => {
  it('is a phone, with its tabs in the bar', async () => {
    await open('env')
    // A desk has the side, a fold a wide bar over two columns: neither is here.
    expect(there('tabs-scroll')).toBe(false)
    expect(host.prop('tabs', 'compact')).toBe(true)
    expect(tagged(host, 'tree')).toEqual([])
    host.dispose()
    await open('env', {}, { windowClass: 'compact', width: 390, height: 844 })
    expect(there('tabs-scroll')).toBe(true)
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
