/** The iii-cloud worker of the tests: what it answers from a made-up iii cloud (world.ts), and nothing real behind it. */

import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { afterEach, expect, inject } from 'vitest'
import { changesOf, fileOf } from './history'
import { golden, misfits } from './schemas'
import { valuesOf } from './values'
import { answer, type Json, NOW, status, type World } from './world'

export interface Worker {
  cloud: World
  status: Json
  /** Another answer of a function, or of a new one; a throw is its refusal. Read at each call. */
  more: Record<string, (payload: Json, host: TestHost) => unknown>
  /** Functions this worker is too old to have. */
  without: Set<string>
  /** The answer is lost, once: the change happened. */
  lost: Set<string>
}

/** What `secret::provide` answers: never the value. */
export const provided = (more: Json = {}): Json => ({
  id: 'ask-1',
  name: 'CHAT_WEBHOOK_SECRET',
  environment_id: 'supp-prod',
  description: '',
  asked_at: new Date(NOW).toISOString(),
  mode: 'ask',
  state: 'set',
  cloud: 'set',
  local: 'skipped',
  local_skipped: 'no_run_here',
  ...more,
})

export const worker = (cloud: World, more: Partial<Worker> = {}): Worker => ({
  cloud,
  status: status(),
  more: {},
  without: new Set(['iii-cloud::logs::said', 'iii-cloud::handoffs']),
  lost: new Set(),
  ...more,
})

/** What was asked or answered in a shape the worker doesn't have. */
const wrong: string[] = []
afterEach(() => {
  expect([...new Set(wrong.splice(0))]).toEqual([])
})

/** An export's link, and what a resource holds: all of `data` but what it is made of. */
const PERSONS_DATA =
  /\/resources\/[^/]+\/(exports\/[^/]+\/download|data\/(?!(session|tables|table|topics|topic)$)[^/]+)/
export const FOLD = { windowClass: 'wide', width: 851, height: 900 } as const
/** A phone on its side: as wide as a fold, and as low as nothing else. */
export const TURNED = { windowClass: 'wide', width: 844, height: 390 } as const
export const PHONE = { windowClass: 'compact', width: 390, height: 844, timeZone: 'America/Sao_Paulo' } as const
export const DESK = { windowClass: 'wide', width: 1440, height: 900 } as const
interface Drawn {
  type: string
  props?: Json
  slots?: Record<string, Drawn[]>
}
/**
 * What takes the room of all that stands after it, on Android: a Column in a
 * row, without a weight or a width, whose own children stretch, is as wide as
 * the row lets it be; and a Row that stretches, without a height or a weight,
 * is as tall as the page has left, unless it is in something that scrolls.
 * A line across that stands in a row is a wall.
 */
const SCROLLS = new Set(['Scroll', 'List', 'Grid', 'Sheet'])
export function greedy(host: TestHost): string[] {
  const out: string[] = []
  const walk = (n: Drawn, ends = true) => {
    const kids = Object.values(n.slots ?? {})
      .flat()
      .filter((c) => c.props?.visible !== false)
    if (n.type === 'Row' && !n.props?.wrap)
      for (const c of kids.slice(0, -1)) {
        const p = c.props ?? {}
        if (c.type !== 'Column' || p.weight || p.width || (p.align && p.align !== 'stretch')) continue
        out.push(JSON.stringify(c).slice(0, 300))
      }
    if (n.type === 'Row')
      for (const c of kids)
        if (c.type === 'Divider' && !c.props?.vertical && !c.props?.weight && !c.props?.width)
          out.push(`a line across in ${JSON.stringify(n).slice(0, 300)}`)
    if (n.type === 'Row' && n.props?.align === 'stretch' && ends && !n.props.height && !n.props.weight)
      out.push(JSON.stringify(n).slice(0, 300))
    const scrolls = SCROLLS.has(n.type) && n.props?.axis !== 'horizontal'
    for (const c of kids) walk(c, c.props?.height ? true : ends && !scrolls)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root)
  return out
}

/**
 * What takes all the width that is left on an iPhone and an iPad, and has something beside it: a Row that wraps is as
 * wide there as what it is offered, and so is what holds one and is as wide as what is in it. What stands after it
 * lands past the end, and the page is as wide as both. With a weight it has what the others leave. In a Row that wraps
 * itself each is as wide as what is in it there, also what asks for the whole width: it is narrower than the page.
 */
export function crowded(host: TestHost): string[] {
  const out: string[] = []
  const shown = (n: Drawn, slot?: string) =>
    (slot ? (n.slots?.[slot] ?? []) : Object.values(n.slots ?? {}).flat()).filter((c) => c.props?.visible !== false)
  const isWide = (n: Drawn): boolean => {
    const { weight, width, wrap } = n.props ?? {}
    if (weight || width || !HOLDS.has(n.type)) return false
    return n.type === 'Row' && wrap ? true : shown(n).some(isWide)
  }
  const isWhole = (n: Drawn): boolean =>
    n.props?.width === -1 || (HOLDS.has(n.type) && !n.props?.width && shown(n).some(isWhole))
  const walk = (n: Drawn) => {
    if (n.type === 'Row' && n.props?.wrap)
      for (const c of shown(n))
        if (isWhole(c)) out.push(`${JSON.stringify(wordsOf(c)).slice(0, 200)} of the whole width in a Row that wraps`)
    const beside = n.type === 'Row' && !n.props?.wrap ? shown(n) : []
    if (beside.length > 1)
      for (const c of beside) if (isWide(c)) out.push(`${c.type} ${JSON.stringify(wordsOf(c)).slice(0, 200)} in a Row`)
    // What a row of a list has at its ends stands beside its name.
    if (n.type === 'ListRow')
      for (const slot of ['leading', 'trailing'])
        for (const c of shown(n, slot)) if (isWide(c)) out.push(`${JSON.stringify(wordsOf(c))} in a ListRow`)
    for (const c of shown(n)) walk(c)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root)
  return [...new Set(out)]
}
const HOLDS = new Set(['Row', 'Column', 'Box', 'Card'])
const wordsOf = (n: Drawn): string[] => [
  ...[n.props?.text ?? n.props?.title].filter((x) => typeof x === 'string'),
  ...Object.values(n.slots ?? {})
    .flat()
    .flatMap(wordsOf),
]

/** How wide a letter is at twice the text, on a phone: about, by the size of the role it is said in. */
const LETTER: Record<string, number> = { codeSmall: 13, micro: 12, code: 15.5, small: 13, smallStrong: 13.5 }
const TIMES: Record<string, number> = { time: 8, date: 6, short: 6, dateTime: 16 }
/** Names people gave, in a column as narrow as what is drawn in it. */
const GIVEN = new Set(['staging'])
/**
 * Words in a width of their own that twice the text doesn't leave whole: the
 * host tells no page how large its text is, so what a phone shows in a column
 * has to hold there too. A name somebody gave may be cut: only what we say.
 */
export function tight(host: TestHost): string[] {
  const out: string[] = []
  const walk = (n: Drawn, wide = 0) => {
    const p = n.props ?? {}
    if (p.visible === false) return
    const own = typeof p.width === 'number' && p.width > 0 ? p.width : p.width || p.weight ? 0 : wide
    if (own && (n.type === 'Text' || n.type === 'Timestamp')) {
      const text = String(p.text ?? '')
      // A word alone goes on in the next line, broken: it is still all there.
      const lines = Number(p.maxLines ?? 9)
      const longest = Math.min(
        lines === 1 ? 999 : Math.max(0, ...text.split(/\s/).map((x) => x.length)),
        Math.ceil(text.length / lines),
      )
      const letters = n.type === 'Timestamp' ? (TIMES[String(p.style)] ?? 8) : longest
      const need = letters * (LETTER[String(p.role)] ?? 15)
      if (need > own && !GIVEN.has(text)) out.push(`${text || p.style} in ${own}`)
    }
    for (const c of Object.values(n.slots ?? {}).flat()) walk(c, own)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root)
  return [...new Set(out)]
}

/**
 * What was meant to stand under something that scrolls and stands beside it, for both are straight in a row: it has
 * no width of its own there, and takes the page's. And the other way round: what a line down the page parts stands
 * beside it, and in a column it is under it.
 */
export function aside(host: TestHost): string[] {
  const out: string[] = []
  const walk = (n: Drawn) => {
    const kids = Object.values(n.slots ?? {})
      .flat()
      .filter((c) => c.props?.visible !== false)
    if (n.type === 'Row' && kids.some((c) => c.type === 'Scroll'))
      for (const c of kids)
        if (!c.props?.weight && !c.props?.width && !c.props?.vertical) out.push(JSON.stringify(c).slice(0, 300))
    if (n.type !== 'Row' && kids.some((c) => c.type === 'Divider' && c.props?.vertical))
      out.push(`a line down the page in ${JSON.stringify(n).slice(0, 300)}`)
    kids.forEach(walk)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root)
  return out
}

/** Charts whose name doesn't say what they show: a screen reader would say `Chart, 12 points`. */
export const nameless = (host: TestHost): string[] =>
  host
    .findAll({ type: 'Chart' })
    .map((n) => String(n.props?.a11yLabel ?? 'no name'))
    .filter((name) => !/\d|not (known|read)|aren’t|none/.test(name))

/** Every size a page can be turned into, and back to the first. */
const ROOMS = [FOLD, DESK, TURNED, FOLD, PHONE, DESK, PHONE, TURNED, PHONE] as const
/** Through every size: what is read there is said to be the same as before. */
export async function throughEvery(host: TestHost, read: () => unknown): Promise<void> {
  const before = read()
  for (const room of ROOMS) {
    await host.env(room)
    await host.tick(100)
    expect(read(), JSON.stringify(room)).toEqual(before)
  }
}

export async function app(w: Worker, { env, ...options }: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const answers: Record<string, (payload: Json, host: TestHost) => unknown> = {
    // What it says it has is what it has, unless a test says otherwise.
    'iii-cloud::status': () => ({ can: Object.keys(answers).filter((fn) => !w.without.has(fn)), ...w.status }),
    'iii-cloud::api': (p, on) => {
      w.cloud.passed = on.clock - (options.now ?? NOW)
      if (p.method !== 'GET') throw new HostError('PERSON_ONLY', 'iii-cloud::api only reads')
      return answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as Json)
    },
    'iii-cloud::api::write': (p) => answer(w.cloud, String(p.method), String(p.path), {}, p.idempotency_key, p.body),
    'iii-cloud::handoffs': () => ({ handoffs: [] }),
    // A version that failed is worked on in a chat the person opens; the rest start their own.
    'iii-cloud::handoff': (p) => ({
      id: 'hand-1',
      marker: '[iii-cloud hand-off hand1]',
      delivered: p.kind !== 'deploy_fix',
      session_id: p.kind === 'deploy_fix' ? null : 'session-1',
      ...(p.reach === 'production' ? { reach: 'prepare', confirm: 'w1' } : p.reach ? { reach: p.reach } : {}),
    }),
    'iii-cloud::handoff::reach': confirms(),
    'iii-cloud::logs::said': () => ({ read: 0, whole: { problems: true, others: true }, groups: [] }),
    'iii-cloud::clone': (p) => {
      if (!p.repository) throw new HostError('invalid', 'missing field `repository`')
      return { path: `/home/ana/work/${String(p.repository).split('/').pop()}` }
    },
    // For an environment that isn't in use: no `.env` here is its.
    'iii-cloud::secret::provide': (p) => provided({ name: p.name, environment_id: p.environment_id }),
    'iii-cloud::promote': (p) => ({
      number: 31,
      url: 'https://github.com/acme/shop/pull/31',
      title: 'Promote staging to production: 5 commits',
      head: p.commit ? `iii-cloud/promote-${p.commit}` : 'staging',
      base: 'main',
      created: true,
    }),
    'iii-cloud::version::changes': (p) => {
      const env = String(p.environment_id)
      return changesOf(env, w.cloud.deployments[env] ?? [], p.from, p.to)
    },
    'iii-cloud::version::file': (p) => fileOf(String(p.environment_id), String(p.path), p.from, p.to),
    'iii-cloud::values': (p) => valuesOf(String(p.environment_id)),
    'iii-cloud::connect': () => w.status.connection,
    'iii-cloud::stream::follow': (p) => ({ follow_id: p.follow_id }),
    'iii-cloud::stream::unfollow': () => ({ closed: true }),
  }
  for (const fn of Object.keys(w.more)) answers[fn] ??= () => ({})
  const calls = Object.fromEntries(
    Object.entries(answers)
      .filter(([fn]) => !w.without.has(fn))
      .map(([fn, say]) => [
        fn,
        (payload: unknown, host: TestHost) => {
          const schema = golden(fn)
          const sent = JSON.parse(JSON.stringify(payload ?? {}))
          if (schema) wrong.push(...misfits(sent, schema.request_schema, true).map((m) => `${fn} is asked: ${m}`))
          // As the worker does: an agent reads here too, so what people keep is not for this function.
          if (fn === 'iii-cloud::api' && PERSONS_DATA.test(String(sent.path))) {
            wrong.push(`${fn} is asked for people’s data: ${sent.path}`)
            throw new HostError('PERSONS_DATA', 'A person opens it on the iii cloud screen.')
          }
          const said = (w.more[fn] ?? say)(payload as Json, host)
          if (w.lost.delete(fn)) throw new HostError('timeout', 'The engine didn’t answer in time')
          if (said instanceof Promise) return said
          const out = JSON.parse(JSON.stringify(said))
          if (schema) wrong.push(...misfits(out, schema.response_schema, false).map((m) => `${fn} answers: ${m}`))
          return out
        },
      ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'iii-cloud',
    now: NOW,
    ...options,
    env: { ...PHONE, ...env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** Production takes two calls: the first only answers with a word, and the second brings it back. */
export const confirms =
  (second: (p: Json) => Json = () => ({})) =>
  (p: Json): Json => {
    const says = { handoff_id: p.handoff_id, reach: p.reach, told: true }
    if (p.reach !== 'production') return says
    if (!p.confirm) return { ...says, reach: 'prepare', told: false, confirm: 'w1' }
    if (p.confirm !== 'w1') throw new HostError('CONFIRM_AGAIN', 'That took too long, or this hand-off changed.')
    return { ...says, ...second(p) }
  }

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'badge']) {
      const value = node.props?.[name]
      // The "i" of a version is drawn with two blocks, under its number at times: a screen reader hears its label.
      const words = typeof value === 'string' ? value.replace(/(^|\n)[\s▃█]+$/, '') : ''
      if (words) out.push(words)
    }
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out
}

/** The calls of a function, newest last. */
export const called = (host: TestHost, fn: string): Json[] => sent(host, fn).map(({ device: _, ...rest }) => rest)
/** The same, with what the device says of itself. */
export const sent = (host: TestHost, fn: string): Json[] =>
  host.requests
    .filter((r) => r.method === 'call' && (r.args.fn ?? r.args.functionId) === fn)
    .map((r) => (r.args.payload ?? {}) as Json)
/** The paths read of iii cloud. */
export const paths = (host: TestHost): string[] => called(host, 'iii-cloud::api').map((p) => String(p.path))
/** The tags on screen, or in one part of it, that begin so, in order, without that beginning. */
export function tagged(host: TestHost, prefix: string, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    const tag = node.props?.testTag
    if (typeof tag === 'string' && tag.startsWith(prefix)) out.push(tag.slice(prefix.length))
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out
}

/** A finger that stays on something for so long. */
export async function hold(host: TestHost, tag: string, ms = 1000): Promise<void> {
  await host.hold(tag, ['start'])
  await host.tick(ms)
  // What it did may have taken the button away, with the finger still on it.
  if (host.findAll(tag).length) await host.hold(tag, ['release'])
  await host.tick(50)
}
