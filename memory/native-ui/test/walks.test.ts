/**
 * Two people on the same memories, at random: words begun, saved, left and taken back here, and everything a memory
 * goes through elsewhere, told by its event or found after an outage, with a few sentences told again and again. After
 * each walk every word that was begun is in one row, of the memory it was begun for or of one that is not told any
 * more; no Save went over another; and each list has what is told, once. `WALKS=3000` for others, `FROM=43 WALKS=1` for one,
 * `NIGHTLY=1` with the nightly pass among them.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import { type Json, memoryOf, NOW, SHOP, SITE, YOU } from './data'
import { answersOf, app, elsewhere, gate, read, shown, type World, world } from './fake'

const WALKS = Number(process.env.WALKS ?? 0)
const FROM = Number(process.env.FROM ?? 1)
/** With another memory that takes the place of one now and then, as the nightly pass writes it. */
const NIGHTLY = process.env.NIGHTLY === '1'
const STEPS = 14
const BANKS = [SHOP, SITE, YOU]
const PLACES: Record<string, string> = { 'acme/shop': SHOP, 'acme/site': SITE }
/** What is said again and again. */
const SAID = [
  'Releases leave on Fridays.',
  'The freeze starts at five.',
  'Mira owns billing now.',
  'Lunch is at noon.',
  'Backups run each night.',
]

/** The same numbers for the same seed. */
function dice(seed: number): (n: number) => number {
  let a = seed * 0x9e3779b9
  return (n) => {
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * n)
  }
}

interface Draft {
  text: string
  /** The record they were begun for, as that went since; and the day that was learnt. */
  at: string
  first: number
  /** The worker has these: they are saved, whenever its answer comes. */
  saved?: string
  /** The memory said these very words for a while: seen then, they were nothing to keep. */
  said?: string
  /** Every key it had since; whether another memory had one of them, or it was told in two places. */
  had: string[]
  over?: boolean
}

async function walk(seed: number, nightly = NIGHTLY): Promise<void> {
  const roll = dice(seed)
  const one = <T>(of: readonly T[]): T => of[roll(of.length)]
  const did: string[] = []
  let undo = false
  /** What each toast that is still there does as it is tapped. */
  const taps: ((undo: boolean) => void)[] = []
  let slow = null as ReturnType<typeof gate> | null
  /** Somebody else is writing: nothing holds that. */
  let other = false
  const w: World = world({ rules: {}, wait: (fn) => (fn === 'memory::correct' && !other ? slow?.hold : undefined) })
  w.records = Object.fromEntries(Object.keys(w.records).map((bank) => [bank, [] as Json[]]))
  const seeded = (bank: string, id: string, text: string, i: number) => {
    const at = NOW - (i + 2) * 3_600_000
    const m = memoryOf(id, text, { created_at: at, updated_at: at, stated_at: at })
    w.records[bank].push(m)
    w.revisions[`${bank}/${id}@${m.revision}`] = structuredClone(m)
  }
  SAID.slice(0, 4).forEach((text, i) => {
    seeded(i === 3 ? SITE : SHOP, `m${i}`, text, i)
  })
  const record = (key: string): Json | undefined => {
    const [bank, id] = key.split('/')
    return w.records[bank]?.find((m) => m.id === id)
  }
  const live = () =>
    BANKS.flatMap((bank) => w.records[bank].flatMap((m) => (m.invalid_at === undefined ? [`${bank}/${m.id}`] : [])))

  let drafts: Draft[] = []
  /** The day of each record, and the keys that are another memory's, which the app may not have read. */
  const days = new Map(live().map((key) => [key, record(key)?.created_at]))
  const others = new Set<string>()
  /** Where a record went, by its revision as it left. */
  const ways = new Map<string, string>()
  /** Where the one that the app shows under a key is by now, seen or not. */
  const by = (key: string): string => {
    let at = key
    for (let way = ways.get(`${at} ${record(at)?.revision}`); way; way = ways.get(`${at} ${record(at)?.revision}`))
      at = way
    return at
  }
  const saying = () => {
    const all = live().map((key) => record(key))
    for (const d of drafts) if (all.some((m) => m?.text === d.text && m.created_at === d.first)) d.said = d.text
  }
  const wrong: string[] = []
  /** What was taken back last can be taken back once. */
  let last: Json[] | null = null
  w.wrote = (fn, p, answer) => {
    const bring = (from: string, to: string) => {
      ways.set(`${from} ${record(from)?.revision}`, to)
      for (const d of drafts) {
        if (d.at !== from) continue
        d.at = to
        d.had.push(to)
      }
    }
    const wrote = (bank: string, ...all: unknown[]) =>
      (all as Json[]).map((m) => ({
        bank,
        id: m.id,
        revision: m.revision,
        ...(m.revision ? { to: Number(m.revision) - 1 } : {}),
      }))
    // One that another took the place of is still where it was, for the words begun for it.
    if (fn === 'memory::correct' && answer.corrected && p.keep_count) {
      const [now, old] = [answer.memory as Json, answer.superseded as Json]
      const saved = p.reason === 'x' ? undefined : drafts.find((d) => d.text === p.text)
      if (saved && saved.first !== old.created_at)
        wrong.push(`“${saved.text}”, begun for ${saved.at}, went over ${p.bank}/${old.id}`)
      if (saved) saved.saved = saved.text
      bring(`${p.bank}/${old.id}`, `${p.bank}/${now.id}`)
      last = wrote(String(p.bank), now, old)
    }
    if (fn === 'memory::move' && answer.moved) {
      bring(`${p.from}/${p.id}`, `${p.to}/${p.id}`)
      last = [...wrote(String(p.from), answer.left), ...wrote(String(p.to), answer.memory)]
    }
    if (fn === 'memory::delete') last = wrote(String(p.bank), answer.memory)
    if (fn === 'memory::restore' && answer.restored) {
      const all = (p.memories as Json[]).map((r) => `${r.bank}/${r.id}`)
      const back = (first: unknown) =>
        all.find((key) => record(key)?.invalid_at === undefined && record(key)?.created_at === first)
      for (const from of all) {
        const { invalid_at, created_at } = record(from) as Json
        const to = back(created_at)
        if (invalid_at !== undefined && to) bring(from, to)
      }
      // One that came under a key another one had gives it back.
      for (const d of drafts) if (all.includes(d.at)) d.at = back(d.first) ?? d.at
      last = null
    }
    saying()
    for (const d of drafts) {
      d.over ||= d.had.some((key) => (record(key)?.created_at ?? d.first) !== d.first)
      d.over ||= live().filter((key) => record(key)?.created_at === d.first).length > 1
    }
    for (const key of days.keys()) if (record(key)?.created_at !== days.get(key)) others.add(key)
    for (const bank of BANKS) for (const m of w.records[bank]) days.set(`${bank}/${m.id}`, m.created_at)
  }

  const host: TestHost = await app(w, {
    ui: { toast: () => undo || new Promise((tap) => taps.push(tap)) },
    env: { windowClass: 'wide', width: 1368, height: 900 },
  } as never)
  const rows = () => (shown(host, 'table') ? (host.items('table') as { key: string; cells: unknown[] }[]) : [])
  const keysOf = (tag: string): string[] => {
    const out: string[] = []
    const go = (node: ReturnType<TestHost['find']>) => {
      const t = node.props?.testTag
      if (typeof t === 'string' && t.startsWith(tag)) out.push(t.slice(tag.length))
      for (const all of Object.values(node.slots ?? {})) for (const child of all) go(child)
    }
    go(host.find('found'))
    return out
  }
  const able = (tag: string) =>
    shown(host, tag) && host.prop(tag, 'enabled') !== false && host.prop(tag, 'visible') !== false
  const picked = () => (shown(host, 'table') ? (host.prop('table', 'selected') as string | undefined) : undefined)
  const editing = (): Draft | undefined =>
    shown(host, 'draft') ? drafts.find((d) => d.text === host.prop('draft', 'value')) : undefined
  let words = 0

  const theirs = async (fn: string, payload: Json) => {
    const quiet = roll(3) === 0
    did.push(`${quiet ? 'unseen' : 'theirs'} ${fn.slice(8)} ${JSON.stringify(payload)}`)
    host.clock += 1000
    if (quiet) return void w.wrote?.(fn, payload, structuredClone(answersOf(w)[fn](payload, host)) as Json)
    // What it says is made before the app hears of it.
    other = true
    const answer = await elsewhere(host, w, fn, payload)
    other = false
    w.wrote?.(fn, payload, answer)
    await host.tick(200)
  }
  const at = (key: string): Json => {
    const [bank, id] = key.split('/')
    return { bank, id, expected_memory: { revision: record(key)?.revision } }
  }
  const acts: [weight: number, act: () => Promise<unknown>][] = [
    [
      4,
      async () => {
        if (!rows().length) return
        const { key } = one(rows())
        did.push(`select ${key}`)
        await host.select('table', key)
      },
    ],
    [
      6,
      async () => {
        const key = picked()
        if (!key || others.has(key) || !able(`change:${key}`)) return
        await host.press(`change:${key}`)
        if (!shown(host, 'draft')) return
        const said = one(SAID.filter((text) => text !== host.prop('draft', 'value')))
        const text = roll(4) === 0 && !drafts.some((d) => d.text === said) ? said : `Words ${++words}.`
        did.push(`begin ${key} “${text}”`)
        await host.type('draft', text)
        drafts.push({ text, had: [key], at: by(key), first: Number(record(by(key))?.created_at) })
      },
    ],
    [
      5,
      async () => {
        const d = editing()
        if (!d || !able('save')) return
        if (roll(3) === 0) slow ??= gate()
        did.push(`save “${d.text}” of ${d.at}${slow ? ', slow' : ''}`)
        await host.press('save')
      },
    ],
    [
      1,
      async () => {
        const d = editing()
        if (!d || !able('leave')) return
        did.push(`leave “${d.text}”`)
        await host.press('leave')
        drafts = drafts.filter((x) => x !== d)
      },
    ],
    [
      1,
      async () => {
        const d = editing()
        if (!d) return
        const more = `Words ${++words}.`
        did.push(`type “${more}” over “${d.text}”`)
        d.text = more
        await host.type('draft', more)
      },
    ],
    [
      3,
      async () => {
        const d = editing()
        if (!d || !able('mine')) return
        const [title, text] = read(host, 'meanwhile')
        if (title.startsWith('IT WAS REPLACED')) {
          const bank = PLACES[read(host, 'pane-where')[0].split(' · ')[0]]
          const to = live().find((key) => key.startsWith(bank) && record(key)?.text === text)
          if (!to) return void wrong.push(`“${text}” is told by nobody`)
          Object.assign(d, { at: to, first: Number(record(to)?.created_at) })
        }
        did.push(`mine “${d.text}” now of ${d.at}`)
        await host.press('mine')
        saying()
      },
    ],
    [
      2,
      async () => {
        const key = picked()
        if (!key || !shown(host, 'told') || editing()) return
        const bank = one([
          [SHOP, 'acme/shop'],
          [SITE, 'acme/site'],
        ])
        await host.select('told', 'where')
        if (!able(`pick:${bank[1]}`)) return
        did.push(`move ${key} to ${bank[0]}`)
        await host.press(`pick:${bank[1]}`)
      },
    ],
    [
      1,
      async () => {
        const key = picked()
        if (!key || !able(`forget:${key}`)) return
        did.push(`forget ${key}`)
        await host.press(`forget:${key}`)
      },
    ],
    [
      4,
      async () => {
        const all = rows().filter((r) => r.cells.includes('not saved'))
        if (!all.length) return
        const { key } = one(all)
        did.push(`to the words of ${key}`)
        await host.select('table', key)
        if (!editing()) wrong.push(`${key} is marked, and has no words`)
      },
    ],
    [
      2,
      async () => {
        const to = one(['all', 'gone'])
        did.push(`show ${to}`)
        await host.press(`show:${to}`)
      },
    ],
    [
      2,
      async () => {
        undo = !undo
        did.push(`undo ${undo}`)
      },
    ],
    [
      2,
      async () => {
        did.push('late undo')
        taps.pop()?.(true)
      },
    ],
    [
      3,
      async () => {
        if (!live().length) return
        const key = one(live())
        await theirs('memory::correct', { ...at(key), text: one(SAID), reason: 'x', keep_count: true })
      },
    ],
    [3, async () => live().length && theirs('memory::delete', { bank: BANKS[0], ...at(one(live())) })],
    [
      3,
      async () => {
        if (!live().length) return
        const key = one(live())
        const [from] = key.split('/')
        const { bank: _, ...more } = at(key)
        await theirs('memory::move', { ...more, from, to: one(BANKS.filter((b) => b !== from)) })
      },
    ],
    [
      4,
      async () => {
        const [bank, text] = [one(BANKS), one(SAID)]
        // What was given other words is not told again by itself.
        if (w.records[bank].some((m) => m.text === text && m.superseded_by !== undefined)) return
        await theirs('memory::save', { bank, text })
      },
    ],
    [1, async () => live().length && theirs('memory::update', { ...at(one(live())), pinned: roll(2) === 0 })],
    [2, async () => last && theirs('memory::restore', { memories: last })],
    [
      2,
      async () => {
        did.push('answer')
        slow?.open()
        slow = null
      },
    ],
    [2, async () => outage()],
  ]
  if (nightly) {
    acts.push([
      4,
      async () => {
        const free = live().filter((key) => !record(key)?.pinned)
        if (free.length) await theirs('memory::correct', { ...at(one(free)), text: one(SAID), reason: 'x' })
      },
    ])
  }
  const outage = async () => {
    did.push('outage')
    others.clear()
    await host.env({ online: false })
    await host.env({ online: true })
  }
  const all = acts.flatMap(([weight, act]) => Array.from({ length: weight }, () => act))

  const check = async () => {
    // What was saved is not a draft any more, nor what the memory says by now.
    drafts = drafts.filter((d) => d.saved !== d.text)
    const found = new Map<string, string>()
    if (!shown(host, 'show:all')) {
      expect([live(), drafts.filter((d) => d.said !== d.text)]).toEqual([[], []])
      return
    }
    for (const view of ['all', 'gone']) {
      await host.press(`show:${view}`)
      await host.tick(200)
      const keys = rows().map((r) => r.key)
      if (view === 'all') expect(keys.sort()).toEqual(live().sort())
      // What is told nowhere is there to be brought back.
      const days = new Set(live().map((key) => record(key)?.created_at))
      const over = BANKS.flatMap((bank) =>
        w.records[bank].flatMap((m) =>
          m.invalid_at === undefined || days.has(m.created_at) ? [] : [`${bank}/${m.id}`],
        ),
      )
      if (view === 'gone') expect(keys).toEqual(expect.arrayContaining(over))
      for (const { key, cells } of rows()) {
        if (!cells.includes('not saved')) continue
        await host.select('table', key)
        await host.tick(10)
        const text = String(host.prop('draft', 'value'))
        expect(found.has(text)).toBe(false)
        found.set(text, view === 'all' ? key : 'gone')
      }
    }
    drafts = drafts.filter((d) => d.said !== d.text || found.has(d.text))
    expect([...found.keys()].sort()).toEqual(drafts.map((d) => d.text).sort())
    for (const d of drafts) {
      const where = found.get(d.text)
      // The one there is of that day; told again where it had been, there are two, and either is right.
      const alike = live().filter((key) => record(key)?.created_at === d.first)
      // It is not told any more, or what was left under its key was written over before that was read; and two that
      // became one have words of their own each, so one of them has none.
      const gone = !alike.includes(d.at) || d.over || drafts.some((x) => x !== d && x.first === d.first)
      if (where !== 'gone' || !gone) expect([d.text, alike]).toEqual([d.text, expect.arrayContaining([where])])
    }
    expect(keysOf('row:').sort()).toEqual(live().sort())
    for (const key of live()) expect([key, read(host, `row:${key}`)[0]]).toEqual([key, record(key)?.text])
  }

  try {
    await host.mount('root')
    await host.mount('find')
    await host.tick(10)
    for (let i = 0; i < STEPS; i++) {
      await one(all)()
      await host.tick(roll(3) === 0 ? 10 : 700)
      expect(wrong).toEqual([])
    }
    did.push('the end')
    slow?.open()
    slow = null
    undo = false
    await host.tick(700)
    await outage()
    await host.tick(700)
    await check()
    expect([host.exceptions, host.violations]).toEqual([[], []])
  } catch (e) {
    ;(e as Error).message += `\nwalk ${seed}:\n  ${did.join('\n  ')}\n${JSON.stringify(drafts)}`
    throw e
  } finally {
    host.dispose()
  }
}

/** Walks that lost words, or showed them over another memory, while the app went by the worker's keys. */
const LOST = [
  43, 101, 178, 187, 298, 304, 336, 364, 400, 421, 450, 471, 559, 602, 628, 644, 673, 727, 749, 787, 791, 815, 861, 920,
  966, 1008, 1013, 1029, 1173, 1191,
]
/** The same, where another memory takes the place of one: what it took the place of was in no list any more. */
const OVER = [50011, 70185]
it('what another memory took the place of is under “Gone”, whatever the person did with the words', async () => {
  for (const seed of OVER) await walk(seed, true)
})
const seeds = WALKS ? Array.from({ length: WALKS }, (_, i) => FROM + i) : LOST
/** So many in one test: each has the time of a few. */
const PART = 10
const parts = Array.from({ length: Math.ceil(seeds.length / PART) }, (_, i) => seeds.slice(i * PART, (i + 1) * PART))
it.each(parts)('the words are with their memory, walk %i and more', async (...some) => {
  for (const seed of some) await walk(seed)
}, 60_000)
