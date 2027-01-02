/** Catalogue 6 (media, chat, microphone) in the SDK and the test host; its flows on the wire are in conformance, its shared rules in vectors.test.ts. */
import { Buffer } from 'node:buffer'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { ICONS, OP } from '../src/generated/catalog'
import { EVENTS } from '../src/generated/events'
import { regionAround } from '../src/region'
import { createTestHost, HostError, type TestHost, type TestHostOptions, VmFailure } from '../src/testing/index.mjs'
import { fixture, mounted, opsSince, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const media = (options: Partial<TestHostOptions> = {}) => mounted('media', options)
const step = (h: TestHost, name: string) => h.emitObserved('demo::on-step', name)
const log = (h: TestHost) => (h.prop('log', 'text') as string | undefined) ?? ''

describe('the icons', () => {
  it('has the ten names catalogue 6 added, and says which in the list’s doc', () => {
    const added = [
      'arrow-down-to-line',
      'audio-lines',
      'book-open',
      'chart-no-axes-column-increasing',
      'folder-x',
      'message-circle-question-mark',
      'message-square-plus',
      'mic',
      'pen-line',
      'wrench',
    ]
    expect(ICONS).toEqual(expect.arrayContaining(added))
    expect(catalog.icons.doc).toContain(`Catalogue 6 added ${added.slice(0, -1).join(', ')} and wrench.`)
    expect(ICONS.length).toBeGreaterThanOrEqual(298)
  })
})

describe('the version an app declares', () => {
  it('names what catalogue 6 added: types, props, a kind and the app functions', async () => {
    const h = await mounted('undeclared6')
    await h.press('chat')
    await h.press('mic')
    const warned = h.logs.filter((l) => l.level === 'warn').map((l) => l.message.split(' is catalogue 6')[0])
    expect(warned.sort()).toEqual(
      [
        'Page.shortcuts',
        'Video',
        'HtmlView',
        'Image.region',
        'Image.anchor',
        'Scroll.snap',
        'Text.size',
        'TextField.role',
        'Markdown.images',
        'ListRow.subtitleTone',
        'ListRow.titleLines',
        'CodeView.numbers',
        'Timestamp.size',
        'DataGrid.checked',
        'Diff kind="words"',
        'Chart.ahead',
        'Chart.zeros',
        'Meter.tones',
        'Timeline.nowLabel',
        'Waveform.source',
        'Button.onHold',
        'Button.keys',
        'iii.chat',
        'iii.mic',
      ]
        .map((name) => `native-ui: ${name}`)
        .sort(),
    )
  })

  it('keeps an app of catalogue 6 off a host of catalogue 5', async () => {
    const failure = createTestHost({ bundle: await fixture('media'), catalog: 5 })
    await expect(failure).rejects.toThrow(VmFailure)
    await expect(failure).rejects.toThrow(/needs catalog 6; this host renders 5/)
  })

  it('finds no app functions on a host of catalogue 5', async () => {
    const h = await mounted('undeclared6', { catalog: 5, strict: false })
    await h.press('chat')
    await h.press('mic')
    expect(h.chats).toEqual([])
    expect(h.recordings).toEqual([])
  })
})

describe('what the catalogue says', () => {
  it('names only rules of media that exist, and documents each new piece', () => {
    const text = JSON.stringify(catalog)
    for (const [, name] of text.matchAll(/media\.(\w+)/g)) expect(catalog.media, name).toHaveProperty(name)
    for (const type of catalog.types.filter((t: { tag: number }) => t.tag === 65 || t.tag === 66)) {
      expect(type.doc).toMatch(/^Catalogue 6/)
      for (const p of type.props) expect(p.doc, `${type.name}.${p.name}`).toBeTruthy()
    }
    for (const e of catalog.events) expect(e.tag, e.name).toBeLessThan(31)
  })
})

describe('a picture', () => {
  it('says where it was pressed, in fractions of the whole', async () => {
    const h = await media()
    await h.press('shot', 0.25, 0.75)
    await h.press('shot')
    expect(log(h)).toBe('at 0.25 0.75, at 0.5 0.5')
    await expect(h.press('shot', 120, 40)).rejects.toThrow(/not on the picture/)
    await expect(h.press('hold', 0.5, 0.5)).rejects.toThrow(/only an Image/)
  })

  it('has nothing to press, nor to move, before there is one', async () => {
    const h = await media()
    await expect(h.press('empty')).rejects.toThrow(/has no picture/)
    await expect(h.press('address')).rejects.toThrow(/has no picture/)
    await expect(h.region('empty', [0, 0, 1, 1])).rejects.toThrow(/has no picture/)
    await expect(h.itemPress('list', 'none')).rejects.toThrow(/has no picture/)
  })

  it('says where in a List too, after the item', async () => {
    const h = await media()
    await h.itemPress('list', 'p1')
    await h.itemEmit('list', 'p1', undefined, 'press', [0.1, 0.2])
    expect(log(h)).toBe('p1 at 0.5 0.5, p1 at 0.1 0.2')
  })

  it('moves only with zoom, to a part that can be in view', async () => {
    const h = await media()
    await h.region('shot', [0.25, 0, 0.5, 1])
    await h.region('screen', [0.5, 0.5, 0.125, 0.125])
    expect(log(h)).toBe('region 0.25 0 0.5 1, screen 0.5 0.125')
    await expect(h.region('still', [0, 0, 1, 1])).rejects.toThrow(/has no zoom/)
    await expect(h.region('shot', [0.5, 0, 0.75, 1])).rejects.toThrow(/not a part of the picture/)
    await expect(h.region('shot', [0, 0, 0.1, 0.1])).rejects.toThrow(/not a part of the picture/)
  })

  it('goes around a point without leaving the picture', () => {
    expect(regionAround(0.5, 0.5, 0.5)).toEqual([0.25, 0.25, 0.5, 0.5])
    expect(regionAround(0.98, 0.02, 0.4, 0.3)).toEqual([0.6, 0, 0.4, 0.3])
    expect(regionAround(0.5, 0.5, 3, 0)).toEqual([0, 0.495, 1, 0.01])
    expect(regionAround(Number.NaN, 0.5, Number.NaN)).toEqual([0, 0, 1, 1])
  })
})

describe('a place asked for again', () => {
  /** The values of `region` (or `at`) sent for `tag` since message `from`. */
  const asked = (h: TestHost, from: number, tag: string) => {
    const { id, type } = h.find(tag)
    const prop = { Image: 21, RemoteScreen: 25, Video: 22 }[type]
    return opsSince(h, from)
      .filter((op) => op[0] === 2 && op[1] === id && op[2] === prop)
      .map((op) => op[3])
  }
  const NEAR = [0.25, 0.25, 0.25, 0.25]
  const places = async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mount('places')
    const ask = async (step: string | number, tag: string) => {
      const from = h.messages.length
      await h.emitObserved('demo::on-place', step)
      return asked(h, from, tag)
    }
    return { h, ask }
  }

  it.each(['held', 'screen'])('goes back to the same region once the person left it (%s)', async (tag) => {
    const { h, ask } = await places()
    expect(await ask('near', tag)).toEqual([NEAR])
    expect(await ask('near', tag)).toEqual([])
    await h.region(tag, [0.5, 0.5, 0.25, 0.25])
    expect(await ask('near', tag)).toEqual([NEAR])
    // The picture is there again: once is enough.
    expect(await ask('near', tag)).toEqual([])
    expect(await ask('whole', tag)).toEqual([null])
    await h.region(tag, [0.5, 0.5, 0.25, 0.25])
    expect(await ask('whole', tag)).toEqual([null])
  })

  it('goes back to the same moment', async () => {
    const { h, ask } = await places()
    expect(await ask(3, 'clip')).toEqual([3])
    expect(await ask(3, 'clip')).toEqual([])
    await h.time('clip', 5)
    expect(await ask(3, 'clip')).toEqual([3])
  })

  it('needs the event: nothing else says that the person left', async () => {
    const { ask } = await places()
    expect(await ask('near', 'unheard')).toEqual([NEAR])
    expect(await ask('near', 'unheard')).toEqual([])
  })

  it('can answer the event itself', async () => {
    const { h } = await places()
    for (let i = 0; i < 2; i++) {
      const from = h.messages.length
      await h.region('back', [0.5, 0.5, 0.25, 0.25])
      expect(asked(h, from, 'back')).toEqual([NEAR])
    }
  })

  it.each([
    ['made in the JSX', 'literal'],
    ['read out of data that a poll replaces', 'picked'],
    ['made in a memo', 'made'],
  ])('is not a region %s: it does not pull the picture back while the person moves it', async (_, tag) => {
    const { h, ask } = await places()
    const from = h.messages.length
    // Each event replaces the data the region comes from, and so does the poll between two of them.
    for (const x of [0.1, 0.2, 0.3]) {
      await h.region(tag, [x, 0.5, 0.25, 0.25])
      await h.emitObserved('demo::on-place', 'poll')
    }
    expect(asked(h, from, tag)).toEqual([])
    // Another place is one to go to.
    if (tag !== 'picked') expect(await ask('move', tag)).toEqual([[0.125, 0.375, 0.25, 0.25]])
  })

  it('is not a moment of data that a poll replaces: the recording plays on', async () => {
    const { h } = await places()
    const from = h.messages.length
    for (const seconds of [3.25, 3.5, 3.75]) {
      await h.time('polled', seconds)
      await h.emitObserved('demo::on-place', 'poll')
    }
    expect(asked(h, from, 'polled')).toEqual([])
  })
})

describe('pictures side by side, in a text, and a page', () => {
  it('stop at a child, only with snap', async () => {
    const h = await media()
    await h.select('pictures', 1)
    expect(log(h)).toBe('picture 1')
    await expect(h.select('pictures', 2)).rejects.toThrow(/is not a child/)
    await expect(h.select('plain', 0)).rejects.toThrow(/there is no snap/)
  })

  it('open by the address in the text', async () => {
    const h = await media()
    await h.open('text', 'a.png')
    expect(log(h)).toBe('open a.png')
    await expect(h.open('text', 'b.png')).rejects.toThrow(/has no "b.png"/)
    await expect(h.open('text', 'c.png')).rejects.toThrow(/has no picture "c.png"/)
  })

  it('give the links of a page, not the ones that stay in it', async () => {
    const h = await media()
    await h.link('report', 'https://acme.test/orders?day=1&all=1')
    await h.link('report-file', 'https://acme.test/any')
    expect(log(h)).toBe('https://acme.test/orders?day=1&all=1, https://acme.test/any')
    await expect(h.link('report', 'https://acme.test/none')).rejects.toThrow(/has no "https:\/\/acme.test\/none"/)
    await expect(h.link('report', '#total')).rejects.toThrow(/stays in the page/)
    await expect(h.link('report', 'javascript:void 0')).rejects.toThrow(/stays in the page/)
    await expect(h.link('no-page', 'https://acme.test/any')).rejects.toThrow(/shows no page/)
  })

  it('and a video says where it is', async () => {
    const h = await media()
    await h.time('video', 1.5)
    await h.time('video', 3, false)
    expect(log(h)).toBe('1.5 true, 3 false')
    await expect(h.time('video', -1)).rejects.toThrow(/not a moment/)
    await expect(h.time('no-video', 1)).rejects.toThrow(/plays nothing/)
  })
})

describe('in a widget', () => {
  it('nothing is moved, played, followed or stopped at', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mountWidget('talk')
    await expect(h.region('widget-shot', [0, 0, 1, 1])).rejects.toThrow(/has no zoom/)
    await expect(h.time('widget-video', 1)).rejects.toThrow(/plays nothing/)
    await expect(h.link('widget-page', 'https://acme.test/orders?day=1&all=1')).rejects.toThrow(/shows no page/)
    await expect(h.select('widget-scroll', 0)).rejects.toThrow(/no snap in a widget/)
  })
})

describe('a chart with what is ahead, and a waveform of the microphone', () => {
  it('goes on counting after the last point', async () => {
    const h = await media()
    await h.select('chart', 2)
    expect(log(h)).toBe('bar 2')
    await expect(h.select('chart', 3)).rejects.toThrow(/is not a point/)
    await expect(h.select('mic-wave', 0.5)).rejects.toThrow(/source is mic/)
  })
})

describe('a button held', () => {
  it('starts, goes out and back, and is let go', async () => {
    const h = await media()
    await h.hold('hold', ['start', 'out', 'back', 'release'])
    await h.hold('hold', 'start')
    await h.hold('hold', ['out', 'cancel'])
    await h.press('hold')
    expect(log(h)).toBe('start, out, back, release, start, out, cancel, press')
  })

  it('takes only what a finger can do', async () => {
    const h = await media()
    await expect(h.hold('hold', 'release')).rejects.toThrow(/release can't come before start/)
    await expect(h.hold('hold', ['start', 'back'])).rejects.toThrow(/back can't come after start/)
    await expect(h.hold('hold', ['out', 'release'])).rejects.toThrow(/release can't come after out/)
    await expect(h.hold('off', 'start')).rejects.toThrow(/is not enabled/)
    await expect(h.hold('talk', 'start')).rejects.toThrow(/another button is held/)
    await expect(h.press('hold')).rejects.toThrow(/is held/)
    await h.hold('hold', 'cancel')
    await expect(h.hold('talk', 'start')).rejects.toThrow(/not subscribed to hold/)
  })

  it('is off with enabled, for every touch, and says so for a press that was on its way with emit', async () => {
    const h = await media()
    await expect(h.press('off')).rejects.toThrow(/is not enabled/)
    await expect(h.longPress('off')).rejects.toThrow(/is not enabled/)
    await expect(h.toggle('off-switch')).rejects.toThrow(/is not enabled/)
    await expect(h.type('off-field', 'a')).rejects.toThrow(/is not enabled/)
    await expect(h.submit('off-field')).rejects.toThrow(/is not enabled/)
    await h.emit('off', 'press')
    expect(log(h)).toBe('off press')
  })

  it('is cancelled when the app leaves the screen', async () => {
    const h = await media()
    await h.hold('hold', 'start')
    await h.env({ visible: false })
    expect(log(h)).toBe('start, cancel')
    await expect(h.hold('hold', 'release')).rejects.toThrow(/can't come before start/)
  })

  const holds = async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mount('holds')
    return { h, step: (name: string) => h.emitObserved('demo::on-hold', name), said: () => h.prop('holds', 'text') }
  }

  it('has an end when the button goes, once', async () => {
    const { h, step, said } = await holds()
    await h.hold('goes', ['start', 'out'])
    await step('go')
    expect(said()).toBe('goes start, goes out, goes cancel')
    await step('go')
    expect(said()).toBe('goes start, goes out, goes cancel')
    // No button is held any more.
    await h.hold('stops', ['start', 'release'])
  })

  it('has an end when nobody listens any more, and what the touch does then is nothing', async () => {
    const { h, step, said } = await holds()
    await h.hold('stops', 'start')
    await step('deaf')
    expect(said()).toBe('stops start, stops cancel')
    await step('listen')
    await h.emit('stops', 'hold', ['release'])
    expect(said()).toBe('stops start, stops cancel')
    await h.hold('stops', ['start', 'release'])
    expect(said()).toBe('stops start, stops cancel, stops start, stops release')
  })

  it('has an end when its row leaves the List, and only then', async () => {
    const { h, step, said } = await holds()
    await h.itemEmit('rows', 'b', undefined, 'hold', ['start'])
    await step('only-b')
    expect(said()).toBe('b start')
    await h.itemEmit('rows', 'b', undefined, 'hold', ['release'])
    const again = await holds()
    await again.h.itemEmit('rows', 'a', undefined, 'hold', ['start'])
    await again.step('only-b')
    expect(again.said()).toBe('a start, a cancel')
  })

  it('has an end when it hides, or what holds it does, and what the touch does then is nothing', async () => {
    const { h, step, said } = await holds()
    await h.hold('hides', 'start')
    await step('hide')
    expect(said()).toBe('hides start, hides cancel')
    await step('show')
    await h.emit('hides', 'hold', ['cancel'])
    expect(said()).toBe('hides start, hides cancel')
    // Nothing is held any more.
    await h.press('hides')
    await h.hold('stops', ['start', 'release'])
    const row = await holds()
    await row.h.itemEmit('kinds', 'x', 'first', 'hold', ['start'])
    await row.step('x-text')
    expect(row.said()).toBe('x0 first start')
    await row.step('x-hide')
    expect(row.said()).toBe('x0 first start, x0 first cancel')
  })

  it('is not there to press or hold while it is hidden, by itself or by what holds it', async () => {
    const { h, step, said } = await holds()
    await step('hide')
    await expect(h.press('hides')).rejects.toThrow(/Button \d+ is hidden/)
    await expect(h.hold('hides', 'start')).rejects.toThrow(/Button \d+ is hidden/)
    await step('x-hide')
    await expect(h.itemEmit('kinds', 'x', 'first', 'hold', ['start'])).rejects.toThrow(/Button \d+ is hidden/)
    await step('show')
    await h.press('hides')
    expect(said()).toBe('hides')
  })

  it('has an end when its row goes to another template, with the row as it is now', async () => {
    const { h, step, said } = await holds()
    await h.itemEmit('kinds', 'x', 'first', 'hold', ['start'])
    await step('x-kind')
    expect(said()).toBe('x0 first start, x1 first cancel')
    await h.itemEmit('kinds', 'x', 'second', 'hold', ['start'])
    await h.itemEmit('kinds', 'x', 'second', 'hold', ['release'])
    expect(said()).toBe('x0 first start, x1 first cancel, x1 second start, x1 second release')
  })

  it('has its own end in each row: two fingers on two rows of one List', async () => {
    const { h, step, said } = await holds()
    const list = h.find('kinds').id
    const [button] = h.findAll('first', { templates: true })
    const touch = (key: string, phase: string) => {
      ;(h as unknown as { _enqueue(entry: unknown[]): void })._enqueue([3, list, key, button.id, EVENTS.hold, [phase]])
      return h.settle()
    }
    await touch('x', 'start')
    await touch('y', 'start')
    await touch('x', 'release')
    await touch('y', 'out')
    await touch('y', 'cancel')
    await touch('y', 'cancel')
    expect(said()).toBe('x0 first start, y0 first start, x0 first release, y0 first out, y0 first cancel')
    await touch('x', 'start')
    await touch('y', 'start')
    await step('x-hide')
    await touch('y', 'release')
    expect(said()).toMatch(/x0 first start, y0 first start, x0 first cancel, y0 first release$/)
  })

  it('is told of its end after the batch that took the button, so that what the handler does goes in the next one', async () => {
    const { h, step, said } = await holds()
    await h.hold('goes', 'start')
    const from = h.messages.length
    await step('go')
    const codes = h.messages.slice(from).map((m) => (JSON.parse(m) as unknown[][]).map((o) => o[0]))
    expect(codes).toHaveLength(2)
    expect(codes[0]).toContain(OP.destroy)
    // The handler's own words, and the node it took away.
    expect(codes[1]).toEqual(expect.arrayContaining([OP.set, OP.destroy]))
    expect(said()).toBe('goes start, goes cancel')
    expect(h.findAll('extra')).toEqual([])
  })

  it('has an end when its page leaves', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mount('holds')
    const top = await h.mount('root')
    await h.hold('hold', 'start')
    await h.unmount(top)
    expect(h.prop('holds', 'text')).toBe('start, cancel')
  })
})

describe("in a List's row", () => {
  const rows = async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mount('holds')
    return { h, said: () => h.prop('holds', 'text') }
  }

  it('a button is held as a finger can, and not when it is off', async () => {
    const { h, said } = await rows()
    const hold = (key: string, phase: string) => h.itemEmit('kinds', key, 'first', 'hold', [phase])
    await expect(hold('x', 'bogus')).rejects.toThrow(/bogus can't come before start/)
    await expect(hold('x', 'release')).rejects.toThrow(/release can't come before start/)
    await expect(hold('off', 'start')).rejects.toThrow(/is not enabled/)
    await hold('x', 'start')
    await expect(hold('x', 'back')).rejects.toThrow(/back can't come after start/)
    await expect(hold('y', 'start')).rejects.toThrow(/another button is held/)
    await expect(h.hold('stops', 'start')).rejects.toThrow(/another button is held/)
    await h.env({ visible: false })
    await expect(hold('x', 'release')).rejects.toThrow(/release can't come before start/)
    expect(said()).toBe('x0 first start, x0 first cancel')
  })

  it('a text gives the links it has', async () => {
    const { h, said } = await rows()
    await h.itemEmit('kinds', 'x', 'words', 'link', ['https://a.test'])
    await expect(h.itemEmit('kinds', 'x', 'words', 'link', ['https://b.test'])).rejects.toThrow(/has no "https:/)
    expect(said()).toBe('x https://a.test')
  })

  it('nothing is moved, played or followed', async () => {
    const { h } = await rows()
    await expect(h.itemEmit('kinds', 'x', 'picture', 'region', [0, 0, 1, 1])).rejects.toThrow(/has no zoom/)
    await expect(h.itemEmit('kinds', 'x', 'film', 'time', [1, true])).rejects.toThrow(/plays nothing/)
    await expect(h.itemEmit('kinds', 'x', 'sheet', 'link', ['https://acme.test/orders?day=1&all=1'])).rejects.toThrow(
      /shows no page/,
    )
  })
})

describe("a page's shortcuts", () => {
  it('go to the page that has the keys, a detail before its list', async () => {
    const h = await media({ env: { windowClass: 'wide' } })
    await h.shortcut('j')
    await step(h, 'detail')
    await h.shortcut('j')
    await h.shortcut('mod+enter')
    expect(log(h)).toBe('list next, detail down, list send')
    await expect(h.shortcut('k')).rejects.toThrow(/no Page on screen has "k"/)
    await expect(h.shortcut('ctrl+j')).rejects.toThrow(/is not a key/)
  })

  it('go only to what is on screen: in a compact window the detail covers its list', async () => {
    const h = await media()
    await step(h, 'detail')
    await h.shortcut('j')
    await expect(h.shortcut('mod+enter')).rejects.toThrow(/no Page on screen/)
    expect(log(h)).toBe('detail down')
  })

  it('stop under a Sheet and under a dialog', async () => {
    const h = await media({ ui: { confirm: () => new Promise(() => {}) } })
    await step(h, 'sheet')
    await expect(h.shortcut('j')).rejects.toThrow(/a Sheet is over the page/)
    const other = await media({ ui: { confirm: () => new Promise(() => {}) } })
    await other.press('menu')
    await expect(other.shortcut('j')).rejects.toThrow(/a dialog is over the page/)
  })

  it('are none of a Page in the list of a ListDetail: only its body is drawn', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mount('wrong')
    await expect(h.shortcut('k')).rejects.toThrow(/only its body is drawn/)
    await expect(h.shortcut('j')).rejects.toThrow(/no Page on screen/)
  })
})

describe('the boxes of a DataGrid', () => {
  it('say every key marked, in the order of the rows, then the hidden ones', async () => {
    const h = await media()
    await h.check('orders', 'd')
    expect(h.prop('orders', 'checked')).toEqual(['b', 'd', 'hidden'])
    await h.check('orders', 'a')
    await h.check('orders', 'b')
    expect(h.prop('orders', 'checked')).toEqual(['a', 'd', 'hidden'])
    await step(h, 'only-c')
    await h.check('orders', 'c')
    expect(h.prop('orders', 'checked')).toEqual(['c', 'a', 'd', 'hidden'])
  })

  it('mark a stretch with a shift click, and all of them from the header', async () => {
    const h = await media({ env: { windowClass: 'wide' } })
    await h.check('orders', 'd')
    await h.check('orders', 'a', { shift: true })
    expect(h.prop('orders', 'checked')).toEqual(['a', 'b', 'c', 'd', 'hidden'])
    await h.checkAll('orders')
    expect(h.prop('orders', 'checked')).toEqual(['hidden'])
    await h.checkAll('orders')
    expect(h.prop('orders', 'checked')).toEqual(['a', 'b', 'c', 'd', 'hidden'])
    await h.env({ windowClass: 'compact' })
    await expect(h.checkAll('orders')).rejects.toThrow(/no header in a compact window/)
  })

  it('send nothing back when the app keeps them, and go back to checked when it does not', async () => {
    const h = await media()
    const from = h.messages.length
    await h.check('orders', 'c')
    expect(opsSince(h, from)).toEqual([[2, h.find('orders').id, 19, ['b', 'c', 'hidden']]])
    await h.check('stubborn', 'c')
    expect(log(h)).toBe('checked a,b,c')
    expect(h.prop('stubborn', 'checked')).toEqual(['a', 'b'])
  })
})

describe('the tones of a DataGrid', () => {
  const splices = (h: TestHost, from: number) =>
    opsSince(h, from)
      .filter((o) => o[0] === OP.listSplice)
      .map((o) => o.slice(2))

  it('go beside the cells, only in a row that has one, and the columns without the function', async () => {
    const h = await mounted('tones')
    expect(h.items('grid')).toEqual([
      { key: 'a', cells: ['Mira', 1] },
      { key: 'b', cells: ['Leo', 5], tones: [null, 'danger'] },
      { key: 'c', cells: ['Ana', 3] },
    ])
    expect(h.prop('grid', 'columns')).toEqual([
      { id: 'to', title: 'to' },
      { id: 'tries', title: 'tries' },
    ])
  })

  it('come and go with the row', async () => {
    const h = await mounted('tones')
    const from = h.messages.length
    await step(h, 'try')
    await step(h, 'fixed')
    expect(splices(h, from)).toEqual([
      [2, 1, [{ key: 'c', cells: ['Ana', 6], tones: [null, 'danger'] }]],
      [1, 1, [{ key: 'b', cells: ['Leo', 0] }]],
    ])
  })

  it('are asked again of every row by a new array of columns, and only the rows that changed go out', async () => {
    const h = await mounted('tones')
    const from = h.messages.length
    await step(h, 'limit')
    expect(splices(h, from)).toEqual([[2, 1, [{ key: 'c', cells: ['Ana', 3], tones: [null, 'danger'] }]]])
    await step(h, 'plain')
    expect(h.items('grid')).toEqual([
      { key: 'a', cells: ['Mira', 1] },
      { key: 'b', cells: ['Leo', 5] },
      { key: 'c', cells: ['Ana', 3] },
    ])
  })
})

describe('the columns of a DataGrid, given again', () => {
  const asked = async (options = {}) => {
    const h = await createTestHost({ bundle: await fixture('tones'), ...options })
    await h.mount('asked')
    return { h, tones: () => h.items('grid').map((r) => (r as { tones?: unknown[] }).tones?.[0] ?? null) }
  }

  it('with the same functions ask no row', async () => {
    const { h } = await asked()
    const times = async () => {
      await step(h, 'count')
      return Number(h.prop('asked', 'text'))
    }
    expect(await times()).toBe(3)
    await step(h, 'warm')
    expect(await times()).toBe(6)
    await step(h, 'titled')
    await step(h, 'warm')
    expect(await times()).toBe(6)
    expect(h.prop('grid', 'columns')).toEqual([{ id: 'tries', title: 'Tries' }])
    await step(h, 'other')
    expect(h.items('grid').map((r) => (r as unknown as { cells: unknown[] }).cells[0])).toEqual([10, 20, 30])
  })

  it('leave a cell empty where a function throws, and say so once: the other rows still change', async () => {
    const { h, tones } = await asked({ strict: false })
    await step(h, 'broken')
    expect(h.errors.map((e) => e.message)).toEqual(['no tone for c'])
    expect(tones()).toEqual(['warning', 'warning', null])
    await step(h, 'warm')
    expect(tones()).toEqual(['warning', 'warning', 'warning'])
  })

  it('and a row that comes, or takes the place of another, goes out all the same', async () => {
    const { h } = await asked({ strict: false })
    const cells = () => h.items('grid').map((r) => (r as unknown as { cells: unknown[] }).cells[0])
    await step(h, 'late')
    expect(h.keys('grid')).toEqual(['bad', 'a', 'b', 'c'])
    expect(cells()).toEqual([null, 1, 2, 3])
    await step(h, 'worse')
    expect(cells()).toEqual([null, null, 2, 3])
    expect(h.errors.map((e) => e.message)).toEqual(['no tries for bad', 'no tries for a'])
    await step(h, 'touch')
    expect(cells().slice(2)).toEqual([2, 3])
    expect(cells()[1]).toBeGreaterThan(1)
  })
})

describe('the tones of a Meter', () => {
  it('may be null, which goes as no name: its hue', async () => {
    const h = await mounted('tones')
    expect(h.prop('meter', 'tones')).toEqual(['', 'danger'])
  })
})

describe('iii.chat', () => {
  it('starts and opens a conversation, and says when there is none', async () => {
    const h = await media({ ui: { chat: (args) => 'text' in args } })
    await h.press('chat')
    await h.press('chat-open')
    await h.press('chat-empty')
    await h.press('chat-keys')
    expect(h.chats).toEqual([{ text: 'Look at #482' }, { session: 's7' }])
    expect(log(h)).toBe('chat true, open false, chat invalid, keys invalid')
  })
})

describe('iii.nav.push from a widget', () => {
  it('opens the app at its root, with the page on top', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mountWidget('talk')
    await h.press('widget-open')
    expect(h.deck.map((c) => [c.name, c.params])).toEqual([
      ['root', {}],
      ['order', { id: 'a' }],
    ])
    expect(h.find('order').props?.text).toBe('an order')
  })

  it('goes, as the Chat does, only within 5 s of a touch of the widget', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    const widget = await h.mountWidget('talk')
    const says = () => h.prop('widget-log', 'text')
    await h.emitObserved('demo::on-widget', null)
    expect(says()).toBe('start forbidden, open forbidden, push forbidden')
    expect(h.deck).toEqual([])
    expect(h.chats).toEqual([])
    await h.press('widget-nothing')
    await h.tick(5001)
    await h.emitObserved('demo::on-widget', null)
    expect(h.chats).toEqual([])
    await h.press('widget-nothing')
    await h.tick(5000)
    await h.emitObserved('demo::on-widget', null)
    expect(h.chats).toHaveLength(2)
    expect(h.deck).toHaveLength(2)
    await h.unmountWidget(widget)
  })

  it('takes no touch of a page that has left for one of the widget', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mountWidget('talk')
    const page = await h.mount('root')
    await h.press('hold')
    await h.unmount(page)
    await h.emitObserved('demo::on-widget', null)
    expect(h.chats).toEqual([])
    expect(h.deck).toEqual([])
  })
})

describe('iii.mic', () => {
  /** A worker that keeps the sound it gets. */
  const worker = () => {
    const got: { id: string; sound: { seq: number; pcm16: string }; end: boolean[]; n: number }[] = []
    return { got, calls: { 'demo::sound': (args: unknown) => void got.push(args as (typeof got)[number]) } }
  }
  const samples = (pcm: string) => {
    const bytes = Buffer.from(pcm, 'base64')
    return new Int16Array(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength))
  }

  it('sends the sound in chunks, in order, and the last one says so', async () => {
    const { got, calls } = worker()
    const h = await media({ calls })
    await h.press('talk')
    await h.speak(Int16Array.from({ length: 16 * 500 }, (_, i) => i))
    await h.press('stop')
    expect(got.map((g) => [g.id, g.sound.seq, samples(g.sound.pcm16).length / 16, g.end[0], g.n])).toEqual([
      ['d1', 0, 200, false, 1],
      ['d1', 1, 200, false, 1],
      ['d1', 2, 100, true, 1],
    ])
    expect(got.flatMap((g) => [...samples(g.sound.pcm16)])).toEqual(Array.from({ length: 8000 }, (_, i) => i))
    expect(log(h)).toBe('rate 16000, stopped 0.5, stopped')
    expect(h.recordings[0].ended).toEqual({ reason: 'stopped', seconds: 0.5 })
  })

  it('sends an empty last one when there is no sound left', async () => {
    const { got, calls } = worker()
    const h = await media({ calls })
    await h.press('talk')
    await h.tick(400)
    await h.press('stop')
    expect(got.map((g) => [g.sound.pcm16.length > 0, g.end[0]])).toEqual([
      [true, false],
      [true, false],
      [false, true],
    ])
  })

  it('keeps the sound until the app says where it goes, also after the end', async () => {
    const h = await media({ calls: worker().calls })
    await h.press('talk-later')
    await h.speak(3000)
    await h.press('stop')
    expect(log(h)).toBe('rate 16000')
    await h.tick(9000)
    await step(h, 'send')
    expect(h.recordings[0].chunks.map((c) => [c.ms, c.last, c.args])).toEqual([
      [2000, false, { id: 'late', part: 0 }],
      [1000, true, { id: 'late', part: 1 }],
    ])
    expect(log(h)).toBe('rate 16000, stopped 3, stopped')
  })

  it('drops it 10 s after the end, and refuses a late sendTo', async () => {
    const h = await media({ calls: worker().calls })
    await h.press('talk-later')
    await h.speak(500)
    await h.press('stop')
    await h.tick(10_000)
    expect(log(h)).toBe('rate 16000, stopped 0.5, stopped')
    await step(h, 'send')
    expect(log(h)).toMatch(/, sendTo invalid$/)
    expect(h.recordings[0].chunks).toEqual([])
  })

  it('fails when nobody says where it goes', async () => {
    const h = await media()
    await h.press('talk-later')
    await h.tick(11_000)
    expect(h.recordings[0].ended).toMatchObject({ reason: 'failed', message: expect.stringMatching(/10 s of sound/) })
  })

  it('joins what waits for a slow worker, 2 s a call at most', async () => {
    let answer = () => {}
    const h = await media({
      calls: { 'demo::sound': () => new Promise<void>((resolve) => (answer = resolve)) },
    })
    await h.press('talk')
    await h.speak(3200)
    expect(h.recordings[0].chunks.map((c) => c.ms)).toEqual([200])
    answer()
    await h.settle()
    answer()
    await h.settle()
    expect(h.recordings[0].chunks.map((c) => c.ms)).toEqual([200, 2000, 1000])
  })

  it('calls once more after a failure, and ends at the second', async () => {
    let calls = 0
    const h = await media({
      calls: {
        'demo::sound': () => {
          calls++
          if (calls !== 1 && calls < 4) return null
          throw new HostError('not_connected', 'the worker went away')
        },
      },
    })
    await h.press('talk')
    await h.tick(400)
    expect(h.recordings[0].ended).toBeNull()
    await h.tick(200)
    expect(calls).toBe(5)
    expect(log(h)).toBe('rate 16000, failed 0.6 (demo::sound failed twice: the worker went away)')
  })

  it('ends by itself at the limit, with the numbers in range', async () => {
    const h = await media({ calls: worker().calls })
    await h.press('talk-short')
    expect(h.recordings[0]).toMatchObject({ seconds: 1, chunkMs: 2000 })
    await h.speak(5000)
    expect(log(h)).toBe('rate 16000, limit 1')
  })

  it('ends when the person leaves, when a call comes and by the Stop of the app', async () => {
    const h = await media({ calls: worker().calls })
    await h.press('talk')
    await h.tick(200)
    await h.env({ visible: false })
    await h.env({ visible: true })
    await h.press('talk')
    await h.endRecording('interrupted')
    await h.press('talk')
    await h.endRecording()
    expect(log(h)).toBe('rate 16000, left 0.2, rate 16000, interrupted 0, rate 16000, stopped 0')
    await h.press('talk')
    const root = h.deck[0].inst
    await h.unmount(root)
    await h.tick(999)
    expect(h.recordings[3].ended).toBeNull()
    await h.tick(1)
    expect(h.recordings[3].ended).toMatchObject({ reason: 'left', seconds: 1 })
    await expect(h.endRecording()).rejects.toThrow(/no recording runs/)
    await expect(h.speak(100)).rejects.toThrow(/no recording runs/)
  })

  it('starts only within 5 s of a touch, once at a time, for a function of the app', async () => {
    const h = await media({ calls: worker().calls })
    await step(h, 'start-alone')
    await h.press('hold')
    await h.tick(5001)
    await step(h, 'start-alone')
    await h.press('talk-out')
    await h.press('talk')
    await h.press('talk')
    expect(log(h)).toBe('mic forbidden, press, mic forbidden, mic forbidden, rate 16000, mic busy')
  })

  it('starts from a widget, and not from an app nobody sees', async () => {
    const h = await createTestHost({ bundle: await fixture('media') })
    await h.mountWidget('talk')
    await h.press('widget-talk')
    expect(h.recordings).toHaveLength(1)
    await h.endRecording()
    await h.env({ visible: false })
    await h.press('widget-talk')
    expect(h.recordings).toHaveLength(1)
  })

  it('says no when the person does, or when there is no microphone', async () => {
    const refused = await media({ ui: { mic: () => false } })
    await refused.press('talk')
    expect(log(refused)).toBe('mic denied')
    const none = await media({
      ui: {
        mic: () => {
          throw new HostError('unsupported', 'no microphone')
        },
      },
    })
    await none.press('talk')
    expect(log(none)).toBe('mic unsupported')
    // Asking again is no longer busy.
    await none.press('talk')
    expect(log(none)).toBe('mic unsupported, mic unsupported')
  })

  it('asks the person again after a no, and never after a yes', async () => {
    let asked = 0
    const h = await media({ calls: worker().calls, ui: { mic: () => ++asked === 2 } })
    for (let i = 0; i < 4; i++) {
      await h.press('talk')
      if (i > 0) await h.press('stop')
    }
    expect(asked).toBe(2)
    expect(log(h)).toMatch(/^mic denied, rate 16000/)
    expect(h.recordings).toHaveLength(3)
  })

  it('ends a hold with its question, before the answer, and only then', async () => {
    let answer = (_yes: boolean) => {}
    const h = await media({
      calls: worker().calls,
      ui: {
        mic: () =>
          new Promise<boolean>((done) => {
            answer = done
          }),
      },
    })
    await h.hold('hold', 'start')
    await h.press('talk')
    expect(log(h)).toBe('start, cancel')
    answer(true)
    await h.settle()
    expect(log(h)).toBe('start, cancel, rate 16000')
    await h.press('stop')
    await h.hold('hold', 'start')
    await h.press('talk')
    await h.hold('hold', 'release')
    expect(log(h)).toMatch(/start, rate 16000, release$/)
  })

  it('asks nothing without a microphone, or when the yes was given before', async () => {
    const none = await media({
      ui: {
        mic: () => {
          throw new HostError('unsupported', 'no microphone')
        },
      },
    })
    await none.hold('hold', 'start')
    await none.press('talk')
    await none.hold('hold', 'release')
    expect(log(none)).toBe('start, mic unsupported, release')
    const h = await media({ calls: worker().calls, micAllowed: true, ui: { mic: () => false } })
    await h.hold('hold', 'start')
    await h.press('talk')
    await h.hold('hold', 'release')
    expect(log(h)).toBe('start, rate 16000, release')
  })
})

describe('readFile', () => {
  const bytes = Uint8Array.from({ length: 1000 }, (_, i) => (i * 7) % 251)
  type Asked = { offset: number; length: number; path?: string }
  const serve =
    (mime = 'image/png', part = Number.POSITIVE_INFINITY) =>
    (p: unknown) => {
      const { offset, length } = p as Asked
      const end = offset + Math.min(length, part)
      return { data: Buffer.from(bytes.subarray(offset, end)).toString('base64'), size: bytes.length, mime }
    }
  const reading = async (file: (p: unknown) => unknown) => media({ calls: { 'demo::file': file } })

  it('reads the whole file in parts, in any order, with the payload', async () => {
    const asked: Asked[] = []
    const h = await reading((p) => {
      asked.push(p as Asked)
      return serve('image/png', 300)(p)
    })
    const read = await h.readFile('shot', { chunkBytes: 400 })
    expect(read).toMatchObject({ size: 1000, mime: 'image/png' })
    expect(read.bytes).toEqual(bytes)
    expect(read.calls).toBe(asked.length)
    expect(asked[0]).toEqual({ path: 'cart.png', offset: 0, length: 400 })
    expect(asked[1].offset).toBe(700)
  })

  it('takes a HostFile, and the default size of a part', async () => {
    const h = await reading(serve('text/plain'))
    const { bytes: read, calls } = await h.readFile({ fn: 'demo::file' })
    expect(read).toEqual(bytes)
    expect(calls).toBe(2)
  })

  it.each<[string, RegExp, (p: Asked) => unknown]>([
    ['another shape', /answered null, not \{data, size, mime\}/, () => null],
    ['data that is not base64', /not base64/, () => ({ data: 'a-_b', size: 3, mime: 'image/png' })],
    ['base64 without its padding', /not base64/, () => ({ data: 'YQ', size: 1, mime: 'image/png' })],
    ['no size', /size is undefined/, () => ({ data: '', mime: 'image/png' })],
    ['no mime', /mime is "png"/, () => ({ data: '', size: 0, mime: 'png' })],
    ['nothing before the end', /no bytes, before the end/, () => ({ data: '', size: 5, mime: 'image/png' })],
    ['more than asked', /more than asked/, () => ({ ...(serve()({ offset: 0, length: 1000 }) as object) })],
    ['past the end', /past the end/, () => ({ data: 'YWJj', size: 2, mime: 'image/png' })],
    ['another size', /size is 1700, and was 1000/, (p) => ({ ...serve()(p), size: p.offset ? 1700 : 1000 })],
    ['a type an Image does not draw', /unsupported: Image does not show image\/svg/, serve('image/svg+xml')],
    ['too much for an Image', /too_big/, () => ({ data: 'YQ==', size: 9_000_000, mime: 'image/png' })],
    [
      'other bytes the second time',
      /other bytes at offset/,
      (p) => (p.length <= 7 ? { ...serve()(p), data: Buffer.alloc(p.length).toString('base64') } : serve()(p)),
    ],
  ])('throws at %s', async (_, message, answer) => {
    const h = await reading((p) => answer(p as Asked))
    await expect(h.readFile('shot', { chunkBytes: 400 })).rejects.toThrow(message)
  })

  it('reads no page past limits.maxHtmlChars, counted once decoded', async () => {
    const page = (text: string) => (p: unknown) => {
      const whole = Buffer.from(text)
      const { offset, length } = p as Asked
      const data = whole.subarray(offset, offset + length).toString('base64')
      return { data, size: whole.length, mime: 'text/html; charset=utf-8' }
    }
    const read = async (text: string) => (await media({ calls: { 'demo::page': page(text) } })).readFile('report-file')
    const most = catalog.limits.maxHtmlChars
    expect((await read('é'.repeat(most))).size).toBe(2 * most)
    await expect(read('a'.repeat(most + 1))).rejects.toThrow(/too_big: 2000001 characters/)
    await expect(read('€'.repeat(most + 1))).rejects.toThrow(/too_big: 6000003 bytes/)
  })

  it('takes a payload that is an object and a key that is a string', async () => {
    const h = await reading(serve())
    await expect(h.readFile({ fn: 'demo::file', payload: [1] as never })).rejects.toThrow(/payload .* not an object/)
    await expect(h.readFile({ fn: 'demo::file', key: 7 as never })).rejects.toThrow(/key .* not a string/)
  })

  it('throws what the function throws, and at a function that is not of the app', async () => {
    const h = await reading(() => {
      throw new HostError('not_found', 'no such picture')
    })
    await expect(h.readFile('shot')).rejects.toMatchObject({ code: 'not_found' })
    await expect(h.readFile({ fn: 'other::file' })).rejects.toMatchObject({ code: 'forbidden' })
    await expect(h.readFile('video')).rejects.toMatchObject({ code: 'function_not_found' })
    await expect(h.readFile('still')).rejects.toThrow(/has no file/)
  })
})
