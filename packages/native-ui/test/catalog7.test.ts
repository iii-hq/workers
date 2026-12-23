/** Catalogue 7 (the canvas) in the schema: what three hosts are built from has to hold together by itself. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { pkg } from './helpers'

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
