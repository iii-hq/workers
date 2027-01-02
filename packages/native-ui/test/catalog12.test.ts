/** Catalogue 12 (FileFace, FileView, Band.ground, Mosaic, Page.titleEnd): the schema, then what an app sends and what comes back. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { COLORS, faceOf, isSecretName, kindOf } from '../src/face.mjs'
import { boundsOf, held, placesOf, unitsOf, wrongRule } from '../src/mosaic.mjs'
import type { TestHost } from '../src/testing/index.mjs'
import type { MosaicRule } from '../src/types'
import { mounted, opsSince, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const type = (name: string) => catalog.types.find((t: { name: string }) => t.name === name)
const wall = (options = {}): Promise<TestHost> => mounted('../../conformance/apps/catalog12-pieces', options)

describe('what catalogue 12 adds to the schema', () => {
  it('three types whose tags were free, an event after the others, a prop and a slot at the end of older ones', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(12)
    expect(['Mosaic', 'FileView', 'FileFace'].map((n) => type(n).tag)).toEqual([37, 63, 69])
    expect(catalog.events.at(-1)).toMatchObject({ tag: 30, name: 'step', args: ['by'] })
    expect(type('Band').props.find((p: { tag: number }) => p.tag === 19)).toMatchObject({ name: 'ground', default: 0 })
    expect(type('Page').slots.at(-1)).toMatchObject({ slot: 5, name: 'titleEnd' })
    expect(catalog.enums.bandGround).toEqual(['worker', 'black'])
  })

  it('names only rules that are there', () => {
    const parts = { face: catalog.face, mosaic: catalog.mosaic, 'media.view': catalog.media.view }
    for (const [part, rules] of Object.entries(parts)) {
      const named = [
        ...JSON.stringify(catalog).matchAll(new RegExp(`\\b${part.replace('.', '\\.')}\\.([a-z]+)\\b`, 'g')),
      ].map(([, k]) => k)
      for (const key of named) if (key !== 'mjs' && key !== 'json') expect(rules, key).toHaveProperty(key)
    }
  })

  it('the names that may hold keys: each has a star at one end at most, and the vectors have both answers', () => {
    const names: string[] = catalog.face.secretNames
    for (const name of names) {
      expect(name).toMatch(/^\*?[^*]+$|^[^*]+\*$/)
      expect(name).toBe(name.toLowerCase())
      expect(isSecretName(`acme/${name.replace('*', 'quay')}`), name).toBe(true)
    }
    const { secrets } = JSON.parse(readFileSync(join(pkg, 'vectors/face.json'), 'utf8'))
    const said = (secret: boolean) => secrets.filter((c: { secret: boolean }) => c.secret === secret).length
    expect([said(true), said(false)]).toEqual([21, 11])
  })

  it('has a colour for every kind, and its words are read on it', () => {
    const channel = (v: number) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
    const light = (hex: string) =>
      [1, 3, 5]
        .map((i) => channel(Number.parseInt(hex.slice(i, i + 2), 16) / 255))
        .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0)
    const contrast = (a: string, b: string) => {
      const [x, y] = [light(a), light(b)].sort((p, q) => q - p)
      return (x + 0.05) / (y + 0.05)
    }
    for (const kind of [...Object.keys(catalog.face.endings), 'other']) {
      const { back, ink } = COLORS[kind as keyof typeof COLORS]
      expect(contrast(back, ink), kind).toBeGreaterThanOrEqual(4.5)
    }
  })
})

describe('a Mosaic', () => {
  it('sends its items once, and one more is one item', async () => {
    const h = await wall()
    expect(h.keys('wall')).toEqual(['kyoto.png', 'orders.csv', 'nightly-118.log', 'harbour.mp3'])
    const from = h.messages.length
    await h.press('new')
    const ops = opsSince(h, from)
    expect(ops).toHaveLength(1)
    expect(ops[0].slice(0, 4)).toEqual([8, h.find('wall').id, 0, 0])
    expect((ops[0][4] as { name: string }[]).map((i) => i.name)).toEqual(['harbour.png'])
  })

  it('puts another item first without sending any', async () => {
    const h = await wall()
    const from = h.messages.length
    await h.select('wall', 'orders.csv')
    expect(h.prop('wall', 'lead')).toBe('orders.csv')
    expect(opsSince(h, from).every((op) => op[0] === 2)).toBe(true)
  })

  it('is selected anywhere but in the first place, which opens', async () => {
    const h = await wall()
    await expect(h.select('wall', 'kyoto.png')).rejects.toThrow('is the first piece, which a press opens')
    await expect(h.select('wall', 'lost.png')).rejects.toThrow('is not the key of an item')
    await h.emit('wall', 'open', ['kyoto.png'])
    expect(h.prop('opened', 'text')).toBe('kyoto.png')
  })

  it('has buttons on its first piece alone', async () => {
    const h = await wall()
    await h.itemPress('wall', 'kyoto.png', 'open')
    expect(h.prop('opened', 'text')).toBe('kyoto.png')
    await expect(h.itemPress('wall', 'orders.csv', 'open')).rejects.toThrow('is hidden')
    await h.select('wall', 'orders.csv')
    await h.itemPress('wall', 'orders.csv', 'open')
    expect(h.prop('opened', 'text')).toBe('orders.csv')
  })
})

describe('where the pieces go', () => {
  const rule: MosaicRule = {
    columns: 4,
    first: [
      [0, 0, 2, 2],
      [2, 0, 2, 1],
      [2, 1, 2, 1],
    ],
    rows: [[1, 3]],
    high: 1,
    row: { of: 4, min: 50 },
  }

  it('fills the last row and leaves nothing uncovered, however many there are', () => {
    expect(wrongRule(rule)).toBeNull()
    for (let n = 3; n < 40; n++) {
      const places = placesOf(rule, n)
      expect(places).toHaveLength(n)
      const bottom = Math.max(...places.map(([, y, , h]) => y + h))
      expect(
        places.reduce((sum, [, , w, h]) => sum + w * h, 0),
        String(n),
      ).toBe(bottom * 4)
    }
  })

  it('leaves the gap between two pieces and none at the edges', () => {
    const [a, b] = placesOf(rule, 3).map((p) => boundsOf(rule, p, unitsOf(rule, 403, 300)))
    expect([a, b]).toEqual([
      [0, 0, 198, 146],
      [202, 0, 201, 71],
    ])
  })

  it('counts each one that waits once', () => {
    expect(held(['a', 'b', 'c'], ['x', 'c', 'a', 'b', 'd'])).toEqual({ shown: ['a', 'b', 'c', 'd'], waiting: 2 })
  })
})

describe('files of the person’s', () => {
  it('go where a node says, and the script hears nothing of it', async () => {
    const h = await wall({ env: { sendsFiles: true } })
    expect(h.prop('wall', 'filesTo')).toMatch(/^iii:\/\/[a-z-]+\/in\/$/)
    expect(catalog.commonProps.at(-1)).toMatchObject({ tag: 10, name: 'filesTo', type: 'string', default: null })
    expect(catalog.reservedCommonPropTags).not.toContain(10)
    expect(h.prop('bring', 'visible')).not.toBe(false)
  })

  it('are no app’s to send unless it says so', async () => {
    expect((await wall()).prop('bring', 'visible')).toBe(false)
  })
})

describe('a FileFace', () => {
  it('says nothing for bytes that are only half a palette', () => {
    expect(faceOf('a.json', null, '["#111111","#222222","#333333"]', { end: false })).toHaveProperty('code')
    expect(faceOf('a.json', null, '["#111111","#222222","#333333"]')).toEqual({
      strips: ['#111111', '#222222', '#333333'],
    })
  })

  it('takes a type for more than an ending', () => {
    expect(kindOf('a.txt', 'image/png')).toBe('picture')
  })
})

describe('a FileView', () => {
  const report = async () => {
    const h = await wall()
    await h.mount('report')
    return h
  }

  it('is told which file it is, and a step to the next one sends only what is another', async () => {
    const h = await report()
    expect(h.prop('report', 'name')).toBe('week-52.pdf')
    expect(h.prop('report', 'more')).toEqual({ before: true, after: true })
    const from = h.messages.length
    await h.emit('report', 'step', [1])
    expect(h.prop('report', 'file')).toEqual({
      fn: 'demo::read',
      payload: { key: 'week-53.pdf' },
      key: 'week-53.pdf-1',
    })
    expect(h.prop('report', 'more')).toEqual({ before: true, after: false })
    // The page's title, and the FileView's file, name, size and more: its type is the same.
    expect(opsSince(h, from)).toHaveLength(5)
  })

  it('hears why a file can’t be shown, and has a place for one without a viewer', async () => {
    const h = await report()
    await h.emit('report', 'error', ['unsupported: damaged'])
    expect(h.prop('failure', 'text')).toBe('unsupported: damaged')
    expect(type('FileView').slots).toHaveLength(1)
  })
})
