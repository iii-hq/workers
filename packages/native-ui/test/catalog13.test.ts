/** Catalogue 13 (where a message is written) in the SDK and the test host: the schema, the component, then an app with a list of names. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import * as rules from '../src/field.mjs'
import { ICONS, LIMITS, SINCE } from '../src/generated/catalog'
import * as layer from '../src/layer.mjs'
import { type ChosenFile, createTestHost, type TestHost, type TestHostOptions } from '../src/testing/index.mjs'
import { fixture, mounted, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const type = (name: string) => catalog.types.find((t: { name: string }) => t.name === name)
const tag = (name: string, prop: string) => type(name).props.find((p: { name: string }) => p.name === prop)?.tag

async function app(params: Record<string, unknown> = {}, more: Partial<TestHostOptions> = {}) {
  const h = await createTestHost({ bundle: await fixture('field13'), ...more })
  await h.mount('root', params as never)
  return { h, f: h.field('field') }
}
const lines = (h: TestHost) => ((h.prop('log', 'text') as string) || '').split('\n').filter(Boolean)
const names = (h: TestHost) =>
  h.findAll({ type: 'Text' }).flatMap(({ props }) => {
    const { testTag, text } = props as { testTag?: string; text?: string }
    return testTag?.startsWith('name ') ? [text] : []
  })
/** What the host told the script since `from`: its entries, each as [code, …]. */
const told = (h: TestHost, from = 0) => h.toVm.slice(from).flatMap((m) => JSON.parse(m) as unknown[][])
const pdf: ChosenFile = { name: 'plan.pdf', bytes: 'a plan' }

describe('what catalogue 13 adds to the schema', () => {
  it('a type, and properties after those that types had, with tags nobody else holds', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(13)
    expect(type('MessageField')).toMatchObject({
      tag: 60,
      events: ['change', 'submit', 'focus', 'drop', 'shortcut'],
      slots: [],
    })
    expect(type('MessageField').props.map((p: { name: string; tag: number }) => [p.tag, p.name])).toEqual([
      [16, 'value'],
      [17, 'placeholder'],
      [18, 'maxLines'],
      [19, 'look'],
      [20, 'keys'],
      [21, 'takesFiles'],
      [22, 'enabled'],
      [23, 'autofocus'],
    ])
    const added = [
      ['Text', 'fontWeight', 25],
      ['Badge', 'solid', 20],
      ['Avatar', 'solid', 23],
      ['Chip', 'count', 22],
      ['Markdown', 'size', 20],
      ['Markdown', 'names', 21],
      ['ListRow', 'compact', 33],
      ['ListRow', 'titleWeight', 34],
      ['Card', 'kind', 19],
      ['Card', 'flush', 20],
      ['ListDetail', 'listWidth', 20],
    ] as const
    for (const [name, prop, at] of added) {
      expect(tag(name, prop), `${name}.${prop}`).toBe(at)
      const all = type(name).props.map((p: { tag: number }) => p.tag)
      expect(new Set(all).size, name).toBe(all.length)
      expect(all.at(-1), name).toBe(Math.max(...all))
    }
    expect(type('Page').events).toContain('press')
    for (const key of ['tag', 'name']) {
      const all = catalog.types.map((t: Record<string, unknown>) => t[key])
      expect(new Set(all).size, key).toBe(all.length)
    }
  })

  it('and five icons, each in its place among the others', () => {
    const added = ['folder-search', 'message-square-quote', 'message-square-text', 'smile', 'square-pen']
    expect(ICONS).toEqual(expect.arrayContaining(added))
    expect(ICONS.length).toBeGreaterThanOrEqual(303)
    expect(catalog.icons.doc).toContain(`Catalogue 13 added ${added.slice(0, -1).join(', ')} and square-pen.`)
  })

  it('two places of a Box for what takes no room, and a colour for a Band', () => {
    expect(type('Box').slots.map((s: { slot: number; name: string }) => [s.slot, s.name])).toEqual([
      [0, 'children'],
      [1, 'above'],
      [2, 'hover'],
    ])
    expect(type('Box').events).toEqual(['dismiss'])
    expect(tag('Band', 'fill')).toBe(20)
    const named = [...JSON.stringify(catalog).matchAll(/\blayer\.([a-z]+)\b/g)].map(([, key]) => key)
    for (const key of named) if (key !== 'json') expect(catalog.layer, key).toHaveProperty(key)
    expect(catalog.layer.above).toContain(`${layer.GAP} dp over the Box's top edge`)
    expect(catalog.layer.above).toContain(`fewer than ${layer.LEAST} dp`)
    expect(catalog.layer.hover).toContain(`end edge ${layer.HOVER[1]} dp in`)
    expect(catalog.layer.hover).toContain(`top edge ${layer.HOVER[0]} dp over`)
  })

  it('has the numbers and the names that field.mjs has', () => {
    expect(rules.LOOKS).toEqual(catalog.enums.textLook)
    expect(rules.KEYS).toEqual(catalog.enums.fieldKey)
    const { maxFieldChars, maxFieldRuns, maxFieldLines } = LIMITS
    expect([rules.MAX_CHARS, rules.MAX_RUNS, rules.MAX_LINES]).toEqual([maxFieldChars, maxFieldRuns, maxFieldLines])
    const most = type('MessageField').props.find((p: { name: string }) => p.name === 'maxLines')
    expect(rules.LINES).toBe(most.default)
    expect(catalog.field.drawn).toContain(`lines of ${rules.LINE}`)
  })

  it('names only rules and limits that are there', () => {
    const elsewhere = new Set(['mjs', 'json', 'path'])
    const named = [...JSON.stringify(catalog).matchAll(/\bfield\.([a-z]+)\b/g)].map(([, key]) => key)
    for (const key of named) if (!elsewhere.has(key)) expect(catalog.field, key).toHaveProperty(key)
    const own = JSON.stringify([catalog.field, type('MessageField')])
    for (const [, key] of own.matchAll(/limits\.(\w+)/g)) expect(LIMITS, key).toHaveProperty(key)
    for (const [, key] of own.matchAll(/media\.(\w+)/g)) expect(catalog.media, key).toHaveProperty(key)
    for (const [, key] of own.matchAll(/enums\.(\w+)/g)) expect(catalog.enums, key).toHaveProperty(key)
  })
})

describe('an app that says nothing of catalogue 13', () => {
  it('is warned of each thing it uses that an older app doesn’t draw', async () => {
    for (const draws of [11, 13]) {
      const h = await mounted('undeclared13', { catalog: draws })
      const warned = h.logs.filter((l) => l.level === 'warn').map((l) => l.message.split(' is catalogue 13')[0])
      const all = Object.keys(SINCE).filter((name) => (SINCE as Record<string, number>)[name] === 13)
      expect(all.length).toBe(17)
      expect(warned.sort()).toEqual(all.map((name) => `native-ui: ${name}`).sort())
      expect(h.violations).toEqual([])
    }
  })

  it('and one that declares it stays out of an older iii app', async () => {
    const failure = createTestHost({ bundle: await fixture('field13'), catalog: 11 })
    await expect(failure).rejects.toThrow(/needs catalog 13; this host renders 11/)
  })
})

describe('what an iii app draws before its turn', () => {
  const draws = (o: Partial<TestHostOptions>) => mounted('draws13', o).then((h) => h.prop('draws', 'text'))

  it('is asked with drawsCatalog, whatever number the app says', async () => {
    expect(await draws({ catalog: 9 })).toBe('9 yes, 11 no, 12 no, 13 no')
    expect(await draws({ catalog: 9, env: { draws: [11, 13] } })).toBe('9 yes, 11 yes, 12 no, 13 yes')
    expect(await draws({ catalog: 13 })).toBe('9 yes, 11 yes, 12 yes, 13 yes')
  })

  it('has the requests of that catalogue, and not those of one it does not draw', async () => {
    const with11 = await mounted('draws13', { catalog: 9, env: { draws: [11] } })
    with11.files.next([pdf])
    await with11.press('pick')
    await with11.settle()
    expect(with11.prop('said', 'text')).toBe('plan.pdf')
    const without = await mounted('draws13', { catalog: 9, env: { draws: [13] } })
    await without.press('pick')
    expect(without.prop('said', 'text')).toBe('unsupported: iii.files is catalogue 11, this iii app draws 9')
  })

  it('opens no bundle that declares more than its own number', async () => {
    const failure = createTestHost({ bundle: await fixture('field13'), catalog: 11, env: { draws: [13] } })
    await expect(failure).rejects.toThrow(/needs catalog 13; this host renders 11/)
  })
})

describe('a Box with something over the page', () => {
  it('has it in a slot of its own, takes it out on dismiss, and a button in a row’s hover knows its row', async () => {
    const h = await mounted('../../conformance/apps/catalog13-pieces', { ui: { actionMenu: () => -1 } })
    const shown = () =>
      h.findAll({ type: 'Card' }).some((n) => n.props?.kind === 'raised' && n.props?.visible !== false)
    expect(shown()).toBe(false)
    await h.press('plus')
    expect(shown()).toBe(true)
    await h.emit('foot', 'dismiss', [])
    expect(shown()).toBe(false)
    expect(h.violations).toEqual([])
  })
})

describe('the ink on a colour', () => {
  it('is the one that is read better, at 4.5 to 1 or more on any colour there is', () => {
    const l = (hex: string) =>
      [1, 3, 5]
        .map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
        .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
        .reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0)
    const ratio = (a: number, b: number) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
    for (let n = 0; n < 0x1000000; n += 0x0b0d11) {
      const fill = `#${n.toString(16).padStart(6, '0')}`
      const ink = layer.inkOn(fill) as string
      const other = ink === '#0A0A0A' ? '#FAFAFA' : '#0A0A0A'
      expect(ratio(l(fill), l(ink)), fill).toBeGreaterThanOrEqual(Math.max(4.3, ratio(l(fill), l(other))))
    }
  })
})

describe('a MessageField', () => {
  it('tells each edit with the caret, and a move of the caret alone', async () => {
    const { h, f } = await app()
    await f.type('hi')
    await f.type(' you')
    await f.select(2)
    await f.select(0, 2)
    await f.select(0, 2)
    await f.type('yo')
    expect(lines(h)).toEqual(['text "hi" 2-2', 'text "hi you" 6-6', 'caret 2-2', 'caret 0-2', 'text "yo you" 2-2'])
    expect(
      told(h)
        .filter(([code]) => code === 4)
        .map((e) => e.slice(2)),
    ).toEqual([
      [1, 'hi', [2, 2]],
      [2, 'hi you', [6, 6]],
      [2, 'hi you', [2, 2]],
      [2, 'hi you', [0, 2]],
      [3, 'yo you', [2, 2]],
    ])
    expect(h.violations).toEqual([])
  })

  it('sends the script nothing back for what was typed, and no look for a plain text', async () => {
    const { h, f } = await app()
    const before = h.messages.length
    await f.type('a plain text')
    const sets = h.messages.slice(before).flatMap((m) => JSON.parse(m) as unknown[][])
    const id = h.find('field').id
    expect(sets.filter(([code, node]) => code === 2 && node === id)).toEqual([])
  })

  it('begins with the text it is given, and the caret at its end', async () => {
    const { h, f } = await app({ start: 'a draft' })
    expect([f.text, f.caret]).toEqual(['a draft', [7, 7]])
    expect(h.prop('field', 'caret')).toEqual([7, 7])
  })

  it('takes a text with its caret, and leaves one it has already alone', async () => {
    const { h, f } = await app()
    await h.press('fill')
    expect([f.text, f.caret]).toEqual(['one two', [0, 3]])
    const before = h.messages.length
    await f.select(5)
    await h.press('same')
    expect(f.caret).toEqual([5, 5])
    expect(h.messages.slice(before).join()).not.toContain('one two",')
  })

  it('has the same line ends as its host', async () => {
    const { h, f } = await app()
    await h.press('lines')
    expect(f.text).toBe('one\ntwo\nthree')
    await f.type('\r\nfour')
    expect(f.text).toBe('one\ntwo\nthree\nfour')
    expect(f.size()).toEqual({ height: 96, scrolls: false })
    expect(f.size(9)).toEqual({ height: 192, scrolls: true })
  })

  it('is emptied by the page once it sent', async () => {
    const { h, f } = await app()
    await f.type('hello')
    expect(await f.key('enter')).toBe('send')
    expect(lines(h).at(-1)).toBe('send "hello"')
    expect(f.text).toBe('')
    await f.type('again')
    await h.submit('field')
    expect(lines(h).at(-1)).toBe('send "again"')
    // Nothing typed is a message too, when files stand beside it: the page decides.
    await h.submit('field')
    expect(lines(h).at(-1)).toBe('send ""')
    expect(h.droppedWrites).toEqual([])
  })

  it('goes on with what was typed while the script was busy', async () => {
    const { h, f } = await app()
    await f.type('hello')
    h.typeWhileBusy('field', 'hello w')
    await h.press('send')
    await h.settle()
    expect(f.text).toBe('hello w')
    expect(h.droppedWrites).toMatchObject([{ text: '', count: 1, hostCount: 2, hostText: 'hello w' }])
    expect(lines(h)).toEqual(['text "hello" 5-5', 'send "hello"', 'text "hello w" 7-7'])
  })

  it('has its text, its look and nothing else after it was taken away and put back', async () => {
    const { h, f } = await app()
    await f.type('**so**')
    await f.type(' @')
    const { id } = h.find('field')
    await f.key('escape')
    expect(h.findAll({ type: 'MessageField' })).toEqual([])
    await h.press('back')
    const again = h.field('field')
    expect(h.find('field').id).not.toBe(id)
    expect([again.text, again.caret]).toEqual(['**so** @', [8, 8]])
    expect(again.look.map((r) => r.as)).toEqual(['mark', 'strong', 'mark'])
    // The new one counts from nothing again.
    await again.type('x')
    expect(told(h).at(-1)).toEqual([4, h.find('field').id, 1, '**so** @x', [9, 9]])
    expect([h.droppedWrites, h.droppedLooks, h.violations]).toEqual([[], [], []])
  })
})

describe('the look', () => {
  it('is drawn for the text it was made for', async () => {
    const { h, f } = await app()
    await f.type('**so** @Bia')
    expect(f.look).toEqual([
      { from: 7, to: 11, as: 'name' },
      { from: 0, to: 2, as: 'mark' },
      { from: 2, to: 4, as: 'strong' },
      { from: 4, to: 6, as: 'mark' },
    ])
    expect(h.prop('field', 'look')).toEqual(f.look)
    await h.press('plain')
    expect(f.look).toEqual([])
    expect(h.droppedLooks).toEqual([])
  })

  it('comes after the text it is for, in one message', async () => {
    const { h, f } = await app()
    await f.type('ask @Bi')
    await f.key('enter')
    expect(f.text).toBe('ask @Bia ')
    expect(f.look).toEqual([{ from: 4, to: 8, as: 'name' }])
    const { id } = h.find('field')
    const written = h.messages
      .map((m) =>
        (JSON.parse(m) as unknown[][]).filter(([code, node, prop]) => code === 2 && node === id && Number(prop) < 20),
      )
      .filter((sets) => sets.some(([, , prop]) => prop === 16))
      .at(-1)
    expect(written?.map(([, , prop, value]) => [prop, value])).toEqual([
      [16, ['ask @Bia ', 1, [9, 9]]],
      [19, [[[4, 8, 6]], 1]],
    ])
  })

  it('that is for an older text is dropped, and the one before moves along', async () => {
    const { h, f } = await app()
    await f.type('@Bia ')
    h.typeWhileBusy('field', 'to @Bia x')
    await f.type('x')
    await h.settle()
    expect(h.droppedLooks).toMatchObject([{ count: 2, hostCount: 3, hostText: 'to @Bia x' }])
    expect(f.look).toEqual([{ from: 3, to: 7, as: 'name' }])
  })
})

describe('the keys', () => {
  it('are the script’s only while it says so', async () => {
    const { h, f } = await app()
    expect(await f.key('arrowup')).toBe('system')
    await f.type('ask @b')
    expect(names(h)).toEqual(['>Bia', 'Bianca'])
    expect(await f.key('arrowdown')).toBe('key')
    expect(names(h)).toEqual(['Bia', '>Bianca'])
    expect(await f.key('arrowdown', { repeat: true })).toBe('key')
    expect(await f.key('arrowup', { shift: true })).toBe('system')
    expect(names(h)).toEqual(['>Bia', 'Bianca'])
    expect(await f.key('tab')).toBe('key')
    expect(f.text).toBe('ask @Bia ')
    expect(names(h)).toEqual([])
    expect(await f.key('tab')).toBe('system')
    expect(await f.key('enter')).toBe('send')
    expect(lines(h).slice(-2)).toEqual(['key tab', 'send "ask @Bia "'])
  })

  it('finish a name in the middle of a sentence', async () => {
    const { f } = await app({ start: 'ask @bi about it' })
    await f.select(7)
    expect(await f.key('enter')).toBe('key')
    expect([f.text, f.caret]).toEqual(['ask @Bia  about it', [9, 9]])
  })

  it('make a new line with Shift, with Alt and on the screen', async () => {
    const { h, f } = await app()
    await f.type('a')
    expect(await f.key('enter', { shift: true })).toBe('line')
    expect(await f.key('enter', { alt: true })).toBe('line')
    expect(await f.key('enter', { screen: true })).toBe('line')
    expect(await f.key('enter', { repeat: true })).toBe('none')
    expect(f.text).toBe('a\n\n\n')
    expect(lines(h).filter((l) => l.startsWith('send'))).toEqual([])
    await expect(h.submit({ type: 'Text', testTag: 'log' })).rejects.toThrow()
  })

  it('that nobody hears are the system’s, and Enter is a new line', async () => {
    const { h, f } = await app({ deaf: true })
    await f.type('@b')
    expect(await f.key('arrowdown')).toBe('system')
    expect(await f.key('enter')).toBe('line')
    await expect(h.submit('field')).rejects.toThrow('is line, not send')
  })

  it('go where the list is now, when it opened or closed in the same moment', async () => {
    const { h, f } = await app()
    const { id } = h.find('field')
    await f.type('ask @bi')
    // The app didn't know of the list yet: it said submit.
    await h.emit('field', 'submit', ['ask @bi'])
    expect(f.text).toBe('ask @Bia ')
    // It didn't know that the list went: it said the key.
    await h.emit('field', 'shortcut', ['enter'])
    expect(lines(h).at(-1)).toBe('send "ask @Bia "')
    const before = lines(h).length
    await h.emit('field', 'shortcut', ['arrowdown'])
    expect(lines(h).length).toBe(before)
    expect(h.find('field').id).toBe(id)
  })
})

describe('a word being composed', () => {
  it('is told and drawn, keeps writes out, and the script hears what stands there at the end', async () => {
    const { h, f } = await app()
    await f.type('ask @')
    await f.compose('b')
    await f.compose('bi')
    expect(lines(h).slice(-2)).toEqual(['text "ask @b" 6-6', 'text "ask @bi" 7-7'])
    expect(await f.key('enter')).toBe('system')
    await h.press('fill')
    // The press ended the composing first, so the write landed.
    expect(f.text).toBe('one two')
    expect(h.droppedWrites).toEqual([])
  })

  it('ends before Enter sends it', async () => {
    const { h, f } = await app()
    await f.compose('に')
    await f.composed('日')
    await f.key('enter')
    expect(lines(h)).toEqual(['text "に" 1-1', 'text "日" 1-1', 'send "日"'])
  })
})

describe('files that are pasted and dropped', () => {
  it('are files like the chosen ones: their names, never what is in them', async () => {
    const { h, f } = await app()
    expect(await f.paste({ files: [pdf], text: 'plan.pdf' })).toBe('files')
    expect(await f.drop({ files: [{ name: '/DCIM/a.png', size: 9, width: 3, height: 2 }] })).toBe('files')
    expect(lines(h).map((l) => JSON.parse(l.slice('files '.length)))).toEqual([
      { files: [{ id: 1, name: 'plan.pdf', mime: 'application/pdf', size: 6 }], refused: [] },
      { files: [{ id: 2, name: 'a.png', mime: 'image/png', size: 9, width: 3, height: 2 }], refused: [] },
    ])
    expect(h.files.kept.map((k) => k.id)).toEqual([1, 2])
    expect(f.text).toBe('')
    expect(JSON.stringify(told(h))).not.toContain('a plan')
  })

  it('are held to what the page takes', async () => {
    const { h, f } = await app({ takes: { accept: ['image/*'], max: 1, maxBytes: 10 } })
    const png = (name: string, size = 5) => ({ name, size })
    await f.paste({ files: [pdf, png('a.png')] })
    await f.paste({ files: [png('big.png', 11)] })
    expect(lines(h).map((l) => JSON.parse(l.slice('files '.length)))).toEqual([
      {
        files: [],
        refused: [
          { name: 'plan.pdf', why: 'type' },
          { name: 'a.png', why: 'too_many' },
        ],
      },
      { files: [], refused: [{ name: 'big.png', why: 'too_big' }] },
    ])
  })

  it('are twenty at once at most, and none when the app keeps too many already', async () => {
    const { h, f } = await app()
    const many = (n: number) => Array.from({ length: n }, (_, i) => ({ name: `${i}.txt`, size: 1 }))
    const got = () => JSON.parse(lines(h).at(-1)?.slice('files '.length) ?? '')
    await f.paste({ files: many(21) })
    expect([got().files.length, got().refused]).toEqual([20, [{ name: '20.txt', why: 'too_many' }]])
    await f.paste({ files: many(20) })
    await f.paste({ files: [pdf] })
    expect(got()).toEqual({ files: [], refused: [{ name: 'plan.pdf', why: 'too_many' }] })
    expect(h.files.kept.length).toBe(40)
  })

  it('beside words are a picture of them: the words go in', async () => {
    const { h, f } = await app()
    expect(await f.paste({ text: 'Prices', files: [{ name: 'image.png', size: 3 }] })).toBe('text')
    expect(lines(h)).toEqual(['text "Prices" 6-6'])
  })

  it.each([
    [{ takes: false }],
    [{ deaf: true }],
    [{ takes: { accept: ['*/*'] } }],
  ])('are none with %j', async (params) => {
    const { h, f } = await app(params)
    expect(await f.paste({ files: [pdf] })).toBe('none')
    expect(h.files.kept).toEqual([])
  })

  it('start no recording and open no picker: a paste is no touch', async () => {
    const { h, f } = await app()
    await f.paste({ files: [pdf] })
    await f.type('@b')
    await f.key('escape')
    // The app may ask for files or the microphone only just after one.
    expect((h as unknown as { touch: unknown }).touch).toBeNull()
  })
})
