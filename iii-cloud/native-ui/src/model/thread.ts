/**
 * What was changed in a project, with what broke on the same thread: iii
 * cloud's own record of who did what (`/activity`), its versions, and the
 * requests of each environment, put in the order they happened. It says what
 * came after what, and how long after; never that one is why the other.
 */

import type { Act, Bars, Deployment, Env } from './api'
import { type Change, isUnseen, said as saidOf } from './config'
import {
  type Bad,
  badStretches,
  beganAt,
  isBad,
  isCounted,
  liveOf,
  loopingIn,
  looseBy,
  ownOf,
  type State,
  slice,
  sum,
} from './day'
import { type Known, troubleOf } from './needs'
import {
  and,
  capital,
  DAY,
  failedTitle,
  HOUR,
  lasting,
  MINUTE,
  many,
  OWNER_ASKED,
  shareText,
  speaksOfMoney,
  titleOf,
} from './words'

/** A version that went live, one on its way, one that didn't, settings, a value, off and on, workers again, anything else; and what broke. */
export type What = 'live' | 'coming' | 'failed' | 'settings' | 'value' | 'power' | 'restart' | 'other' | 'trouble'

/** `keys` are all of them together, and iii cloud is nobody. */
export interface Who {
  id: string
  name: string
}
export interface Event {
  id: string
  /** null: it goes on, and nobody knows since when. */
  at: number | null
  what: What
  title: string
  text: string | null
  who: Who | null
  /** The environment; null: the project itself. */
  env: string | null
  deployment: string | null
  /** The version of the settings it made. */
  version: number | null
  /** How a sentence calls it: `#57`, `new settings`. */
  name: string | null
  /** Of what broke: when it worked again; null: it didn't yet. */
  until: number | null
  /** Of what broke: each time a worker left, and what was changed right before. */
  times: readonly number[]
  after: { id: string; ms: number } | null
  /** It began at `at` or so much later, and a version went live in that time: which came first nobody can say. */
  loose: number
}
const BLANK = {
  text: null,
  who: null,
  deployment: null,
  version: null,
  name: null,
  until: null,
  times: [],
  after: null,
  loose: 0,
}

export const KEYS = 'keys'
const whoOf = (a: Act): Who | null =>
  a.by === 'key'
    ? { id: KEYS, name: `the key ${a.who}` }
    : a.by === 'person'
      ? { id: a.person ?? a.who, name: a.who }
      : null

// ── A line of the record ────────────────────────────────────────────────────

const numberIn = (text: string, form: RegExp): number | null => {
  const n = Number(form.exec(text)?.[1])
  return Number.isInteger(n) && n > 0 ? n : null
}
/** The version an entry about one is of. */
const versionOf = (a: Act): number | null =>
  numberIn(a.summary, /\bas deployment (\d+)/) ?? numberIn(a.summary, /\bdeployment (\d+)\b/i)

/** What only an owner of the team sees the whole of. */
const OWNERS = /^(team\.(plan|extra|suspend|resum|transfer)|usage|billing|trial)/

type Told = Pick<Event, 'what' | 'title'> & Partial<Event>
/** What an entry says, in this app's words where they are known and in iii cloud's where not; null: nothing a person did. */
export function told(a: Act, env: Env | undefined): Told | null {
  const by = whoOf(a)
  const [kind, does] = a.type.split('.')
  const bare = a.summary.replace(/\.$/, '')
  if (kind === 'deployment') {
    const n = versionOf(a)
    if (n === null) return null
    // Each stage of it has an entry: how it ended is the one that counts.
    if (does === 'finish') return { what: 'live', title: `#${n} went live`, name: `#${n}` }
    if (does === 'fail') return { what: 'failed', title: `#${n} didn’t go live` }
    if (does === 'cancel') return { what: 'other', title: `#${n} was stopped on its way` }
    return null
  }
  const set = /^Set the (secret|variable) (\S+) in /.exec(a.summary)
  if (set) return { what: 'value', title: `${set[2]} was set`, name: `a value for ${set[2]}` }
  if (kind === 'secret' || kind === 'variable') return { what: 'value', title: trimmed(bare, env) }
  const applied = numberIn(a.summary, /^Applied config version (\d+)\.$/)
  if (applied)
    return {
      what: 'settings',
      title: 'New settings',
      text: `Version ${applied}`,
      version: applied,
      name: 'new settings',
    }
  const back = /^Restored config version (\d+) as version (\d+)\.$/.exec(a.summary)
  if (back)
    return {
      what: 'settings',
      title: `Settings back to version ${back[1]}`,
      text: `As version ${back[2]}`,
      version: Number(back[2]),
      name: 'settings of before',
    }
  // A draft changes nothing until it is applied, and that has an entry of its own.
  if (kind === 'config') return null
  const name = env?.name ?? 'it'
  const hand = by ? 'By hand' : 'By iii cloud'
  switch (a.type) {
    case 'environment.stop':
    case 'environment.stopped':
      return { what: 'power', title: `Stopped ${name}`, text: hand, name: 'stop' }
    case 'environment.start':
    case 'environment.started':
      return { what: 'power', title: `Started ${name}`, text: hand, name: 'start' }
    case 'environment.stop_failed':
      return { what: 'failed', title: `${name} couldn’t be stopped` }
    case 'environment.start_failed':
      return { what: 'failed', title: `${name} couldn’t be started` }
  }
  const group = /^Restarted group (\S+) of /.exec(a.summary)
  if (group) return { what: 'restart', title: `Restarted ${group[1]}`, name: 'restart' }
  if (/^Restarted the engine of /.test(a.summary)) return { what: 'restart', title: 'Restarted iii', name: 'restart' }
  if (!bare || bare === a.type) return null
  if (OWNERS.test(a.type) || (kind === 'team' && /\bplan\b/i.test(bare)) || speaksOfMoney(bare))
    return { what: 'other', title: 'A change of the team’s', text: `${OWNER_ASKED}.` }
  return { what: 'other', title: trimmed(bare, env) }
}
/** One entry by itself, in a line: a version was sent, where the thread says how it ended. */
export function lineOf(a: Act, env: Env | undefined): string {
  const n = a.type === 'deployment.create' ? versionOf(a) : null
  // What it doesn't tell on the thread changed nothing by itself: iii cloud's own words.
  return n ? `Sent #${n}` : (told(a, env)?.title ?? trimmed(a.summary.replace(/\.$/, ''), env))
}
/** Without the environment at its end, which stands beside it, nor anybody's address. */
const trimmed = (text: string, env: Env | undefined): string => {
  const plain = text.replace(/[^\s@]+@[^\s@]+/g, 'somebody')
  const end = env && [' in ', ' of ', ' to ', ' from '].map((w) => `${w}${env.name}`).find((x) => plain.endsWith(x))
  return end ? plain.slice(0, -end.length) : plain
}

/** The job behind a click has an entry too, a little later: what the person did says both. */
const ECHO = 15 * MINUTE
const isEcho = (a: Act, all: readonly Act[]): boolean =>
  a.by === 'cloud' &&
  /^environment\.(stopped|started)$/.test(a.type) &&
  all.some(
    (x) =>
      x !== a &&
      x.environmentId === a.environmentId &&
      a.type.startsWith(x.type) &&
      x.type !== a.type &&
      a.at >= x.at &&
      a.at - x.at < ECHO,
  )

// ── A version ───────────────────────────────────────────────────────────────

function shipped(d: Deployment, all: readonly Deployment[], who: Who | null, env: Env): Event | null {
  const one = (what: What, title: string, text: string | null = titleOf(d, all)): Event => ({
    ...BLANK,
    id: d.id,
    at: d.finishedAt ?? d.createdAt,
    what,
    title,
    text,
    who,
    env: env.id,
    deployment: d.id,
    name: what === 'live' ? `#${d.number}` : null,
  })
  const n = `#${d.number}`
  switch (d.status) {
    case 'queued':
    case 'in_progress':
      return one('coming', `${n} is on its way`)
    case 'needs_action':
      return one('coming', `${n} waits for an answer`)
    case 'failed':
      return one('failed', `${n} didn’t go live`, failedTitle(d))
    case 'canceled':
      return one('other', `${n} was stopped on its way`)
    case 'replaced':
      // A newer one came before its turn: it never went anywhere.
      return null
    default:
      return one('live', `${n} went live`)
  }
}

// ── What broke ──────────────────────────────────────────────────────────────

/** What was changed so long before it began may have to do with it. */
const NEAR = 6 * HOUR
const CAUSES: ReadonlySet<What> = new Set(['live', 'settings', 'restart', 'power'])
/** `changes`: the newest first. `loose`: it may have begun so much later. */
function before(at: number, env: string, changes: readonly Event[], loose: number): Pick<Event, 'after' | 'loose'> {
  const mine = changes.filter((c) => c.env === env && CAUSES.has(c.what))
  const since = (c: Event) => at - (c.at as number)
  if (mine.some((c) => c.what === 'live' && since(c) <= 0 && since(c) > -loose)) return { after: null, loose }
  const last = mine.find((c) => since(c) >= (loose && 1) && since(c) <= NEAR)
  return { after: last ? { id: last.id, ms: since(last) } : null, loose: 0 }
}
/** Failing for real, and not a stray bad minute. */
const isMuch = (b: Bad): boolean => b.errors / Math.max(1, b.requests) >= 0.05

function broken(env: Env, known: Known, state: State, changes: readonly Event[]): Event[] {
  const bars = known.bars ?? env.bars
  const out: Event[] = []
  const now = ownOf(bars, liveOf(env)).bad
  if (state === 'failing') {
    const at = beganAt(bars, known.vitals, liveOf(env))
    const times =
      at === null ? [] : (known.vitals?.events ?? []).filter((e) => e.type !== 'scale' && e.at >= at).map((e) => e.at)
    const said = [
      times.length ? many(times.length, 'restart') : null,
      // Where nothing else is known the title says it already.
      now && (times.length || loopingIn(env).length || env.health?.status === 'down')
        ? shareText(now.errors, now.requests)
        : null,
    ].filter((x): x is string => !!x)
    out.push({
      ...BLANK,
      id: `trouble ${env.id}`,
      at,
      what: 'trouble',
      title: troubleOf(env, known),
      text: said.join(', ') || null,
      env: env.id,
      times,
      ...(at !== null && before(at, env.id, changes, looseBy(bars, at))),
    })
  }
  for (const bad of badStretches(bars)) {
    if (!isMuch(bad) || (now && bad.from === now.from)) continue
    out.push({
      ...BLANK,
      id: `trouble ${env.id} ${bad.from}`,
      at: bad.from,
      what: 'trouble',
      title: shareText(bad.errors, bad.requests).replace(/fails?$/, 'failed'),
      text: `For ${lasting(bad.to - bad.from)}`,
      env: env.id,
      until: bad.to,
      ...before(bad.from, env.id, changes, bars.every),
    })
  }
  return out
}

// ── The thread ──────────────────────────────────────────────────────────────

export interface Seen {
  envs: readonly Env[]
  acts: readonly Act[]
  /** How far back the record was read; null: to its beginning. */
  since: number | null
  known: (env: string) => Known
  state: (env: Env) => State
}
/** Values set one after the other are one change: a page of them saves each by itself. */
const TOGETHER = 10 * MINUTE

/** Everything there is to say, the newest first. */
export function threadOf(seen: Seen): Event[] {
  const byId = new Map(seen.envs.map((e) => [e.id, e]))
  // A version names who sent it by a number, or by a key: the record has their name.
  const names = new Map(seen.acts.flatMap((a) => (a.by === 'person' && a.person ? [[a.person, a.who] as const] : [])))
  const sent = new Map<string, Who | null>()
  for (const a of seen.acts)
    if (/^deployment\.(create|retry|rollback|redeploy)$/.test(a.type) && a.environmentId)
      sent.set(`${a.environmentId} ${versionOf(a)}`, whoOf(a))
  const changes: Event[] = []
  const listed = new Set<string>()
  for (const env of seen.envs) {
    const all = seen.known(env.id).deployments ?? [env.latest, env.current].filter((d): d is Deployment => d !== null)
    for (const d of new Map(all.map((x) => [x.id, x])).values()) {
      listed.add(`${env.id} ${d.number}`)
      const name = d.by ? names.get(d.by) : null
      const who = d.by && name ? { id: d.by, name } : d.byKey ? { id: KEYS, name: `the key ${d.byKey}` } : null
      const e = shipped(d, all, sent.get(`${env.id} ${d.number}`) ?? who, env)
      if (e && (seen.since === null || (e.at as number) >= seen.since)) changes.push(e)
    }
  }
  for (const a of seen.acts) {
    if (a.type.startsWith('deployment.') && listed.has(`${a.environmentId} ${versionOf(a)}`)) continue
    if (isEcho(a, seen.acts)) continue
    const say = told(a, a.environmentId ? byId.get(a.environmentId) : undefined)
    if (say) changes.push({ ...BLANK, id: a.id, at: a.at, who: whoOf(a), env: a.environmentId, ...say })
  }
  changes.sort((a, b) => (b.at as number) - (a.at as number))
  const joined = together(changes)
  const troubles = seen.envs.flatMap((e) => broken(e, seen.known(e.id), seen.state(e), joined))
  // What broke stands over what was changed right before it.
  const when = (e: Event) => e.at ?? Number.POSITIVE_INFINITY
  return [...troubles, ...joined].sort((a, b) => when(b) - when(a))
}
function together(changes: readonly Event[]): Event[] {
  const out: Event[] = []
  const names = new Map<Event, string[]>()
  for (const e of changes) {
    const last = out[out.length - 1]
    const mine = names.get(last)
    const name = / was set$/.test(e.title) && e.what === 'value' ? e.title.replace(/ was set$/, '') : null
    if (
      name &&
      mine &&
      last.env === e.env &&
      last.who?.id === e.who?.id &&
      (last.at as number) - (e.at as number) <= TOGETHER
    ) {
      if (!mine.includes(name)) mine.push(name)
      continue
    }
    const one = { ...e }
    out.push(one)
    if (name) names.set(one, [name])
  }
  for (const [e, all] of names)
    if (all.length > 1) {
      e.title = `${all.length} values were set`
      e.text = and([...all].reverse(), 3)
      e.name = 'new values'
    }
  return out
}

/** Those a person did, and all that broke: who did it doesn't make it less so. */
export const only = (all: readonly Event[], who: string | null): Event[] =>
  who === null ? [...all] : all.filter((e) => e.what === 'trouble' || e.who?.id === who)
/** Who changed something, the most first, and the keys after the people. */
export function peopleOf(all: readonly Event[]): { id: string; name: string; count: number; last: number }[] {
  const out = new Map<string, { id: string; name: string; count: number; last: number }>()
  for (const { who, at } of all) {
    if (!who || at === null) continue
    const one = out.get(who.id) ?? { id: who.id, name: who.id === KEYS ? 'Keys' : who.name, count: 0, last: at }
    out.set(who.id, { ...one, count: one.count + 1, last: Math.max(one.last, at) })
  }
  const last = (p: { id: string }) => Number(p.id === KEYS)
  return [...out.values()].sort((a, b) => last(a) - last(b) || b.count - a.count || a.name.localeCompare(b.name))
}

/** `Leo’s #57`, `the new settings`: a change, inside a sentence. */
export const nameOf = (e: Event): string =>
  e.who && e.who.id !== KEYS ? `${e.who.name}’s ${e.name}` : /^#/.test(e.name ?? '') ? `${e.name}` : `the ${e.name}`
/** `16 min after Leo’s #57`; null: nothing was changed right before it, that is known. */
export function afterText(e: Event, all: readonly Event[]): string | null {
  if (e.loose) return `Within ${lasting(e.loose)} from then`
  const cause = e.after && all.find((x) => x.id === e.after?.id)
  if (!cause || !e.after) return null
  const { ms } = e.after
  return `${ms < MINUTE ? 'Right after' : `${lasting(ms)} after`} ${nameOf(cause)}`
}
/** `between 2 h 15 min and 2 h 30 min ago`. */
function agoText(ms: number, loose: number): string {
  const [least, most] = [lasting(ms - loose), lasting(ms)]
  return ms - loose < MINUTE
    ? `in the last ${most}`
    : least === most
      ? `${most} ago`
      : `between ${least} and ${most} ago`
}

/** What the page is asked first: how it began; where nothing broke, how much was changed. */
export function headOf(
  all: readonly Event[],
  envs: readonly Env[],
  state: (e: Env) => State,
  now: number,
): { title: string; text: string | null; trouble: Event | null } {
  const prod = (e: Event) => Number(envs.find((x) => x.id === e.env)?.production ?? false)
  const broke = all.filter((e) => e.what === 'trouble')
  const [first] = broke.filter((e) => e.until === null).sort((a, b) => prod(b) - prod(a) || (b.at ?? 0) - (a.at ?? 0))
  const where = (e: Event) => {
    const env = envs.find((x) => x.id === e.env)
    return envs.length > 1 && env ? ` in ${env.name}` : ''
  }
  const begins = (e: Event) => {
    const after = e.loose ? null : afterText(e, all)
    return after && after.charAt(0).toLowerCase() + after.slice(1)
  }
  if (first) {
    const after = first.loose ? agoText(now - (first.at ?? now), first.loose) : begins(first)
    return after
      ? { title: `It began ${after}`, text: `${first.title}${where(first)}`, trouble: first }
      : {
          title: first.title,
          text: first.at === null ? null : `Nothing was changed${where(first)} in the hours before`,
          trouble: first,
        }
  }
  const [over] = broke
  if (over && over.at !== null && now - over.at < DAY) {
    const after = begins(over)
    const known = !envs.some((e) => e.id === over.env && state(e) === 'changed')
    return {
      title: `It failed for ${lasting((over.until as number) - over.at)}${known ? ', and works again' : ''}`,
      text: `${over.title}${where(over)}${after ? `, from ${after}` : ''}${known ? '' : '. Whether it works now isn’t known yet'}`,
      trouble: null,
    }
  }
  // One on its way, or that never got there, changed nothing.
  const did = all.filter((e) => e.what !== 'coming' && e.what !== 'failed')
  const fresh = did.filter((e) => e.at !== null && now - e.at < DAY).length
  const are = (what: State) => capital(and(envs.filter((e) => state(e) === what).map((e) => e.name)))
  const title = fresh
    ? `${many(fresh, 'change')} in the last day`
    : all.length
      ? 'Nothing was changed in the last day'
      : 'Nobody changed anything yet'
  const [failing, unread, part] = [are('failing'), are('unread'), are('part')]
  const text = failing
    ? `Something fails now: ${failing}.`
    : unread
      ? `How it is now isn’t known: ${unread}.`
      : part
        ? `Only partly up: ${part}.`
        : 'Nothing broke.'
  return { title, text, trouble: null }
}

// ── What a settings version changed ─────────────────────────────────────────

/** `timeout_ms 5000 → 8000`: what a version of the settings changed; the names alone where there are several. */
export function settingsText(changes: readonly Change[], version: number): { title: string; text: string } | null {
  if (!changes.length) return null
  const [first] = changes
  const where = `${and([...new Set(changes.map((c) => c.worker))], 2)}, settings version ${version}`
  if (changes.length > 1)
    return {
      title: `${changes.length} settings changed`,
      text: `${and([...new Set(changes.map((c) => c.key))], 3)}. ${where}`,
    }
  return {
    title: isUnseen(first)
      ? `${first.key} changed`
      : `${first.key} ${saidOf(first.key, first.before, false)} → ${saidOf(first.key, first.after, false)}`,
    text: where,
  }
}

// ── A page of the record after another ──────────────────────────────────────

export interface Read {
  acts: readonly Act[]
  /** Where the older ones go on; null: these are all there are. */
  next: string | null
}
/**
 * What was read, with one more page of it. The newest page comes again and again: it adds what is new and keeps the
 * older ones, unless so much was done meanwhile that something between the two is missing.
 */
export function withPage(had: Read | null, page: Read, older: boolean): Read {
  if (!had) return page
  const known = new Set(had.acts.map((a) => a.id))
  const fresh = page.acts.filter((a) => !known.has(a.id))
  if (older) return { acts: [...had.acts, ...fresh], next: page.next }
  if (page.next && fresh.length === page.acts.length) return page
  return fresh.length ? { acts: [...fresh, ...had.acts], next: had.next } : had
}
/** How far back it goes: to where every change was read; null: to the beginning. */
export const sinceOf = (r: Read): number | null =>
  r.next && r.acts.length ? Math.min(...r.acts.map((a) => a.at)) : null

// ── Before and after ────────────────────────────────────────────────────────

/** So many bars on each side of a change. */
const SIDE = 6
export type Outcome = 'failed' | 'still' | 'mended' | 'well'
export const OUTCOME: Record<Outcome, string> = {
  failed: 'then it failed',
  still: 'it failed before too',
  mended: 'then it worked again',
  well: 'all well',
}
export interface Around {
  bars: Bars
  /** What the hours after it say; null: too little was counted. */
  went: Outcome | null
}
/** The requests on both sides of a moment, from the finest reading that has it; null: none was counted. */
export function aroundOf(at: number, day: Bars | null, week: Bars | null): Around | null {
  const has = (b: Bars | null): b is Bars => !!b && isCounted(b) && at - b.from >= 2 * b.every
  const b = has(day) ? day : has(week) ? week : null
  if (!b) return null
  const bars = slice(b, at - SIDE * b.every, at + SIDE * b.every)
  const i = Math.floor((at - bars.from) / b.every)
  if (sum(bars.requests) < 20) return null
  // The stretch it falls in has both, and the last of all is still being counted: neither says anything.
  const end = bars.from + bars.requests.length * b.every >= b.from + b.requests.length * b.every ? -1 : undefined
  const part = (from: number, to?: number) => {
    const [r, e] = [sum(bars.requests.slice(from, to)), sum(bars.errors.slice(from, to))]
    return { counted: r > 0, bad: isBad(r, e) && e / Math.max(1, r) >= 0.02 }
  }
  const [a, z] = [part(0, i), part(i + 1, end)]
  if (!z.counted) return { bars, went: null }
  return { bars, went: z.bad ? (a.bad ? 'still' : 'failed') : a.bad ? 'mended' : 'well' }
}
