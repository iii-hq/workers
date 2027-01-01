/** Catalogue 7 (the canvas): the schema, which three hosts are built from and has to hold together by itself, then the SDK and the test host. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createTestHost, HostError, type TestHost, type TestHostOptions, VmFailure } from '../src/testing/index.mjs'
import { fixture, mounted, opsSince, pkg } from './helpers'

interface Prop {
  tag: number
  name: string
  type: string
  enum?: string
  doc?: string
}
interface Type {
  tag: number
  name: string
  doc?: string
  props: Prop[]
  events: string[]
  slots: { slot: number; name: string; many: boolean }[]
}

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const type = (name: string): Type => catalog.types.find((t: Type) => t.name === name)
const event = (name: string) => catalog.events.find((e: { name: string }) => e.name === name)
const request = (name: string) => catalog.protocol.requests.find((r: { name: string }) => r.name === name)

/** Every doc of the catalogue, by where it stands. */
function docs(value: unknown, at = ''): [string, string][] {
  if (typeof value === 'string') return [[at, value]]
  if (value === null || typeof value !== 'object') return []
  return Object.entries(value).flatMap(([key, v]) => docs(v, `${at}/${(v as { name?: string })?.name ?? key}`))
}

describe('the words of the catalogue', () => {
  it('name only limits, enums and rules that are there', () => {
    const { limits, enums } = catalog
    const sections: Record<string, object> = {
      limits,
      enums,
      media: catalog.media,
      timeAndData: catalog.timeAndData,
      surface: catalog.surface,
      env: catalog.protocol.env,
    }
    const named = new RegExp(`(?<![\\w/])(${Object.keys(sections).join('|')})\\.([a-zA-Z]+)`, 'g')
    const lost: string[] = []
    for (const [at, text] of docs(catalog)) {
      for (const [whole, section, key] of text.matchAll(named))
        if (!(key in sections[section])) lost.push(`${at}: ${whole}`)
    }
    expect(lost).toEqual([])
  })

  it('name in brackets, inside surface, only its own rules', () => {
    const lost: string[] = []
    for (const [at, text] of docs(catalog.surface)) {
      for (const [, key] of text.matchAll(/\(([a-z]+)\)/g)) if (!(key in catalog.surface)) lost.push(`${at}: (${key})`)
    }
    expect(lost).toEqual([])
  })

  it('have a rule for every rule the types point to, and use every rule they have', () => {
    const all = docs(catalog).map(([, text]) => text)
    const inside = docs(catalog.surface).map(([, text]) => text)
    for (const key of Object.keys(catalog.surface)) {
      if (key === 'doc') continue
      const used = all.some((t) => t.includes(`surface.${key}`)) || inside.some((t) => t.includes(`(${key})`))
      expect(used, key).toBe(true)
    }
  })
})

describe('what catalogue 7 adds to the schema', () => {
  it('four types, on the tags that were free', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(7)
    const added = ['Canvas', 'Compare', 'Blocks', 'Pin'].map((name) => [name, type(name).tag])
    expect(added).toEqual([
      ['Canvas', 67],
      ['Compare', 68],
      ['Blocks', 79],
      ['Pin', 88],
    ])
    expect(type('Canvas').slots).toEqual([expect.objectContaining({ slot: 0, name: 'bar', many: true })])
  })

  it('one event of its own, play: the other meanings were there, with arguments by type', () => {
    expect(
      catalog.events
        .filter((e: { doc?: string }) => e.doc?.startsWith('Catalogue 7'))
        .map((e: { name: string }) => e.name),
    ).toEqual(['play'])
    expect(event('play').tag).toBe(28)
    const args = (name: string, of: string) => event(name).argsByType?.[of] ?? event(name).args
    expect(Object.fromEntries(type('Canvas').events.map((e) => [e, args(e, 'Canvas')]))).toEqual({
      press: ['board', 'x', 'y'],
      longPress: ['board', 'x', 'y'],
      select: ['id'],
      open: ['pin'],
      play: ['board'],
      region: ['x', 'y', 'w', 'h', 'zoom'],
      link: ['href'],
      dismiss: [],
      ready: [],
      error: ['message'],
    })
    expect(type('HtmlView').events).toEqual(['link', 'error', 'ready', 'frame', 'end'])
    expect(args('frame', 'HtmlView')).toEqual(['w', 'h', 'scale'])
    expect(args('end', 'HtmlView')).toEqual(['w', 'h'])
    // What the older types send stays as it was.
    expect(event('region').args).toEqual(['x', 'y', 'w', 'h'])
    expect(event('end').args).toEqual([])
  })

  it('states by name, the first one what a missing one means', () => {
    const { enums } = catalog
    expect(enums.boardState[0]).toBe('ready')
    expect(enums.pinState).toEqual(['draft', 'waiting', 'doing', 'done'])
    expect(enums.blockState[0]).toBe('done')
    expect(enums.labelPlace[0]).toBe('above')
    for (const name of ['Canvas', 'Compare', 'Blocks', 'Pin', 'HtmlView']) {
      for (const p of type(name).props) if (p.type === 'enum') expect(Object.keys(enums), p.name).toContain(p.enum)
    }
  })

  it('a doc for every member, and a label that says it is required', () => {
    for (const name of ['Canvas', 'Compare', 'Blocks', 'Pin']) {
      expect(type(name).doc, name).toMatch(/^Catalogue 7: /)
      for (const p of type(name).props) expect(p.doc, `${name}.${p.name}`).toBeTruthy()
    }
    for (const name of ['Canvas', 'Compare', 'Blocks']) {
      expect(type(name).props.find((p) => p.name === 'label')?.doc, name).toMatch(/^Required: /)
    }
    for (const name of ['page', 'resize', 'fold', 'cover']) {
      expect(type('HtmlView').props.find((p) => p.name === name)?.doc, name).toMatch(/^Catalogue 7/)
    }
  })

  it('a file for the requests that took bytes, and the codes one can fail with', () => {
    for (const name of ['clipboardWrite', 'share', 'saveFile']) {
      expect(request(name).args.file, name).toBe('{fn, payload?, key?}? (catalogue 7)')
    }
    expect(catalog.protocol.errorCodes).toEqual(expect.arrayContaining(['not_found', 'too_big', 'bad_answer']))
    expect(catalog.protocol.env.hinge).toMatch(/^\{at, size\} \| null/)
  })
})

/** `page` of the fixture surface.tsx on screen. */
async function surface(page: string, options: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const h = await createTestHost({ bundle: await fixture('surface'), ...options })
  await h.mount(page)
  return h
}
const log = (h: TestHost) => (h.prop('log', 'text') as string | undefined) ?? ''

describe('the version an app declares', () => {
  it('names what catalogue 7 added: types, props and events', async () => {
    const h = await mounted('undeclared7')
    const warned = h.logs.filter((l) => l.level === 'warn').map((l) => l.message.split(' is catalogue 7')[0])
    expect(warned.sort()).toEqual(
      [
        'Canvas',
        'Compare',
        'Blocks',
        'Pin',
        'HtmlView.page',
        'HtmlView.resize',
        'HtmlView.fold',
        'HtmlView.cover',
        'HtmlView.onFrame',
        'HtmlView.onEnd',
      ]
        .map((name) => `native-ui: ${name}`)
        .sort(),
    )
  })

  // An iii app of catalogue 6 would take the file for no text at all, or save an empty one.
  it('sends no file to a host of catalogue 6: unsupported at once', async () => {
    const h = await createTestHost({ bundle: await fixture('undeclared7'), catalog: 6 })
    await h.mount('root')
    for (const tag of ['copy', 'share', 'save']) await h.press(tag)
    expect(log(h)).toBe('copy unsupported, share unsupported, save unsupported')
    expect(h.requests).toEqual([])
    // And the test host takes none that was sent all the same.
    const raw = await createTestHost({ bundle: await fixture('undeclared7'), catalog: 6, rawRequests: true })
    await raw.mount('raw')
    await raw.press('touch')
    const file = { fn: 'demo::file' }
    const sent = [
      ['clipboardWrite', { file, as: 'image' }],
      ['share', { file, filename: 'a.png' }],
      ['saveFile', { file, filename: 'a.png' }],
      ['clipboardWrite', { text: 'a' }],
    ] as const
    for (const [name, args] of sent) {
      await raw.emitObserved('demo::on-raw', { method: request(name).method, args })
    }
    expect(log(raw)).toBe('raw unsupported, raw unsupported, raw unsupported, raw')
  })

  // One script for older iii apps and new ones: it declares 6, and asks env.catalog.
  it('sends one to a host of catalogue 7 whatever the app declares', async () => {
    const png = Buffer.from('iVBORw0KGgo=', 'base64')
    const serve = (payload: unknown) => {
      const { offset, length } = payload as { offset: number; length: number }
      return { data: png.toString('base64', offset, offset + length), size: png.length, mime: 'image/png' }
    }
    const h = await createTestHost({
      bundle: await fixture('undeclared7'),
      catalog: 7,
      calls: { 'demo::file': serve },
    })
    await h.mount('root')
    for (const tag of ['copy', 'share', 'save']) await h.press(tag)
    expect(log(h)).toBe('copy, share, save')
    const file = { fn: 'demo::file', key: 'k1' }
    expect(h.requests.map((r) => r.args.file)).toEqual([file, file, file])
    expect([h.clipboardFiles.length, h.shared.length, h.saved.length]).toEqual([1, 1, 1])
  })

  it('keeps an app of catalogue 7 off a host of catalogue 6', async () => {
    const failure = createTestHost({ bundle: await fixture('surface'), catalog: 6 })
    await expect(failure).rejects.toThrow(VmFailure)
    await expect(failure).rejects.toThrow(/needs catalog 7; this host renders 6/)
  })
})

describe('a place asked for', () => {
  /** What was sent for `view` (or `page`) of `tag` since message `from`. */
  const asked = (h: TestHost, from: number, tag: string) => {
    const { id, type: name } = h.find(tag)
    const prop = type(name).props.find((p) => p.name === (name === 'Canvas' ? 'view' : 'page'))?.tag
    return opsSince(h, from)
      .filter((op) => op[0] === 2 && op[1] === id && op[2] === prop)
      .map((op) => op[3])
  }
  const places = async () => {
    const h = await surface('places')
    const ask = async (step: string, tag: string) => {
      const from = h.messages.length
      await h.emitObserved('demo::on-place', step)
      return asked(h, from, tag)
    }
    return { h, ask }
  }

  it('goes out each time its signal is set, with the value it had too, whatever the app listens to', async () => {
    const { ask } = await places()
    for (let i = 0; i < 3; i++) expect(await ask('all', 'held')).toEqual([{ all: true }])
    // Two steps are two steps.
    for (let i = 0; i < 2; i++) expect(await ask('closer', 'held')).toEqual([{ by: 1.35 }])
    expect(await ask('nowhere', 'held')).toEqual([null])
    expect(await ask('nowhere', 'held')).toEqual([])
  })

  it('is the same for a page the person may have made wider', async () => {
    const { ask } = await places()
    for (let i = 0; i < 2; i++) expect(await ask('phone', 'page')).toEqual([{ w: 390, h: 844 }])
  })

  it.each([
    ['made in the JSX', 'made', [{ boards: ['addr'], pad: 8 }]],
    ['read out of data that a poll replaces', 'picked', [{ boards: ['addr'] }]],
    ['of a page, made in the JSX', 'wide', [{ w: 820 }]],
  ])('%s goes out when it changes, never with a poll that pulls the surface back', async (_, tag, other) => {
    const { ask } = await places()
    for (let i = 0; i < 2; i++) expect(await ask('poll', tag)).toEqual([])
    expect(await ask('other', tag)).toEqual(other)
  })

  it('is once where nothing it is made of changes', async () => {
    const { h } = await places()
    const from = h.messages.length
    for (const step of ['all', 'poll', 'other']) await h.emitObserved('demo::on-place', step)
    expect(asked(h, from, 'literal')).toEqual([])
    expect(h.prop('literal', 'view')).toEqual({ all: true })
  })
})

describe('what goes on the wire', () => {
  it('a Canvas with its bar in slot 0, one id or several', async () => {
    const h = await surface('root')
    expect(h.find('canvas').slots?.bar?.map((n) => n.type)).toEqual(['IconButton'])
    expect(h.prop('canvas', 'selected')).toBeUndefined()
    await h.emitObserved('demo::on-step', 'several')
    expect(h.prop('canvas', 'selected')).toEqual(['cart', 'addr'])
    await h.emitObserved('demo::on-step', 'no-bar')
    expect(h.find('canvas').slots?.bar ?? []).toEqual([])
  })

  it('a Pin and a Blocks bound to a row, a Compare with its enums by name', async () => {
    const h = await surface('pieces')
    const [pin] = h.findAll({ type: 'Pin' }, { templates: true })
    expect(pin.props).toMatchObject({ n: { $item: 'n' }, state: 'doing', hue: 'blue' })
    const blocks = h.findAll({ type: 'Blocks' }, { templates: true })
    expect(blocks.map((b) => b.props?.items)).toContainEqual({ $item: 'items' })
    expect(h.find('compare').props).toMatchObject({ mode: 'side', at: 0.4, before: { fn: 'demo::file' } })
    expect(h.find('blocks').props).toMatchObject({ size: 'tile' })
  })

  it('the hinge, null until a host says where it is, and again only when it moved', async () => {
    const h = await surface('hinge')
    expect(h.prop('hinge', 'text')).toBe('none')
    await h.env({ posture: 'book', hinge: { at: 420, size: 0 } })
    expect(h.prop('hinge', 'text')).toBe('420 0')
    // The same place in a new object is no change for the script.
    await h.deliver([[5, { hinge: { at: 420, size: 0 } }]])
    await h.env({ posture: 'flat', hinge: null })
    expect(log(h)).toBe('posture hinge 420+0, posture hinge flat')
  })

  it('no hinge for a host of catalogue 6 to say', async () => {
    const h = await createTestHost({
      bundle: await fixture('undeclared7'),
      env: { hinge: { at: 1, size: 0 } },
      catalog: 6,
    })
    expect((h.initInfo() as { env: object }).env).not.toHaveProperty('hinge')
  })
})

describe('a Canvas under the person’s hand', () => {
  const step = (h: TestHost, name: string) => h.emitObserved('demo::on-step', name)

  it('is tapped on a board, in its middle when not said, and beside them', async () => {
    const h = await surface('root')
    await h.press('canvas', 'cart', 0.25, 0.8)
    await h.press('canvas', 'addr')
    await h.press('canvas', 'next')
    await h.press('canvas', null, 420, -12.5)
    await h.longPress('canvas', 'cart', 0, 1)
    await h.longPress('canvas', ['cart', 0.1, 0.2])
    await h.longPress('canvas', null, 420, 10)
    expect(log(h)).toBe(
      [
        'press cart 0.25 0.8, press addr 0.5 0.5, press next 0.5 0.5, press  420 -12.5',
        'long cart 0 1, long cart 0.1 0.2, long  420 10',
      ].join(', '),
    )
  })

  it.each([
    ['a board that is not there', ['gone'], /"gone" is no board with a place/],
    ['one that can not be placed', ['lost'], /"lost" is no board with a place/],
    ['a place past its edge', ['cart', 1.2, 0.5], /not on cart \(fractions 0\.\.1\)/],
    ['one covered there by a later one', ['pay', 0.75, 0.5], /over is what Canvas \d+ draws there, not pay/],
    ['nothing, where a board is', [null, 10, 10], /cart is what Canvas \d+ draws there, not nothing/],
    ['nothing, without a place', [null], /needs a place in the world/],
    ['nothing, at no number', [null, Number.NaN, 0], /needs a place in the world/],
  ])('is not tapped on %s', async (_, where, why) => {
    const h = await surface('root')
    const [board, x, y] = where as [string, number, number]
    await expect(h.press('canvas', board, x, y)).rejects.toThrow(why)
    await expect(h.longPress('canvas', board, x, y)).rejects.toThrow(why)
    expect(log(h)).toBe('')
  })

  // Prevents: a worker's own tests that wrap `press` no longer passing the typecheck, as they did before a tap had a board.
  it('is tapped through a press that waits first', async () => {
    const h = await surface('root')
    const press = h.press.bind(h)
    h.press = async (...at) => {
      await h.tick(500)
      return press(...at)
    }
    await h.press('canvas', 'cart', 0.25, 0.8)
    h.press = async (target, x, y) => press(target, x, y)
    await h.press('canvas', 'addr')
    expect(log(h)).toBe('press cart 0.25 0.8, press addr 0.5 0.5')
  })

  it('has titles and labels to choose, and pins to open', async () => {
    const h = await surface('root')
    await h.select('canvas', 'pay')
    expect(h.prop('canvas', 'selected')).toBe('pay')
    await h.select('canvas', 'phones')
    await h.open('canvas', 'n2')
    expect(log(h)).toBe('select pay, select phones, open n2')
    await expect(h.select('canvas', 'lost')).rejects.toThrow(/"lost" is no board with a place nor label/)
    await expect(h.select('canvas', 'n1')).rejects.toThrow(/"n1" is no board/)
    await expect(h.open('canvas', 'n9')).rejects.toThrow(/"n9" is no pin/)
    // A pin of a board that isn't there is drawn nowhere.
    await step(h, 'without-pay')
    await expect(h.open('canvas', 'n2')).rejects.toThrow(/"n2" is no pin on a board/)
  })

  it('plays from the arrow in a title, where a board has one', async () => {
    const h = await surface('root')
    await h.play('canvas', 'pay')
    expect(log(h)).toBe('play pay')
    // One that plays has its title over it still.
    await step(h, 'play')
    await h.play('canvas', 'pay')
    expect(log(h)).toBe('play pay, play pay')
    await expect(h.play('canvas', 'cart')).rejects.toThrow(/"cart" is no playable board with a place/)
    await expect(h.play('canvas', 'lost')).rejects.toThrow(/"lost" is no playable board/)
    await expect(h.play('log', 'pay')).rejects.toThrow(/is a Text/)
    await step(h, 'without-pay')
    await expect(h.play('canvas', 'pay')).rejects.toThrow(/"pay" is no playable board/)
  })

  it('takes the arrows from the board selected, and none where there is no other', async () => {
    const h = await surface('root')
    await expect(h.arrow('canvas', 'right')).rejects.toThrow(/nothing is selected/)
    await h.select('canvas', 'cart')
    expect(await h.arrow('canvas', 'right')).toBe('addr')
    expect(await h.arrow('canvas', 'left')).toBe('cart')
    expect(await h.arrow('canvas', 'down')).toBe('next')
    expect(await h.arrow('canvas', 'left')).toBeNull()
    expect(log(h)).toBe('select cart, select addr, select cart, select next')
    await expect(h.arrow('canvas', 'north' as 'up')).rejects.toThrow(/"north" is not one of left/)
    // Of several, from the middle of them all.
    await step(h, 'several')
    expect(await h.arrow('canvas', 'right')).toBe('pay')
  })

  it('comes to rest somewhere, in units and with its zoom', async () => {
    const h = await surface('root')
    await h.region('canvas', [-120.5, 0, 1600, 900, 0.64])
    expect(log(h)).toBe('region -120.5 0 1600 900 0.64')
    for (const wrong of [
      [0, 0, 1, 1],
      [0, 0, 0, 900, 1],
      [0, 0, 1600, 900, 0],
      [0, 0, 1600, 900, 4.1],
      [Number.NaN, 0, 1600, 900, 1],
    ]) {
      await expect(h.region('canvas', wrong as [number, number, number, number])).rejects.toThrow(
        /is not \[x, y, w, h, z/,
      )
    }
    // In still nobody moves it, but view does, and the box.
    await step(h, 'still')
    await h.region('canvas', [0, 0, 1600, 900, 0.5])
  })

  it('plays a page: it says when it is there, its links come out, Escape asks to stop it', async () => {
    const h = await surface('root')
    const nothing = /no page plays on Canvas/
    await expect(h.pageSays('canvas', 'ready')).rejects.toThrow(nothing)
    await expect(h.link('canvas', 'pay.html')).rejects.toThrow(nothing)
    await expect(h.escape('canvas')).rejects.toThrow(nothing)

    await step(h, 'play')
    await h.pageSays('canvas', 'ready')
    await h.link('canvas', 'done.html')
    await expect(h.link('canvas', '#total')).rejects.toThrow(/stays in the page/)
    await h.pageSays('canvas', 'error', 'bad_answer: the page stopped')
    await h.escape('canvas')
    expect(log(h)).toBe('ready, link done.html, error bad_answer: the page stopped, dismiss')

    await step(h, 'stop')
    await expect(h.escape('canvas')).rejects.toThrow(nothing)
  })

  it('stops pointing with Escape too, with no page that plays', async () => {
    const h = await surface('root')
    await step(h, 'point')
    await h.escape('canvas')
    expect(log(h)).toBe('dismiss')
  })

  it('leaves what is done on the page to the page, over a later board too, and draws no pin there', async () => {
    const h = await surface('root')
    await step(h, 'play')
    for (const where of [0.25, 0.75]) {
      await expect(h.press('canvas', 'pay', where, 0.5)).rejects.toThrow(/a page plays on pay/)
    }
    await expect(h.press('canvas', 'over', 0.1, 0.5)).rejects.toThrow(/a page plays on pay/)
    await expect(h.open('canvas', 'n2')).rejects.toThrow(/a page plays on pay: no pin/)
    // Beside it a tap is a tap, and the script may stop the page.
    await h.press('canvas', 'over', 0.9, 0.5)
    await h.press('canvas', null, 420, 0)
    await h.open('canvas', 'n1')
    expect(log(h)).toBe('press over 0.9 0.5, press  420 0, open n1')
    // The board that played is gone: so is the page.
    await step(h, 'without-pay')
    await expect(h.pageSays('canvas', 'ready')).rejects.toThrow(/no page plays/)
  })

  it('is only its label in a widget and in a row', async () => {
    const h = await createTestHost({ bundle: await fixture('surface') })
    await h.mountWidget('board')
    await expect(h.press('small', 'cart')).rejects.toThrow(/only its label in a widget/)
    await expect(h.select('small', 'cart')).rejects.toThrow(/only its label in a widget/)
    await h.mount('pieces')
    await expect(h.itemEmit('surfaces', 'r1', undefined, 'press', ['cart', 0.5, 0.5])).rejects.toThrow(
      /only its label in a List row/,
    )
    expect(h.prop('widget-log', 'text')).toBeUndefined()
  })

  it('and what is no Canvas has none of it', async () => {
    const h = await surface('places')
    await expect(h.arrow('page', 'left')).rejects.toThrow(/is a HtmlView/)
    await expect(h.escape('page')).rejects.toThrow(/is a HtmlView/)
    await expect(h.pageSays('log', 'ready')).rejects.toThrow(/is a Text/)
    await expect(h.press('page', 'cart')).rejects.toThrow(/only an Image or a Canvas/)
  })
})

describe('a page at its own width', () => {
  it('goes where its handle is let go: between min and max, at a stop close by, with the height that goes with it', async () => {
    const h = await surface('places')
    expect(await h.resize('page', 401)).toEqual([390, 844])
    expect(await h.resize('page', 915, { scale: 0.5 })).toEqual([915, 872])
    expect(await h.resize('page', 9000)).toEqual([1440, 900])
    expect(await h.resize('page', 100)).toEqual([320, 844])
    for (const scale of [0, 1.5]) await expect(h.resize('page', 500, { scale })).rejects.toThrow(/is no scale/)
    const told = log(h).split(', ')
    expect(told.filter((l) => /^(frame|end)/.test(l))).toEqual([
      ...['frame 390 844 1', 'end 390 844', 'frame 915 872 0.5', 'end 915 872'],
      ...['frame 1440 900 1', 'end 1440 900', 'frame 320 844 1', 'end 320 844'],
    ])
  })

  it('has handles only with page and resize', async () => {
    const h = await surface('places')
    await expect(h.resize('plain', 500)).rejects.toThrow(/has no handles/)
    await expect(h.resize('wide', 500)).rejects.toThrow(/has no handles/)
    await expect(h.resize('held', 500)).rejects.toThrow(/no page plays/)
  })

  it('says how large it is drawn, in whole dp and no larger than its size', async () => {
    const h = await surface('places')
    await h.pageSays('page', 'frame', 390, 844, 0.86)
    expect(log(h)).toBe('frame 390 844 0.86')
    for (const wrong of [
      [390.5, 844, 1],
      [390, 844, 1.2],
      [390, 844, 0],
      [100, 844, 1],
      [390, 20000, 1],
    ]) {
      const [w, tall, scale] = wrong
      await expect(h.pageSays('page', 'frame', w, tall, scale)).rejects.toThrow(/is not a page's w and h/)
    }
    await expect(h.pageSays('plain', 'frame', 390, 844, 1)).rejects.toThrow(/no page of its own size/)
  })

  it('counts a handle let go as a touch, and a size told as none', async () => {
    const h = await surface('places')
    await h.pageSays('page', 'frame', 390, 844, 1)
    await h.resize('page', 600)
    expect(log(h)).toContain('end 600 855, mic')
    expect(log(h)).not.toContain('forbidden')
  })
})

describe('a file that goes out', () => {
  const PNG = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10])
  const HTML = new TextEncoder().encode('<h1>Checkout · 28 €</h1>')
  const files: Record<string, { bytes: Uint8Array; mime: string; size?: number }> = {
    'cart.png': { bytes: PNG, mime: 'image/png' },
    'cart.html': { bytes: HTML, mime: 'text/html' },
    'huge.png': { bytes: PNG, mime: 'image/png', size: catalog.limits.maxPictureBytes + 1 },
  }
  const serve = (payload: unknown) => {
    const { path, offset, length } = payload as { path: string; offset: number; length: number }
    const found = files[path]
    if (!found) throw new HostError('not_found', `no ${path}`)
    const part = found.bytes.slice(offset, offset + length)
    return { data: Buffer.from(part).toString('base64'), size: found.size ?? found.bytes.length, mime: found.mime }
  }
  const out = (calls: TestHostOptions['calls'] = {}, options: Partial<TestHostOptions> = {}) =>
    surface('out', { calls: { 'demo::file': serve, ...calls }, ...options })
  /** A promise and what settles it. */
  const later = () => {
    let done = (_: unknown) => {}
    const promise = new Promise((resolve) => {
      done = resolve
    })
    return { promise, done }
  }

  it('is on the clipboard as a picture or as text once the host has it', async () => {
    const h = await out()
    await h.press('image')
    expect(h.clipboardFiles).toEqual([
      { file: h.requests[0].args.file, as: 'image', mime: 'image/png', size: 8, bytes: PNG },
    ])
    expect(h.clipboard).toEqual([])
    await h.press('text')
    expect(h.clipboard).toEqual(['<h1>Checkout · 28 €</h1>'])
    expect(h.clipboardFiles.at(-1)).toMatchObject({ as: 'text', mime: 'text/html' })
    await h.press('words')
    expect(h.clipboard.at(-1)).toBe('28 orders')
    expect(log(h)).toBe('image, text, words')
  })

  it.each([
    ['html-as-image', 'unsupported'],
    ['missing', 'not_found'],
    ['huge', 'too_big'],
    ['save-gone', 'not_found'],
    // What the SDK refuses by itself.
    ['as-pdf', 'invalid'],
    ['no-file', 'invalid'],
    ['foreign', 'forbidden'],
    ['share-foreign', 'forbidden'],
    ['share-nothing', 'invalid'],
    ['share-void', 'invalid'],
    ['save-nothing', 'invalid'],
  ])('fails as on a device: %s is %s, and nothing goes out', async (tag, code) => {
    const h = await out()
    await h.press(tag)
    expect(log(h)).toBe(`${tag} ${code}`)
    expect([h.clipboard, h.clipboardFiles, h.shared, h.saved]).toEqual([[], [], [], []])
  })

  it('is text only when it is UTF-8, and a part of the file only when it is one', async () => {
    const h = await out({ 'demo::file': () => ({ data: 'iVBORw==', size: 4, mime: 'text/html' }) })
    await h.press('text')
    expect(log(h)).toBe('text unsupported')
    const wrong = await out({ 'demo::file': () => ({ bytes: 4 }) })
    await wrong.press('image')
    expect(log(wrong)).toBe('image bad_answer')
  })

  it('may be drawn first: a minute after the touch, and no more', async () => {
    for (const tag of ['later', 'drawn-share', 'drawn-save']) {
      for (const [ms, says] of [
        [60_000, tag],
        [60_001, `${tag} forbidden`],
      ] as const) {
        const drawn = later()
        const h = await out({ 'demo::draw': () => drawn.promise })
        await h.press(tag)
        await h.tick(ms)
        drawn.done(null)
        await h.settle()
        expect(log(h)).toBe(says)
      }
    }
  })

  it('needs no touch when the script has it already, and may be empty', async () => {
    const drawn = later()
    const h = await out({ 'demo::draw': () => drawn.promise })
    await h.press('drawn-bytes')
    await h.tick(100_000)
    drawn.done(null)
    await h.settle()
    for (const tag of ['share-empty', 'save-empty']) await h.press(tag)
    expect(log(h)).toBe('drawn-bytes, share-empty, save-empty')
    expect(h.shared).toEqual([{ text: '' }])
    expect(h.saved).toMatchObject([{ data: 'aGk=' }, { data: '' }])
  })

  it('uses no touch up, and finds it after another page and after a recording that began with it', async () => {
    const h = await out()
    await h.press('after-mic')
    expect(log(h)).toBe('after-mic')
    await h.press('elsewhere')
    await h.back()
    expect(log(h)).toBe('after-mic, elsewhere')
    expect(h.clipboardFiles).toHaveLength(2)
  })

  it('gives way to a newer copy, a file or words: the older one is cancelled and never lands', async () => {
    const slow = later()
    let calls = 0
    const h = await out({ 'demo::file': (p) => (calls++ === 0 ? slow.promise.then(() => serve(p)) : serve(p)) })
    await h.press('twice')
    expect(log(h)).toBe('first cancelled, twice')
    slow.done(null)
    await h.settle()
    expect(h.clipboardFiles.map((c) => c.as)).toEqual(['text'])

    const still = later()
    const again = await out({ 'demo::file': (p) => still.promise.then(() => serve(p)) })
    await again.press('image')
    await again.press('words')
    still.done(null)
    await again.settle()
    expect(log(again)).toBe('image cancelled, words')
    expect(again.clipboardFiles).toEqual([])
  })

  it('goes nowhere from a widget, whoever touched it', async () => {
    const h = await createTestHost({ bundle: await fixture('surface'), calls: { 'demo::file': serve } })
    await h.mountWidget('board')
    for (const tag of ['widget-copy', 'widget-share', 'widget-save']) await h.press(tag)
    expect(h.prop('widget-log', 'text')).toBe('widget copy forbidden, widget share forbidden, widget save forbidden')
  })

  it('needs somebody’s touch on a page, one or the other of text and file, and a kind', async () => {
    const h = await surface('raw', { calls: { 'demo::file': serve }, rawRequests: true })
    const file = { fn: 'demo::file', payload: { path: 'cart.png' } }
    const ask = async (method: string, args: Record<string, unknown>) => {
      await h.emitObserved('demo::on-raw', JSON.parse(JSON.stringify({ method: request(method).method, args })))
      return log(h).split(', ').at(-1)
    }
    expect(await ask('clipboardWrite', { file, as: 'image' })).toBe('forbidden')
    for (const name of ['share', 'saveFile']) {
      expect(await ask(name, { file, filename: 'a.png' })).toBe('forbidden')
      expect(await ask(name, { data: 'aGk=', mime: 'image/png', filename: 'a.png' })).toBe('ok')
      expect(await ask(name, { filename: 'a.png' })).toBe('invalid')
    }
    // A hold is one while it lasts.
    await h.hold('talk', 'start')
    expect(await ask('clipboardWrite', { file, as: 'image' })).toBe('ok')
    await h.hold('talk', 'release')
    expect(await ask('clipboardWrite', { file, as: 'image' })).toBe('forbidden')
    await h.press('touch')
    expect(await ask('clipboardWrite', {})).toBe('invalid')
    expect(await ask('clipboardWrite', { text: 'a', file, as: 'image' })).toBe('invalid')
    expect(await ask('clipboardWrite', { file })).toBe('invalid')
    expect(await ask('clipboardWrite', { file: { fn: 'kanban::file' }, as: 'image' })).toBe('forbidden')
    expect(await ask('share', { file, data: 'aGk=', filename: 'a.png' })).toBe('invalid')
    expect(await ask('share', { file })).toBe('invalid')
    expect(await ask('share', { file, filename: 'a.png' })).toBe('ok')
    expect(await ask('saveFile', { file, filename: 'a.png' })).toBe('ok')
    expect(await ask('saveFile', { file, data: 'aGk=', filename: 'a.png' })).toBe('invalid')
    expect(await ask('clipboardWrite', { file, as: 'image' })).toBe('ok')
  })

  it('is shared or saved under its name, with its own type when none is said', async () => {
    const h = await out()
    await h.press('share')
    await h.press('save')
    await h.press('bytes')
    const file = { fn: 'demo::file', payload: { path: 'cart.png' }, key: 'k1' }
    expect(h.shared).toEqual([
      { file, filename: 'cart.png', mime: 'image/png', size: 8 },
      { data: 'aGk=', mime: 'text/plain', filename: 'hi.txt' },
    ])
    expect(h.saved).toMatchObject([{ filename: 'cart.html', mime: 'text/html', size: HTML.length }])
    expect(log(h)).toBe('share, Downloads/iii/cart.html, save, bytes')
  })

  it('opens no share sheet over a page the person went to meanwhile', async () => {
    const slow = later()
    const h = await out({ 'demo::file': (p) => slow.promise.then(() => serve(p)) })
    await h.press('share-and-go')
    slow.done(null)
    await h.back()
    expect(log(h)).toBe('share-and-go cancelled')
    expect(h.shared).toEqual([])
  })

  it('is read by a test as what takes it does', async () => {
    const h = await out()
    const file = (path: string) => ({ fn: 'demo::file', payload: { path } })
    expect(await h.readFile(file('cart.png'), { as: 'picture' })).toMatchObject({ size: 8, mime: 'image/png' })
    expect(await h.readFile(file('cart.html'), { as: 'page' })).toMatchObject({ mime: 'text/html' })
    await expect(h.readFile(file('cart.html'), { as: 'picture' })).rejects.toThrow(/unsupported: picture does not/)
    await expect(h.readFile(file('huge.png'), { as: 'picture' })).rejects.toThrow(/too_big/)
  })
})
