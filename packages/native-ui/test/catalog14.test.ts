/**
 * Catalogue 14 (a List in order, marked and dropped onto, `reveal`, files brought to the device, `nearby`, and a bundle
 * that says what it does without): the schema, then what an app sends and what comes back.
 */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { SINCE } from '../src/generated/catalog'
import { missing } from '../src/opens.mjs'
import { compareText } from '../src/rows.mjs'
import { createTestHost, type TestHost, type TestHostOptions } from '../src/testing/index.mjs'
import { fixture, mounted, opsSince, pkg } from './helpers'

const json = (rel: string) => JSON.parse(readFileSync(join(pkg, rel), 'utf8'))
const catalog = json('catalog.json')
const type = (name: string) => catalog.types.find((t: { name: string }) => t.name === name)
const rows = (options: Partial<TestHostOptions> = {}): Promise<TestHost> =>
  mounted('../../conformance/apps/catalog14-rows', options)
const warned = (h: TestHost) => h.logs.filter((l) => l.level === 'warn').map((l) => l.message)
const since14 = Object.keys(SINCE).filter((name) => SINCE[name] === 14)

describe('what catalogue 14 adds to the schema', () => {
  it('no type and no event: props after the older ones, a request, and a key of the environment', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(14)
    const tags = (name: string, from: number) =>
      type(name)
        .props.filter((p: { tag: number }) => p.tag >= from)
        .map((p: { tag: number; name: string }) => `${p.tag} ${p.name}`)
    expect(tags('List', 25)).toEqual([
      ...['25 follow', '26 order', '27 typeAhead', '28 checked', '29 dropField', '30 resize'],
    ])
    expect(tags('ListRow', 35)).toEqual(['35 titleCut'])
    expect(tags('FileView', 22)).toEqual(['22 nearby'])
    expect(type('List').events).toEqual([
      ...['refresh', 'endReached', 'drop', 'startReached', 'select', 'check', 'commit'],
    ])
    const reveal = catalog.protocol.requests.find((r: { name: string }) => r.name === 'reveal')
    expect(reveal).toMatchObject({ method: 25, args: { node: 'int' } })
    expect(catalog.protocol.env.draws).toMatch(/^int\[\]/)
  })

  it('leaves the places that catalogue 13 takes', () => {
    // 13 is another change's (iii-hq/workers#3816), and may come before this one or after it.
    const taken: Record<string, number[]> = {
      ListRow: [33, 34],
      Text: [25],
      Badge: [20],
      Band: [20],
      Markdown: [20, 21],
    }
    for (const [name, tags] of Object.entries(taken)) {
      const mine = type(name).props.filter((p: { doc?: string }) => /Catalogue 14/.test(p.doc ?? ''))
      expect(
        mine.map((p: { tag: number }) => p.tag).filter((t: number) => tags.includes(t)),
        name,
      ).toEqual([])
    }
  })

  it('names only rules that are there', () => {
    const parts = { list: catalog.list, media: catalog.media, protocol: catalog.protocol, limits: catalog.limits }
    const all = JSON.stringify(catalog)
    for (const [part, rules] of Object.entries(parts)) {
      const named = [...all.matchAll(new RegExp(`\\b${part}\\.([a-zA-Z]+)\\b`, 'g'))].map(([, k]) => k)
      for (const key of new Set(named)) if (key !== 'splice') expect(rules, key).toHaveProperty(key)
    }
  })

  it('is warned of, each piece, in an app that declares less', async () => {
    const h = await mounted('undeclared14', { catalog: 14 })
    const names = warned(h).map((l) => l.replace('native-ui: ', '').split(' is catalogue 14')[0])
    expect(names.sort()).toEqual([...since14].sort())
    expect(h.violations).toEqual([])
  })
})

describe('a List that the app orders', () => {
  const NAMES = ['week-10.pdf', 'week-2.pdf', 'invoices/', 'Notes.md']

  it('sends no item to be drawn another way', async () => {
    const h = await rows()
    expect(h.keys('files')).toEqual(NAMES)
    expect(h.drawn('files')).toEqual(['invoices/', 'Notes.md', 'week-2.pdf', 'week-10.pdf'])
    const from = h.messages.length
    await h.press('by-size')
    expect(h.drawn('files')).toEqual(['invoices/', 'week-2.pdf', 'week-10.pdf', 'Notes.md'])
    expect(opsSince(h, from).map((op) => op[0])).toEqual([2])
    expect(h.keys('files')).toEqual(NAMES)
  })

  it('has one order for every iii app: the vectors say it, and no two names are the same', () => {
    const { orders } = json('vectors/rows.json')
    const names = orders.flatMap((c: { items: { name?: string }[] }) => c.items.flatMap((i) => i.name ?? []))
    const all: string[] = [...new Set<string>(names)]
    for (const a of all) {
      expect(compareText(a, a)).toBe(0)
      for (const b of all) {
        if (a !== b) expect(Math.sign(compareText(a, b)), `${a} and ${b}`).toBe(-Math.sign(compareText(b, a)))
        for (const c of all) {
          if (compareText(a, b) < 0 && compareText(b, c) < 0)
            expect(compareText(a, c), `${a}, ${b}, ${c}`).toBeLessThan(0)
        }
      }
    }
  })

  it('says where the arrows rested, and only with follow', async () => {
    const h = await rows()
    await h.select('files', 'Notes.md')
    expect(h.prop('at', 'text')).toBe('Notes.md')
    await expect(h.select('files', 'lost.pdf')).rejects.toThrow('is not the key of an item')
    await expect(h.select('beside', 'quay.png')).rejects.toThrow('there is no follow')
  })

  it('brings an item into view that has just been made, and says when there is none', async () => {
    const h = await rows()
    await h.press('make')
    expect(h.revealed).toEqual([{ node: h.find('files').id, key: 'week-3.pdf' }])
    expect(h.prop('said', 'text')).toBe('shown true, false')
  })
})

describe('a List that marks', () => {
  it('marks and unmarks, a stretch of them, every one and none', async () => {
    const h = await rows()
    const marks = () => h.prop('files', 'checked')
    await h.check('files', 'week-10.pdf')
    await h.check('files', 'Notes.md')
    // In the order they are drawn, not the one they were marked in.
    expect(marks()).toEqual(['Notes.md', 'week-10.pdf'])
    await h.check('files', 'Notes.md')
    expect(marks()).toEqual(['week-10.pdf'])
    await h.itemPress('files', 'invoices/')
    await h.check('files', 'week-2.pdf', { shift: true })
    expect(marks()).toEqual(['invoices/', 'Notes.md', 'week-2.pdf'])
    await h.check('files', 'Notes.md', { shift: true })
    expect(marks()).toEqual(['invoices/', 'Notes.md'])
    await h.checkAll('files')
    expect(marks()).toHaveLength(4)
    await h.checkAll('files')
    expect(marks()).toHaveLength(4)
    await h.checkNone('files')
    expect(marks()).toEqual([])
    await expect(h.checkNone('files')).rejects.toThrow('Escape goes on')
    await expect(h.check('beside', 'quay.png')).rejects.toThrow('has no boxes')
  })
})

describe('a List that is dropped onto', () => {
  it('takes what is marked, when the item held is one of them', async () => {
    const h = await rows()
    await h.check('files', 'week-10.pdf')
    await h.check('files', 'week-2.pdf')
    await h.dropOnto('files', 'invoices/', 'week-10.pdf')
    expect(h.prop('said', 'text')).toBe('week-10.pdf -1 week-2.pdf+week-10.pdf onto invoices/')
    expect(h.keys('files')).toEqual(['invoices/', 'Notes.md'])
  })

  it('takes the one held alone, when it is not marked, and a copy leaves it', async () => {
    const h = await rows()
    await h.check('files', 'week-10.pdf')
    await h.dropOnto('files', 'invoices/', 'Notes.md', { copy: true })
    expect(h.prop('said', 'text')).toBe('Notes.md -1 Notes.md onto invoices/, a copy')
    expect(h.keys('files')).toHaveLength(4)
  })

  it('is itself a place for what comes from another List', async () => {
    const h = await rows()
    await h.dropOnto('beside', null, 'Notes.md', { source: 'files' })
    expect(h.prop('said', 'text')).toBe('Notes.md into null')
    await expect(h.dropOnto('files', null, 'Notes.md')).rejects.toThrow('already')
    await expect(h.dropOnto('files', 'week-2.pdf', 'Notes.md')).rejects.toThrow('nothing goes onto')
    await expect(h.dropOnto('files', 'invoices/', 'invoices/')).rejects.toThrow('is what is dragged')
  })

  it('has no place between two items', async () => {
    const h = await rows()
    await expect(h.drop('files', 'Notes.md', 0)).rejects.toThrow('dropOnto')
  })

  it('and one without the field says no more than it did', async () => {
    const h = await mounted('../../conformance/apps/board')
    const list = h.findAll({ type: 'List' }).find((n) => n.props?.dragGroup && n.items?.length) as { id: number }
    await h.drop(list.id, h.keys(list.id)[0], 0)
    const said = h.toVm.flatMap((m) => JSON.parse(m) as unknown[][]).filter((e) => e[0] === 2 && e[2] === 15)
    expect(said.map((e) => (e[3] as unknown[]).length)).toEqual([3])
    await expect(h.dropOnto(list.id, null, h.keys(list.id)[0])).rejects.toThrow('has no dropField')
  })
})

describe('files brought to the person’s device', () => {
  const asked = async (tag: string, options: Partial<TestHostOptions> = {}) => {
    const h = await mounted('draws14', options)
    await h.press(tag)
    await h.tick(7000)
    return { said: h.prop('said', 'text'), brought: h.brought, opened: h.opened }
  }

  it('are asked for by their address, one or several of a folder', async () => {
    expect(await asked('open')).toEqual({
      said: 'true',
      brought: [{ url: 'iii://demo/week/plan.pdf', as: 'open=app' }],
      opened: [],
    })
    expect((await asked('as')).brought).toEqual([{ url: 'iii://demo/week/plan%3F.pdf', as: 'save=as' }])
    expect((await asked('several')).brought).toEqual([
      { url: 'iii://demo/week/', as: 'save=downloads', files: ['a.pdf', 'b.pdf'] },
    ])
  })

  it('by nothing else', async () => {
    for (const tag of ['none', 'elsewhere', 'as-several', 'file-of-files', 'whole-folder']) {
      const { said, brought } = await asked(tag)
      expect(said, tag).toMatch(/^invalid: /)
      expect(brought).toEqual([])
    }
  })

  it('only after a touch, and not by an app that doesn’t draw 14', async () => {
    expect((await asked('late')).said).toMatch(/^forbidden: /)
    expect((await asked('open', { catalog: 12 })).said).toBe(
      'unsupported: iii.openUrl that brings a file is catalogue 14, this iii app draws 12',
    )
  })
})

describe('an iii app that draws 14 before 13', () => {
  it('says so, and is asked with drawsCatalog', async () => {
    const draws = (o: Partial<TestHostOptions>) => mounted('draws14', o).then((h) => h.prop('draws', 'text'))
    expect(await draws({ catalog: 9 })).toBe('9 yes, 12 no, 13 no, 14 no')
    expect(await draws({ catalog: 12, env: { draws: [14] } })).toBe('9 yes, 12 yes, 13 no, 14 yes')
    expect(await draws({ catalog: 14 })).toBe('9 yes, 12 yes, 13 yes, 14 yes')
  })

  it('is no reason to warn an app that asked, as an app without 14 is', async () => {
    const said = async (o: Partial<TestHostOptions>) => warned(await mounted('asks14', o))
    expect(await said({ catalog: 12, env: { draws: [14] } })).toEqual([])
    expect(await said({ catalog: 14 })).toEqual([])
    for (const o of [{ catalog: 12 }, { catalog: 12, env: { draws: [13] } }]) {
      expect(await said(o)).toEqual([expect.stringMatching(/^native-ui: List\.follow is catalogue 14, /)])
    }
  })

  it('has its requests', async () => {
    const press = async (o: Partial<TestHostOptions>) => {
      const h = await mounted('draws14', o)
      await h.press('reveal')
      return h.prop('said', 'text')
    }
    expect(await press({ catalog: 12, env: { draws: [14] } })).toBe('true')
    expect(await press({ catalog: 12 })).toMatch(/^unsupported: /)
  })

  it('opens an app that does without 13, and no other', async () => {
    const h = await rows({ catalog: 12, env: { draws: [14] } })
    expect(h.ready).toMatchObject({ catalog: 14, without: [13] })
    for (const options of [{ catalog: 12 }, { catalog: 13 }, { catalog: 11, env: { draws: [14] } }]) {
      const failure = createTestHost({ bundle: await fixture('../../conformance/apps/catalog14-rows'), ...options })
      await expect(failure).rejects.toThrow(/needs catalog 14; this host renders 1[123]/)
    }
  })

  it('goes by one rule, and an app that is out already by the number alone', () => {
    const cases: { app: { catalog: number; draws?: number[] }; bundle: { catalog?: number }; missing: number[] }[] =
      json('vectors/opens.json')
    for (const c of cases) {
      expect(missing(c.app, c.bundle)).toEqual(c.missing)
      // It knows neither draws nor without: what it opens, the rule opens too.
      const published = (c.bundle.catalog ?? 1) <= c.app.catalog
      if (published) expect(c.missing).toEqual([])
      if (!c.app.draws) expect(c.missing.length === 0).toBe(published)
    }
  })

  it('and an app that says what it does without is warned when it does use it', async () => {
    const h = await mounted('without')
    expect(warned(h)).toEqual(['native-ui: FileFace is catalogue 12, and this app says that it does without it'])
  })
})
