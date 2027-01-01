import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { generate, staleFiles } from '../scripts/gen-catalog.mjs'
import { LIMITS, TYPES, type TypeSpec } from '../src/generated/catalog'
import { createNode, setNamedProp } from '../src/runtime/tree'
import { fixture, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))

describe('the generated catalog', () => {
  it('matches catalog.json (run `pnpm gen` after changing it)', () => {
    expect(staleFiles()).toEqual([])
  })

  it('generates every type, enum and code', () => {
    const files = generate(catalog)
    const ts = files['src/generated/catalog.ts']
    for (const type of catalog.types) expect(ts).toContain(`  ${type.name}: {\n    tag: ${type.tag},`)
    for (const name of Object.keys(catalog.enums)) expect(ts).toContain(`  ${name}: [`)
    for (const op of catalog.protocol.vmToHost) expect(ts).toContain(`  ${op.name}: ${op.code},`)
    for (const r of catalog.protocol.requests) expect(ts).toContain(`  ${r.name}: ${r.method},`)
    const props = files['src/generated/props.ts']
    // List, Mosaic and DataGrid have props of their own over the generated ones (list.ts).
    const base = (name: string) => (['List', 'DataGrid', 'Mosaic'].includes(name) ? `${name}Base` : name)
    for (const type of catalog.types) expect(props).toContain(`export interface ${base(type.name)}Props `)
    expect(props).toContain('onLongPress?: (x: number, y: number) => void')
    expect(props).toContain('onChange?: (checked: boolean) => void')
    expect(props).toContain('onEdit?: (path: ValuePath, value: JsonValue) => void')
  })

  it('gives an app every limit, and a bundle only the ones it reads', async () => {
    expect({ ...LIMITS }).toEqual(catalog.limits)
    expect(await fixture('tree')).not.toContain('maxGridSummaryParts')
  })

  it('says the same of every type in the short table each bundle carries', () => {
    const tagOf = new Map<string, number>(catalog.events.map((e: { name: string; tag: number }) => [e.name, e.tag]))
    const read = Object.entries(TYPES as unknown as Record<string, TypeSpec>).map(([name, t]) => ({
      name,
      tag: t.tag,
      props: Object.entries(t.props).map(([n, [tag, type, d, e]]) => ({ n, tag, type, e: e ?? null, d: d ?? null })),
      events: [...tagOf].filter(([, tag]) => (t.events ?? 0) & (1 << tag)).map(([n]) => n),
      slots: Object.entries(t.slots ?? {}).map(([n, [slot, many, template]]) => ({
        n,
        slot,
        many,
        template: !!template,
      })),
    }))
    const said = catalog.types.map((t: any) => ({
      name: t.name,
      tag: t.tag,
      props: t.props.map((p: any) => ({
        n: p.name,
        tag: p.tag,
        type: p.type,
        e: p.type === 'enum' ? p.enum : null,
        d: p.default ?? null,
      })),
      events: [...tagOf.keys()].filter((n) => t.events.includes(n)),
      slots: t.slots.map((s: any) => ({ n: s.name, slot: s.slot, many: s.many, template: !!s.template })),
    }))
    expect(read).toEqual(said)
    // What a type has none of takes no room: tens of them, in every bundle there is.
    const nothing = (t: TypeSpec) => t.events === 0 || Object.keys(t.slots ?? { some: 1 }).length === 0
    expect(Object.entries(TYPES as unknown as Record<string, TypeSpec>).filter(([, t]) => nothing(t))).toEqual([])
    // One bit per event: past 31 of them a number has no room for more.
    expect(Math.max(...tagOf.values())).toBeLessThan(31)
  })

  it('subscribes only the events a type has', () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const node = createNode('Button')
    setNamedProp(node, 'onPress', () => {})
    setNamedProp(node, 'onScrub', () => {})
    setNamedProp(node, 'onTime', () => {})
    expect([...(node.handlers?.keys() ?? [])]).toEqual([1])
    expect(warn.mock.calls.flat().join('\n')).toContain('Button has no onTime event')
    warn.mockRestore()
  })

  it('keeps tags unique and in their groups', () => {
    const tags = catalog.types.map((t: { tag: number }) => t.tag)
    expect(new Set(tags).size).toBe(tags.length)
    for (const type of catalog.types) {
      const propTags = type.props.map((p: { tag: number }) => p.tag)
      expect(new Set(propTags).size).toBe(propTags.length)
      expect(Math.min(...propTags, 16)).toBeGreaterThanOrEqual(catalog.firstTypePropTag)
    }
  })
})

describe('the package', () => {
  it('sends its package.json version in ready', () => {
    const version = JSON.parse(readFileSync(join(pkg, 'package.json'), 'utf8')).version
    expect(readFileSync(join(pkg, 'src/version.ts'), 'utf8')).toContain(`'${version}'`)
  })
})
