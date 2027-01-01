/** Catalogue 8 (projects on time): the schema, which three hosts are built from and has to hold together by itself, then the test host. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createTestHost, type TestHost, VmFailure } from '../src/testing/index.mjs'
import { fixture, mounted, pkg } from './helpers'

interface Prop {
  tag: number
  name: string
  type: string
  enum?: string
  default?: unknown
  doc?: string
}
interface Type {
  tag: number
  name: string
  group: string
  doc?: string
  props: Prop[]
  events: string[]
  slots: { slot: number; name: string; many: boolean }[]
}

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const type = (name: string): Type => catalog.types.find((t: Type) => t.name === name)
const prop = (of: string, name: string) => type(of).props.find((p) => p.name === name)
const event = (name: string) => catalog.events.find((e: { name: string }) => e.name === name)

/** What catalogue 8 added to the types that were there: each with its tag. */
const ADDED: Record<string, Record<string, number>> = {
  Blocks: { hue: 19, selected: 20, side: 21 },
  Meter: { states: 24 },
  Timeline: { months: 26 },
  Chart: { cone: 33, marks: 34, endLabels: 35, yLabels: 36, ticks: 37, highlight: 38, values: 39 },
  HeatGrid: { cell: 22, ink: 23 },
  Lanes: { marks: 20, folded: 21 },
  Pin: { size: 19 },
}
const NEW = ['Tiles', 'Spine', 'Ring', 'Road']

/** Every doc of the catalogue, by where it stands. */
function docs(value: unknown, at = ''): [string, string][] {
  if (typeof value === 'string') return [[at, value]]
  if (value === null || typeof value !== 'object') return []
  return Object.entries(value).flatMap(([key, v]) => docs(v, `${at}/${(v as { name?: string })?.name ?? key}`))
}

describe('the words of the catalogue', () => {
  it('name only limits, enums and rules that are there', () => {
    const { limits, enums, media, timeAndData, surface, parts } = catalog
    const sections: Record<string, object> = {
      limits,
      enums,
      media,
      timeAndData,
      surface,
      parts,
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

  it('name in brackets, inside parts, only its own rules', () => {
    const lost: string[] = []
    for (const [at, text] of docs(catalog.parts)) {
      for (const [, key] of text.matchAll(/\(([a-z]+)\)/g)) if (!(key in catalog.parts)) lost.push(`${at}: (${key})`)
    }
    expect(lost).toEqual([])
  })

  it('have a rule for every rule the types point to, and use every rule they have', () => {
    const all = docs(catalog).map(([, text]) => text)
    const inside = docs(catalog.parts).map(([, text]) => text)
    for (const key of Object.keys(catalog.parts)) {
      if (key === 'doc') continue
      const used = all.some((t) => t.includes(`parts.${key}`)) || inside.some((t) => t.includes(`(${key})`))
      expect(used, key).toBe(true)
    }
  })
})

describe('what catalogue 8 adds to the schema', () => {
  it('four types, on the tags that were free', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(8)
    expect(NEW.map((name) => [name, type(name).tag, type(name).group])).toEqual([
      ['Tiles', 35, 'collection'],
      ['Spine', 36, 'collection'],
      ['Ring', 89, 'data'],
      ['Road', 90, 'data'],
    ])
    for (const name of ['Tiles', 'Spine']) {
      expect(type(name).slots, name).toEqual([expect.objectContaining({ slot: 0, many: true })])
    }
    for (const name of ['Ring', 'Road']) expect(type(name).slots, name).toEqual([])
  })

  it('props at the end of the types that were there, whose defaults ask for nothing new', () => {
    for (const [of, props] of Object.entries(ADDED)) {
      for (const [name, tag] of Object.entries(props)) expect(prop(of, name)?.tag, `${of}.${name}`).toBe(tag)
      const tags = type(of).props.map((p) => p.tag)
      expect(tags, of).toEqual(tags.map((_, i) => 16 + i))
    }
    // An older bundle sends none of them: null, or what the piece did before.
    const asks = Object.entries(ADDED).flatMap(([of, props]) =>
      Object.keys(props)
        .filter((name) => ![null, false].includes(prop(of, name)?.default as null))
        .map((name) => [`${of}.${name}`, prop(of, name)?.default]),
    )
    expect(asks).toEqual([
      ['Blocks.side', 22],
      ['Chart.yLabels', true],
      ['Pin.size', 24],
    ])
  })

  it('no event of its own: select and change were there, with arguments by type', () => {
    expect(JSON.stringify(catalog.events)).not.toContain('"doc":"Catalogue 8')
    expect(type('Ring').events).toEqual(['select'])
    expect(type('Blocks').events).toEqual(['select'])
    expect(type('Sentence').events).toEqual(['select', 'change'])
    for (const name of ['Road', 'Tiles', 'Spine']) expect(type(name).events, name).toEqual([])
    const { Ring, Blocks, Timeline, Sentence } = event('select').argsByType
    expect({ Ring, Blocks, Timeline, Sentence }).toEqual({
      Ring: ['id'],
      Blocks: ['id'],
      Timeline: ['track', 'mark', 'item'],
      Sentence: ['id'],
    })
    expect(event('change').argsByType.Sentence).toEqual(['id', 'by'])
    expect(event('change').args).toEqual(['value'])
  })

  it('names at the end of the enums, so that the older ones keep their index', () => {
    const { enums } = catalog
    expect(enums.blockState).toEqual(['done', 'doing', 'todo', 'past', 'review'])
    expect(enums.blocksSize).toEqual(['line', 'tile', 'square', 'stack'])
    expect(enums.spineMark[0]).toBe('due')
    expect(enums.chartMark).toEqual(['due', 'lands'])
    for (const name of [...NEW, ...Object.keys(ADDED)]) {
      for (const p of type(name).props) if (p.type === 'enum') expect(Object.keys(enums), p.name).toContain(p.enum)
    }
  })

  it('a doc for every member, and a label that says it is required', () => {
    for (const name of NEW) {
      expect(type(name).doc, name).toMatch(/^Catalogue 8: /)
      for (const p of type(name).props) expect(p.doc, `${name}.${p.name}`).toBeTruthy()
    }
    for (const name of ['Ring', 'Road']) expect(prop(name, 'label')?.doc, name).toMatch(/^Required: /)
    for (const [of, props] of Object.entries(ADDED)) {
      for (const name of Object.keys(props)) expect(prop(of, name)?.doc, `${of}.${name}`).toMatch(/^Catalogue 8[,:]/)
    }
  })
})

const log = (h: TestHost) => (h.prop('log', 'text') as string | undefined) ?? ''

describe('the version an app declares', () => {
  it('names what catalogue 8 added: types, props and events', async () => {
    const h = await mounted('undeclared8')
    const warned = h.logs.filter((l) => l.level === 'warn').map((l) => l.message.split(' is catalogue 8')[0])
    const props = Object.entries(ADDED).flatMap(([of, all]) => Object.keys(all).map((name) => `${of}.${name}`))
    expect(warned.sort()).toEqual(
      [...NEW, ...props, 'Blocks.onSelect', 'Sentence.onChange'].map((name) => `native-ui: ${name}`).sort(),
    )
  })

  it('keeps an app of catalogue 8 off a host of catalogue 7', async () => {
    const failure = createTestHost({ bundle: await fixture('parts'), catalog: 7 })
    await expect(failure).rejects.toThrow(VmFailure)
    await expect(failure).rejects.toThrow(/needs catalog 8; this host renders 7/)
  })
})

describe('what the person can pick', () => {
  it('an arc of a Ring, or its middle, which is all of it', async () => {
    const h = await mounted('parts')
    await h.select('ring', 'a')
    await h.select('ring', null)
    // With no arcs there is only the whole.
    await h.select('bare', null)
    expect(log(h)).toBe('ring a, ring null, bare null')
    await expect(h.select('ring', 'b')).rejects.toThrow('select: "b" is not an arc of Ring')
    await expect(h.select('bare', 'a')).rejects.toThrow('is not an arc')
    await expect(h.select('still', 'a')).rejects.toThrow('is not subscribed to select')
  })

  it('a block that has an id', async () => {
    const h = await mounted('parts')
    await h.select('blocks', 'k1')
    expect(log(h)).toBe('blocks k1')
    await expect(h.select('blocks', 'k2')).rejects.toThrow('is not the id of a block')
    await expect(h.select('blocks', 0)).rejects.toThrow('is not the id of a block')
  })

  it('a span, a block in it and a mark beside them, always with three arguments; a track of marks still sends two', async () => {
    const h = await mounted('parts')
    await h.select('time', 'p', 's', 'k1')
    await h.select('time', 'p', 'late')
    await h.select('time', 'p', 'm')
    await h.select('time', 'p')
    await h.select('time', 'old', 'm')
    await h.select('time', 'old')
    expect(log(h)).toBe('time p s k1, time p late null, time p m null, time p null null, time old m, time old null')
    await expect(h.select('time', 'p', 'nobody')).rejects.toThrow('is not a span nor a mark of the track')
    await expect(h.select('time', 'p', 'late', 'k1')).rejects.toThrow('is not an item of the span')
    await expect(h.select('time', 'p', null, 'k1')).rejects.toThrow('is not an item of the span')
    await expect(h.select('time', 'old', 'm', 'k1')).rejects.toThrow('the track has no spans')
  })

  it('a point ahead of a line, and a lane that is folded', async () => {
    const h = await mounted('parts')
    await h.select('line', 4)
    await expect(h.select('line', 5)).rejects.toThrow('is not a point')
    expect(h.lanes('lanes').folded).toEqual([false, true])
    await h.select('lanes', 1)
    expect(log(h)).toBe('line 4, lanes 1')
  })

  it('the minus and the plus of a slot, unless it can go no further', async () => {
    const h = await mounted('parts')
    await h.step('say', 'agents', 1)
    // The words of a slot that steps are a slot as any.
    await h.select('say', 'agents')
    await h.select('say', 'hours')
    expect(log(h)).toBe('change agents 1, say agents, say hours')
    await expect(h.step('say', 'agents', -1)).rejects.toThrow('agents goes no lower')
    await expect(h.step('say', 'hours', 1)).rejects.toThrow('"hours" is not a slot of Sentence')
    await expect(h.step('say', 'late', 1)).rejects.toThrow('that steps')
    await expect(h.step('off', 'n', 1)).rejects.toThrow('is hidden')
    await expect(h.step('ring', 'a', 1)).rejects.toThrow('is a Ring')
    await expect(h.select('say', undefined as unknown as string)).rejects.toThrow('is not a slot')
  })
})

describe('the tiles in view', () => {
  const board = async () => {
    const h = await createTestHost({ bundle: await fixture('parts') })
    await h.mount('board')
    return h
  }
  const tags = (tiles: ReturnType<TestHost['tiles']>) => tiles.map((t) => t.node.props?.testTag)

  it('are the ones the layout of that width names, in its order, each its own child', async () => {
    const h = await board()
    expect(h.tiles('tiles', 390).map((t) => t.id)).toEqual(['c', 'b', 'a'])
    expect(tags(h.tiles('tiles', 390))).toEqual(['c', 'b', 'a'])
    // Of the wide one: an id no child has and a hidden child are passed over, and a tile stands once.
    const wide = h.tiles('tiles', 610)
    expect(wide.map(({ id, x, w }) => [id, x, w])).toEqual([
      ['a', 0, 400],
      ['b', 410, 200],
      ['c', 0, 610],
    ])
  })

  it('are as tall as the test says, and share what the node has left', async () => {
    const h = await board()
    const heights = { a: 80, b: 50, c: 40 }
    expect(h.tiles('tiles', 610, { heights }).map(({ id, y, h: tall }) => [id, y, tall])).toEqual([
      ['a', 0, 80],
      ['b', 0, 80],
      ['c', 90, 40],
    ])
    expect(h.tiles('tiles', 610, { heights, height: 300 }).at(-1)).toMatchObject({ id: 'c', y: 90, h: 210 })
  })

  it('with no layouts, are all of them, one under the other', async () => {
    const h = await board()
    await h.emitObserved('demo::on-tiles', 'none')
    expect(tags(h.tiles('tiles', 610))).toEqual(['a', 'b', 'c'])
    // An id is its child's by its place: of two alike the first counts.
    await h.emitObserved('demo::on-tiles', 'other way round')
    const other = h.tiles('tiles', 610)
    expect(other.map((t) => t.id)).toEqual(['a', 'c', 'b'])
    expect(tags(other)).toEqual(['a', 'b', 'c'])
    expect(() => h.tiles('a', 610)).toThrow('is a Text')
    expect(() => h.tiles('tiles', 0)).toThrow('0 is no width')
  })
})
