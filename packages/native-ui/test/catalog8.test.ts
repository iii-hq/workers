/** Catalogue 8 (projects on time): the schema, which three hosts are built from and has to hold together by itself. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { pkg } from './helpers'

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
    expect(catalog.catalogVersion).toBe(8)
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
    expect(Math.max(...catalog.events.map((e: { tag: number }) => e.tag))).toBe(28)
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
    expect(enums.blocksSize).toEqual(['line', 'tile', 'square'])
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
