/** Catalogue 7 (the canvas): the schema, which three hosts are built from and has to hold together by itself, then the SDK and the test host. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createTestHost, type TestHost, type TestHostOptions, VmFailure } from '../src/testing/index.mjs'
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
    expect(catalog.catalogVersion).toBe(7)
    const added = ['Canvas', 'Compare', 'Blocks', 'Pin'].map((name) => [name, type(name).tag])
    expect(added).toEqual([
      ['Canvas', 67],
      ['Compare', 68],
      ['Blocks', 79],
      ['Pin', 88],
    ])
    expect(type('Canvas').slots).toEqual([expect.objectContaining({ slot: 0, name: 'bar', many: true })])
  })

  it('no event of its own: the meanings were there, with arguments by type', () => {
    expect(Math.max(...catalog.events.map((e: { tag: number }) => e.tag))).toBe(27)
    const args = (name: string, of: string) => event(name).argsByType?.[of] ?? event(name).args
    expect(Object.fromEntries(type('Canvas').events.map((e) => [e, args(e, 'Canvas')]))).toEqual({
      press: ['board', 'x', 'y'],
      longPress: ['board', 'x', 'y'],
      select: ['id'],
      open: ['pin'],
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
  it('names what catalogue 7 added: types, props, events and the app functions', async () => {
    const h = await mounted('undeclared7')
    for (const tag of ['copy', 'share', 'save']) await h.press(tag)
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
        'iii.clipboard.writeFile',
        'iii.share of a file',
        'iii.saveFile of a file',
      ]
        .map((name) => `native-ui: ${name}`)
        .sort(),
    )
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
