/**
 * The whole app in an iii app that draws the first catalogue alone: it is told of no node, prop or event that came
 * later, which it wouldn't draw. The table is the catalogue's own (SINCE).
 */
import { expect, it } from 'vitest'
import { SINCE } from '../../../packages/native-ui/src/generated/catalog'
import { always, callsOf, crossTab, exists, FakeBrowser, film, openTab, start } from './fake'

/** Later than the first catalogue, by `Type`, `Type.prop` or `Type.onEvent`. */
const LATER = Object.entries(SINCE as Record<string, number>).filter(([, n]) => n > 1)

it('goes through every screen with nothing of a later catalogue', async () => {
  const warned: string[] = []
  const request = { handoff_id: 'h1', instructions: 'Sign in', confirm_label: 'Done', timestamp: 5 }
  const step = { id: 1, rev: 1, kind: 'write', text: 'Wrote in “Email”', began: 1, ended: 2, ok: true }
  const agent = { kind: 'agent', conversation: { id: 'c1', name: 'Checkout redesign' }, since: 1, step }
  const fake = new FakeBrowser([
    { session_id: 's1', url: 'https://shop.acme.example/', title: 'acme', holder: agent },
    { session_id: 's2', url: 'https://paylane.example/docs', title: 'Docs', active: false, last_used_ms: 5 },
    { session_id: 's3', url: 'https://admin.acme.example/', title: 'Admin', incognito: true, handoffs: [request] },
    { session_id: 's4', url: 'https://shop.acme.example/pay', title: 'Pay', asks: 1 },
  ])
  fake.visits = [{ url: 'https://shop.acme.example/lamp', title: 'Lamp', timestamp: 3 }]
  fake.wrong.s1 = [
    { id: 7, kind: 'threw', path: '/orders.tsx', line: 41, secret_text: 'TypeError', first: 1, last: 2, times: 2 },
  ]
  fake.part = {
    ref: 'p1',
    tag: 'h2',
    attributes: { class: 'product-title' },
    outer_html: '<h2 class="product-title">Desk lamp, brass</h2>',
    text: 'Desk lamp, brass',
    bounds: { x: 14, y: 440, width: 262, height: 46 },
    url: 'https://shop.acme.example/',
    console_recent: [],
  }
  fake.recordings = [
    film({ recording_id: 'r3', session_id: 's1', state: 'recording' }),
    film({ recording_id: 'r2', session_id: 's1', note: 'The disk is full', kept: { bucket: 'studio', key: 'a.mp4' } }),
    film({ recording_id: 'r1', session_id: 's1', state: 'unfinished' }),
  ]
  let choice = 'Find in page'
  const { host } = await start({
    fake,
    catalog: 1,
    ui: always(() => choice),
    log: (level, message) => {
      if (level !== 'debug' && level !== 'info') warned.push(message)
    },
  })

  const drawn = new Set<string>()
  const look = () => {
    for (const node of host.findAll({}, { templates: true })) {
      drawn.add(node.type)
      for (const name of Object.keys(node.props ?? {})) {
        if (name !== 'events') drawn.add(`${node.type}.${name}`)
      }
      for (const event of (node.props?.events as string[] | undefined) ?? [])
        drawn.add(`${node.type}.on${event[0].toUpperCase()}${event.slice(1)}`)
    }
  }
  look()
  await openTab(host, 's1')
  look()
  await host.press('line-title')
  expect(exists(host, 'steps')).toBe(true)
  look()
  await host.press('take-over')
  look()
  await host.press('address')
  look()
  await host.press('address-cancel')
  await host.press('tab-menu')
  look()
  await host.press('find-close')
  for (const name of ['Console', 'Network', 'Where this tab was']) {
    choice = name
    await host.press('tab-menu')
    look()
    await host.back()
  }
  choice = 'Recordings'
  await host.press('tab-menu')
  for (const id of ['r3', 'r2', 'r1']) {
    look()
    await host.itemPress('recordings-list', id)
    expect(exists(host, 'recording-who')).toBe(true)
    look()
    await host.back()
  }
  await host.back()
  choice = 'What went wrong'
  await host.press('tab-menu')
  await host.press('wrong:7')
  expect(exists(host, 'wrong-detail')).toBe(true)
  expect(host.find('wrong-ask').props?.text).toBe('Copy for the chat')
  look()
  await host.select('wrong-which', 1)
  look()
  await host.press('wrong-close')
  choice = 'Show the site as a computer'
  await host.press('tab-menu')
  await host.emit('screen', 'frame', [390, 700, true])
  expect(host.find('screen').props?.mobile).toBe(false)
  look()
  choice = 'Copy for the chat'
  await host.emit('screen', 'longPress', [20, 30])
  expect(host.clipboard.at(-1)).toContain('`Desk lamp, brass` (`h2.product-title`)')
  look()
  await openTab(host, 's2')
  look()
  await openTab(host, 's3')
  look()
  await host.env({ online: false })
  look()
  await host.env({ online: true, windowClass: 'wide' })
  look()
  fake.overrides['browser::navigate'] = (p) => ({ ok: false, url: p.url, error: 'net::ERR_ABORTED' })
  await host.press('new-tab')
  await host.settle()
  expect(exists(host, 'place')).toBe(true)
  look()
  await host.type('new-tab-field', 'nope.acme.example')
  await host.submit('new-tab-field')
  await host.tick(1500)
  expect(exists(host, 'load-error')).toBe(true)
  look()
  await host.emitObserved('browser::on-session-stopped', { session_id: 'n1', reason: 'crashed', timestamp: 1 })
  look()
  await crossTab(host, 's4')
  // Without a notice that can be answered there is no Undo: it stops at once, as it did.
  expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 's4' }])
  look()

  expect(drawn.size).toBeGreaterThan(60)
  expect(LATER.filter(([what]) => drawn.has(what))).toEqual([])
  expect(warned).toEqual([])
  expect(host.failed).toBeNull()
})

it('knows a later one when it sees it', async () => {
  const { host } = await start({ tabs: [{ session_id: 's1', url: 'https://shop.acme.example/' }], catalog: 9 })
  const types = new Set(host.findAll({}).map((n) => n.type))
  expect(LATER.map(([what]) => what)).toContain('Tiles')
  expect(types).toContain('Tiles')
})
