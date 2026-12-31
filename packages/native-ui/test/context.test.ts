/** Catalogue 10, widgets in the Context of a conversation: where one can stand, what the worker says, and its words. */
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { pipSquares } from '../src/messages.mjs'
import { createTestHost } from '../src/testing/index.mjs'
import { fixture, opsSince, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const calls = { 'demo::rates': 'cheap', 'demo::keep': null }
const host = async (options = {}) => createTestHost({ bundle: await fixture('context'), calls, ...options })

describe('what the Context adds to the schema', () => {
  it('names only rules of it that are there, and no feature of its own', () => {
    // `context.of`, `on`, `pip` and `reads` are a declaration's.
    const named = [...JSON.stringify(catalog).matchAll(/\bcontext\.([a-z]+)\b/g)].map(([, key]) => key)
    for (const key of named.filter((k) => !['of', 'on', 'reads'].includes(k))) {
      expect(catalog.context, key).toHaveProperty(key)
    }
    expect(catalog.features).not.toContain('context.v1')
  })
})

describe('the declaration', () => {
  it('goes in ready: its places, what it asks, and no size where no cell is', async () => {
    const h = await host()
    const context = { of: 'demo::sessions::order', on: 'demo::sessions::on-order-changed', pip: true }
    const [order, both] = h.ready.widgets ?? []
    expect(order).toEqual({
      ...{ id: 'order', title: 'The order', icon: 'box', blurb: '', catalog: 10, params: [], places: ['context'] },
      context: { ...context, reads: ['demo::rates'] },
    })
    // An app of an older catalogue leaves out what has no size, and takes the other for one of the Dashboard's.
    expect('sizes' in order || 'size' in order).toBe(false)
    expect(both).toMatchObject({ sizes: ['S', 'M'], size: 'M', places: ['dashboard', 'context'] })
    expect(h.ready.catalog).toBe(1)
    await h.mountContext('order', { name: 'Mugs' })
    expect(h.logs.filter((l) => l.level === 'warn')).toEqual([])
  })

  it('says nothing new for a widget of the Dashboard alone', async () => {
    const h = await createTestHost({ bundle: await fixture('messages') })
    expect(Object.keys(h.ready.widgets?.[0] ?? {})).toEqual([
      ...['id', 'title', 'icon', 'blurb', 'sizes', 'size', 'catalog', 'params'],
    ])
  })

  const ONE = `title: 'A', icon: 'box', view: () => null`
  const CONTEXT = `places: ['context'], context: { of: 'demo::of' }, text: () => 'x'`
  it.each([
    [`{ ${ONE} }`, '"a" sizes: need at least one of S, M, L, XL'],
    [`{ ${ONE}, places: [] }`, '"a" places: need dashboard, context or both'],
    [`{ ${ONE}, places: ['page'] }`, '"a" places: unknown place "page"'],
    [`{ ${ONE}, ${CONTEXT}, places: ['context', 'context'] }`, '"a" places: repeat a place'],
    [
      `{ ${ONE}, sizes: ['M'], context: { of: 'demo::of' } }`,
      `"a" context: is for the Context, which isn't one of its places`,
    ],
    [`{ ${ONE}, sizes: ['M'], text: () => 'x' }`, `"a" text: is for the Context, which isn't one of its places`],
    [`{ ${ONE}, ${CONTEXT}, sizes: ['M'] }`, `"a" sizes: is for the Dashboard, which isn't one of its places`],
    [`{ ${ONE}, ${CONTEXT}, params: {} }`, `"a" params: is for the Dashboard, which isn't one of its places`],
    [`{ ${ONE}, ${CONTEXT}, context: undefined }`, '"a" context: must say of: the function that knows a conversation'],
    [`{ ${ONE}, ${CONTEXT}, text: undefined }`, '"a": has no text, which one of the Context needs'],
    [`{ ${ONE}, ${CONTEXT}, context: { of: 'of' } }`, '"a" context.of: "of" is not a function id (<ns>::…)'],
    [
      `{ ${ONE}, ${CONTEXT}, context: { of: 'other::of' } }`,
      '"a" context.of: must be of demo (demo::…), not other::of',
    ],
    [`{ ${ONE}, ${CONTEXT}, context: { of: 'demo::of', on: 'other::on' } }`, '"a" context.on: must be of demo'],
    [`{ ${ONE}, ${CONTEXT}, context: { of: 'demo::of', reads: ['b::c'] } }`, '"a" context.reads: must be of demo'],
    [`{ ${ONE}, ${CONTEXT}, context: { of: 'demo::of', pip: 1 } }`, '"a" context.pip: must be true or false'],
  ])('is refused when it is wrong: %s', async (widget, error) => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-context-'))
    try {
      const entry = join(dir, 'app.tsx')
      writeFileSync(
        entry,
        `import { defineApp, defineWidget, Page } from '@iii-dev/native-ui'
         defineApp({ pages: { root: () => <Page title="x" /> }, widgets: { a: defineWidget(${widget} as never) } })`,
      )
      await expect(buildNativeUi({ entry, outfile: join(dir, 'native.js'), ns: 'demo' })).rejects.toThrow(error)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('is one of three at most, which the build says', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-context-'))
    const log = { info() {}, warn() {}, error() {} }
    try {
      const entry = join(dir, 'app.tsx')
      const build = (many: number) => {
        const one = `defineWidget({ ${ONE}, ${CONTEXT} } as never)`
        const widgets = Array.from({ length: many }, (_, n) => `w${n}: ${one}`).join(', ')
        writeFileSync(
          entry,
          `import { defineApp, defineWidget, Page } from '@iii-dev/native-ui'
           defineApp({ pages: { root: () => <Page title="x" /> }, widgets: { ${widgets} } })`,
        )
        return buildNativeUi({ entry, outfile: join(dir, 'native.js'), ns: 'demo', log })
      }
      expect((await build(3)).widgets).toHaveLength(3)
      await expect(build(4)).rejects.toThrow('at most 3 widgets for the Context, got 4: w0, w1, w2, w3')
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('is written beside the bundle, whose smoke run mounts it where it stands', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-context-'))
    const log = { info() {}, warn() {}, error() {} }
    try {
      const outfile = join(dir, 'native.js')
      const made = await buildNativeUi({ entry: join(pkg, 'test/fixtures/context.tsx'), outfile, ns: 'demo', log })
      expect(made.widgets.map((w) => w.places)).toEqual([['context'], ['dashboard', 'context']])
      expect(JSON.parse(readFileSync(made.widgetsFile as string, 'utf8'))).toEqual(made.widgets)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})

describe('one in the Context', () => {
  it('knows the conversation, its width and what the worker answered', async () => {
    const h = await host()
    const inst = await h.mountContext('order', { name: 'Mugs', done: 1, all: 3 }, { w: 300, session: 'c1' })
    expect(h.tree(inst)?.type).toBe('Widget')
    expect(h.contextShows(inst)).toEqual({ shows: 'view', text: 'Mugs, 1 of 3' })
    expect(h.prop('name', 'text')).toBe('Mugs L 0 cheap')
    expect(h.prop('place', 'text')).toBe('context 300 c1')
    expect(h.prop('boxes', 'size')).toBe('stack')
  })

  it('takes another answer and another width in place', async () => {
    const h = await host()
    const inst = await h.mountContext('order', { name: 'Mugs', done: 1, all: 3 })
    await h.press('strip')
    const [node, from] = [h.find('name').id, h.messages.length]
    await h.setKnown(inst, { name: 'Caps', done: 2, all: 3 })
    await h.resizeContext(inst, 280)
    expect(h.find('name').id).toBe(node)
    expect(h.prop('name', 'text')).toBe('Caps L 1 cheap')
    expect(h.prop('place', 'text')).toBe('context 280 s1')
    expect(h.contextShows(inst).text).toBe('Caps, 2 of 3')
    // Nothing was made again.
    expect(opsSince(h, from).filter(([op]) => op === 1)).toEqual([])
    const after = h.messages.length
    await h.setKnown(inst, { name: 'Caps', done: 2, all: 3 })
    expect(h.messages.length).toBe(after)
  })

  it('is its words when its view throws, and is tried again with the next answer', async () => {
    const h = await host()
    const inst = await h.mountContext('order', { name: 'broken' })
    expect(h.contextShows(inst)).toEqual({ shows: 'text', text: 'broken, 0 of 0' })
    expect(h.errors.filter((e) => !e.fatal).map((e) => e.message)).toContain('a view that throws')
    await h.setKnown(inst, { name: 'Mugs' })
    expect(h.contextShows(inst)).toEqual({ shows: 'view', text: 'Mugs, 0 of 0' })
    // Its neighbour never noticed.
    const other = await h.mountContext('order', { name: 'Caps' })
    expect(h.contextShows(other).shows).toBe('view')
  })

  it('has no words when text gives none, which is said', async () => {
    const h = await host()
    const inst = await h.mountContext('order', { name: 'mute' })
    expect(h.contextShows(inst)).toEqual({ shows: 'view', text: null })
    expect(h.errors.map((e) => e.message)).toContain('widget "order": text must answer words')
  })

  it('leaves nothing behind when it goes', async () => {
    const h = await host()
    const inst = await h.mountContext('order', { name: 'Mugs' })
    await h.unmountContext(inst)
    expect(h.findAll({ type: 'Widget' })).toEqual([])
  })

  it('is the same view as on the Dashboard, which knows nothing', async () => {
    const h = await host()
    await h.mountWidget('both', {}, { size: 'S', w: 170, h: 120 })
    expect(h.prop('place-both', 'text')).toBe('dashboard S {}')
    const inst = await h.mountContext('both', { name: 'Mugs' })
    expect(h.findAll('place-both', { within: h.roots.get(inst) }).map((n) => h.prop(n.id, 'text'))).toEqual([
      'context L {"name":"Mugs"}',
    ])
  })

  it('is refused where the declaration puts it nowhere', async () => {
    const h = await createTestHost({ bundle: await fixture('messages') })
    await expect(h.mountContext('place')).rejects.toThrow('the bundle declares no widget "place" of the Context')
  })
})

describe('what it may do', () => {
  const refused = (h: Awaited<ReturnType<typeof host>>) => h.errors.filter((e) => /demo::keep/.test(e.message)).length

  it('calls by itself only what it said it reads, until it is touched', async () => {
    const h = await host()
    await h.mountContext('order', { name: 'Mugs' })
    expect(h.prop('name', 'text')).toContain('cheap')
    expect(refused(h)).toBe(1)
    await h.press('keep')
    expect(refused(h)).toBe(1)
  })

  const poster = 'data:image/png;base64,iVBORw0KGgo='
  const file = { data: 'AA==', size: 1, mime: 'video/mp4' }
  /** A worker with a widget of the Context and a message that have one id, each with a body and `reads` of its own. */
  const twins = async (widget: string, message: string) => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-context-'))
    try {
      const [entry, outfile] = [join(dir, 'app.tsx'), join(dir, 'native.js')]
      writeFileSync(
        entry,
        `import { Button, Column, defineApp, defineMessage, defineWidget, iii, Image, Page, RemoteScreen, Video, Widget } from '@iii-dev/native-ui'
         void [Button, Column, iii, Image, RemoteScreen, Video]
         const a = defineWidget({
           title: 'A', icon: 'box', places: ['context'], context: { of: 'demo::of', reads: ['demo::cover'] }, text: () => 'x',
           view: () => <Widget>${widget}</Widget>,
         })
         const message = defineMessage({
           id: 'a', of: ['demo::put'], reads: ['demo::bytes'], params: () => ({}), text: () => 'x', view: () => ${message},
         })
         defineApp({ pages: { root: () => <Page title="x" /> }, widgets: { a }, messages: [message] })`,
      )
      await buildNativeUi({ entry, outfile, ns: 'demo', log: { info() {}, warn() {}, error() {} } })
      return createTestHost({
        bundle: readFileSync(outfile, 'utf8'),
        calls: { 'demo::cover': () => file, 'demo::bytes': () => file, 'demo::more': () => file },
        strict: false,
      })
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  }
  /** What the build says against it. A host that came all the same is too large to print. */
  const refusal = (made: ReturnType<typeof twins>) =>
    made.then(
      () => 'it was built',
      (e: Error) => e.message,
    )
  const video = (fn: string, tag: string) =>
    `<Video testTag="${tag}" src={{ fn: '${fn}' }} label="It" poster="${poster}" />`
  const put = [{ fn: 'demo::put', input: {}, output: {}, state: 'done' as const }]

  it('shows by itself only the files of its own reads, and not those of a message with its id', async () => {
    const image = (fn: string) => `<Image file={{ fn: '${fn}' }} />`
    const h = await twins(image('demo::cover'), image('demo::bytes'))
    await h.mountContext('a')
    await h.mountMessage('a', put)
    expect(h.violations).toEqual([])
    // The build mounts a widget once, so it says so there already.
    expect(await refusal(twins(image('demo::bytes'), image('demo::bytes')))).toMatch(
      /Image \d+ of the widget "a" of the Context shows a file of demo::bytes/,
    )
    const other = await twins(image('demo::cover'), image('demo::cover'))
    await other.mountMessage('a', put)
    expect(other.violations.join()).toMatch(/Image \d+ of the message "a" shows a file of demo::cover/)
  })

  it('has the rest of the files after a touch on it, and not after one on the message beside it', async () => {
    const press = (tag: string) => `<Button testTag="${tag}" title="Press" onPress={() => {}} />`
    const h = await twins(
      `<Column>${press('on-widget')}${video('demo::more', 'widget')}</Column>`,
      `<Column>${press('on-message')}${video('demo::more', 'message')}</Column>`,
    )
    await h.mountContext('a')
    await h.mountMessage('a', put)
    await h.press('on-message')
    await expect(h.readFile('message')).resolves.toMatchObject({ size: 1 })
    await expect(h.readFile('widget')).rejects.toThrow(/any other waits for a touch/)
    await h.tick(5_001)
    await h.press('on-widget')
    await expect(h.readFile('widget')).resolves.toMatchObject({ size: 1 })
    await expect(h.readFile('message')).rejects.toThrow(/any other waits for a touch/)
  })

  it('has no RemoteScreen, whatever it declares', async () => {
    expect(await refusal(twins(`<RemoteScreen session="s" wire={{}} />`, `<Column />`))).toMatch(
      /RemoteScreen \d+ is in the widget "a" of the Context: it is in none/,
    )
  })

  it('copies nothing by itself', async () => {
    const h = await twins(
      `<Button testTag="copy" title={(iii.clipboard.writeText('by itself').catch((e) => iii.reportError(e)), 'Copy')}
         onPress={() => iii.clipboard.writeText('asked for')} />`,
      `<Column />`,
    )
    await h.mountContext('a')
    expect(h.clipboard).toEqual([])
    await h.press('copy')
    expect(h.clipboard).toEqual(['asked for'])
  })

  it('opens the web after a touch, as a message does', async () => {
    const h = await host()
    await h.mountContext('order', { name: 'Mugs' })
    const before = h.errors.length
    await h.press('web')
    expect(h.errors.length).toBe(before)
  })
})

describe('the squares of the header', () => {
  it.each([
    [0, 5, { squares: 5, full: 0 }],
    [13, 22, { squares: 12, full: 7 }],
    [1, 400, { squares: 12, full: 1 }],
    [399, 400, { squares: 12, full: 11 }],
    [22, 22, { squares: 12, full: 12 }],
    [6, 5, null],
    [0, 0, null],
  ])('%i of %i', (done, all, is) => {
    expect(pipSquares(done, all, catalog.limits.maxPipSquares)).toEqual(is)
  })
})
