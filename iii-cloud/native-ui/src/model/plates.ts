/**
 * The values of a project's environments beside each other, as the wall of
 * plates they are drawn as: a row for each name, a plate for what each
 * environment has. What a variable is worth is on its plate; of a secret only
 * that it is there, who set it and when. Nothing here ever holds a secret.
 */

import { type Act, type Deployment, type Env, list, obj, str } from './api'
import { clean } from './logs'
import { missingOf } from './needs'
import type { Value, Values } from './values'
import { and, called, many } from './words'

/** What iii cloud says of a name: when a worker takes another value for it. */
export interface Reads {
  /** `live`: at once. `restart`: when these groups restart. `deploy`: with the next version. null: it doesn't say. */
  when: 'live' | 'restart' | 'deploy' | null
  groups: readonly string[]
  readers: readonly string[]
}
/** `/variables`: only how each is read. What they are worth isn't kept here. */
export function readReads(raw: unknown): ReadonlyMap<string, Reads> | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.variables)) return null
  return new Map(
    list(o.variables).flatMap((entry) => {
      const v = obj(entry)
      const [name, applies] = [str(v?.name), str(v?.applies) ?? '']
      if (!v || !name) return []
      const groups = applies.startsWith('after_restart:') ? applies.slice(14).split(',').filter(Boolean) : []
      const when =
        applies === 'live' ? 'live' : applies === 'next_deployment' ? 'deploy' : groups.length ? 'restart' : null
      return [[clean(name, 120), { when, groups, readers: list(v.required_by).flatMap((w) => str(w) ?? []) }] as const]
    }),
  )
}

/** `missing`: what waits or serves can't go on without it. `bare`: nobody set it and nobody needs it. `absent`: its code doesn't read it yet. */
export type Kind = 'missing' | 'bare' | 'default' | 'absent' | 'set' | 'filled' | 'unread'
export interface Plate {
  kind: Kind
  /** What is set here is a secret: the same name may be a variable in another environment. */
  secret: boolean
  /** What a variable is worth, or what the code takes when nothing is set; empty for a secret, always. */
  text: string
  /** The whole of what a variable is worth, to compare it. */
  raw: string | null
  at: number | null
  by: string | null
  /** It was set after the version that serves took its values: what runs has the one before. */
  late: boolean
  /** Who still has to restart to read it. */
  groups: readonly string[]
}
export interface Row {
  name: string
  secret: boolean
  /** Somebody has it already, so that it is known whether it is a secret. */
  known: boolean
  readers: readonly string[]
  plates: ReadonlyMap<string, Plate>
}

/** What each environment is read as. */
export interface Side {
  env: Env
  values: Values | null
  reads: ReadonlyMap<string, Reads> | null
  /** The version that waits for a person there. */
  waits: Deployment | null
}

/** When what serves took its values: at the stage that sets them, else when it went live. */
export function tookAt(d: Deployment | null): number | null {
  if (!d) return null
  return d.stages.find((s) => s.name === 'config_secrets')?.finishedAt ?? d.finishedAt ?? d.createdAt
}
/** The ones of these that nobody restarted since. */
const unread = (acts: readonly Act[], env: string, groups: readonly string[], at: number): readonly string[] =>
  groups.filter(
    (g) =>
      !acts.some(
        (a) =>
          a.type === 'group.restart' && a.environmentId === env && a.at > at && a.summary.split(/[^\w-]+/).includes(g),
      ),
  )

/** The last time each name was set in each environment, by both: a sentence is taken apart once, and not for every plate. */
function settersOf(acts: readonly Act[]): ReadonlyMap<string, Act> {
  const out = new Map<string, Act>()
  // A value the team may read is written down as a variable.
  for (const a of acts)
    if (/^(secret|variable)\./.test(a.type))
      for (const word of a.summary.split(/\W+/)) {
        const key = `${a.environmentId} ${word}`
        if (!out.has(key)) out.set(key, a)
      }
  return out
}
/** What is the same for every plate of an environment. */
interface Known {
  /** What the version that waits asks for. */
  asked: ReadonlySet<string>
  acts: readonly Act[]
  setters: ReadonlyMap<string, Act>
}
function plateOf(side: Side, name: string, v: Value | undefined, known: Known, secret: boolean): Plate {
  const bare = { secret, text: '', raw: null, at: null, by: null, late: false, groups: [] }
  const asked = known.asked.has(name)
  if (!v) return { ...bare, kind: asked ? 'missing' : side.values ? 'absent' : 'unread' }
  if (v.had === 'unread') return { ...bare, kind: 'unread' }
  if (v.had === 'unset') {
    if (v.fallback !== null && !asked) return { ...bare, kind: 'default', text: secret ? '' : v.fallback || 'empty' }
    return { ...bare, kind: v.required || asked ? 'missing' : 'bare' }
  }
  const groups = v.at === null ? [] : unread(known.acts, side.env.id, side.reads?.get(name)?.groups ?? [], v.at)
  const act = known.setters.get(`${side.env.id} ${name}`)
  const reads = side.reads?.get(name)
  const took = tookAt(side.env.current)
  return {
    kind: v.filled ? 'filled' : 'set',
    secret: !v.variable,
    text: v.value === null ? '' : v.value.replace(/\s+/g, ' ').trim() || 'empty',
    raw: v.raw,
    at: v.at ?? act?.at ?? null,
    // Who set it last, and not who set it before that.
    by: act && (v.at === null || Math.abs(act.at - v.at) < 5 * 60_000) ? act.who : null,
    late:
      (reads?.when === 'restart' || reads?.when === 'deploy') &&
      v.at !== null &&
      took !== null &&
      v.at > took &&
      (!reads.groups.length || groups.length > 0),
    groups,
  }
}

const RANK: Record<Kind, number> = { missing: 0, filled: 1, unread: 3, bare: 3, default: 3, absent: 3, set: 3 }
/** Every name once: what `id` lacks first (null: any of them), then what it doesn't use yet, then in the order the code reads them. */
export function wallOf(sides: readonly Side[], id: string | null, acts: readonly Act[]): Row[] {
  const of = sides.map((s) => new Map((s.values?.values ?? []).map((v) => [v.name, v])))
  const names = new Set(of.flatMap((m) => [...m.keys()]))
  const setters = settersOf(acts)
  const known = sides.map((s): Known => ({ asked: new Set(s.waits ? missingOf(s.waits) : []), acts, setters }))
  for (const k of known) for (const name of k.asked) names.add(name)
  const rank = (r: Row): number =>
    Math.min(
      ...[...r.plates].map(([env, p]) =>
        id !== null && env !== id ? 9 : p.late ? Math.min(2, RANK[p.kind]) : RANK[p.kind],
      ),
    )
  return [...names]
    .map((name): Row => {
      const all = of.flatMap((m) => m.get(name) ?? [])
      const isKnown = all.some((v) => v.had === 'set')
      // A secret anywhere is one here too, until somebody sets it here as something else.
      const secret = all.some((v) => v.had === 'set' && !v.variable) || !all.some((v) => v.variable)
      return {
        name,
        secret,
        known: isKnown,
        readers: [
          ...new Set([...all.flatMap((v) => v.readers), ...sides.flatMap((s) => s.reads?.get(name)?.readers ?? [])]),
        ],
        plates: new Map(sides.map((s, i) => [s.env.id, plateOf(s, name, of[i].get(name), known[i], secret)])),
      }
    })
    .map((r, i) => ({ r, i }))
    .sort((a, b) => rank(a.r) - rank(b.r) || a.i - b.i)
    .map((x) => x.r)
}

/** The rows of a project, or of every production; a slot is a column, and null one its project has no environment for. */
export interface Section {
  id: string
  rows: readonly Row[]
  slots: readonly (string | null)[]
}
/** Environments side by side with one and the same variable are one plate. Of two secrets nobody can say so. */
export function runsOf(row: Row, slots: Section['slots']): { from: number; ids: string[] }[] {
  const out: { from: number; ids: string[] }[] = []
  slots.forEach((id, from) => {
    const last = out[out.length - 1]?.ids
    const [a, b] = [last && row.plates.get(last[0]), id === null ? undefined : row.plates.get(id)]
    if (last && a?.kind === 'set' && b?.kind === 'set' && a.raw !== null && a.raw === b.raw && a.late === b.late)
      last.push(id as string)
    else out.push({ from, ids: id === null ? [] : [id] })
  })
  return out
}

export interface Picked {
  name: string
  env: string
}
/** The plate a step away: over the names of every section, and past what is one plate. */
export function stepFrom(sections: readonly Section[], from: Picked | null, dx: number, dy: number): Picked | null {
  const rows = sections.flatMap((s) => s.rows.map((r) => ({ r, slots: s.slots })))
  const at = rows.findIndex((x) => x.r.name === from?.name && x.slots.includes(from.env))
  if (at < 0 || !from)
    return rows.length ? { name: rows[0].r.name, env: rows[0].slots.find((s) => s !== null) ?? '' } : null
  const row = rows[Math.min(rows.length - 1, Math.max(0, at + dy))]
  const runs = runsOf(row.r, row.slots).filter((run) => run.ids.length)
  const column = rows[at].slots.indexOf(from.env)
  // The same column, or the last one before it that this row has.
  const here = runs.reduce((best, run, i) => (run.from <= column ? i : best), 0)
  const to = runs[Math.min(runs.length - 1, Math.max(0, here + dx))]
  return { name: row.r.name, env: to.ids.includes(from.env) ? from.env : to.ids[0] }
}

/** What a filter leaves lit. */
export const FILTERS: readonly { id: string; name: string; is: (r: Row, plates: readonly Plate[]) => boolean }[] = [
  { id: 'missing', name: 'Missing', is: (_, all) => all.some((p) => p.kind === 'missing') },
  { id: 'late', name: 'Not in use yet', is: (_, all) => all.some((p) => p.late) },
  {
    id: 'unset',
    name: 'Not set somewhere',
    is: (_, all) => all.some((p) => p.kind === 'missing' || p.kind === 'bare'),
  },
  {
    id: 'differ',
    name: 'Differ',
    is: (_, all) =>
      new Set(all.flatMap((p) => (p.raw !== null ? [p.raw] : p.kind === 'default' ? [p.text] : []))).size > 1,
  },
  { id: 'secrets', name: 'Secrets', is: (r) => r.secret },
]
export const litBy = (id: string | null, r: Row): boolean =>
  FILTERS.find((f) => f.id === id)?.is(r, [...r.plates.values()]) ?? true

/** The names alone, as the file that says what to fill in: never what any of them is worth. */
export const exampleOf = (rows: readonly Row[]): string =>
  `${rows.map((r) => (r.readers.length ? `# ${r.readers.join(', ')}\n` : '') + `${r.name}=`).join('\n')}\n`

/** The columns of several projects: production first, then the names most of them have. */
export function slotsOf(projects: readonly (readonly Env[])[], most: number): string[] {
  const seen = new Map<string, number>()
  for (const e of projects.flat()) if (!e.production) seen.set(e.name, (seen.get(e.name) ?? 0) + 1)
  return [...seen]
    .sort((a, b) => b[1] - a[1])
    .slice(0, most - 1)
    .map(([name]) => name)
}

/** The columns there is room for: production first, and the one on screen always. */
export function columnsOf(envs: readonly Env[], id: string, most: number): Env[] {
  const all = [...envs].sort((a, b) => Number(b.production) - Number(a.production))
  if (all.length <= most) return all
  const shown = all.slice(0, most)
  const mine = all.find((e) => e.id === id)
  if (mine && !shown.includes(mine)) shown[most - 1] = mine
  return shown
}

const count = (rows: readonly Row[], id: string, is: (p: Plate, r: Row) => boolean): Row[] =>
  rows.filter((r) => {
    const p = r.plates.get(id)
    return !!p && is(p, r)
  })
/** The biggest line of the page: what is missing, else what isn't in use yet, else that all is there. */
export function wallTitle(rows: readonly Row[], env: Pick<Env, 'id' | 'name'>): string {
  const missing = count(rows, env.id, (p) => p.kind === 'missing')
  const Name = env.name.charAt(0).toUpperCase() + env.name.slice(1)
  if (missing.length) {
    const what = missing.every((r) => r.secret) ? 'secret' : 'value'
    return `${Name} is missing ${missing.length === 1 ? `one ${what}` : many(missing.length, what)}`
  }
  const late = count(rows, env.id, (p) => p.late).length
  if (late) return late === 1 ? 'One change is not in use yet' : `${many(late, 'change')} are not in use yet`
  const filled = count(rows, env.id, (p) => p.kind === 'filled').length
  if (filled) return `${filled === 1 ? 'One value is' : `${many(filled, 'value')} are`} only for a try`
  if (rows.length && rows.every((r) => r.plates.get(env.id)?.kind === 'unread')) return 'Its values couldn’t be read'
  // One of the others may be missing one, or can't be read: the wall under it says so, and this is only about this one.
  const elsewhere = rows.some((r) => [...r.plates.values()].some((p) => p.kind === 'missing' || p.kind === 'unread'))
  return elsewhere ? `Nothing is missing on ${env.name}` : 'Nothing is missing'
}

/** The same of several projects at once, with the environments whose values can't be read. */
export function wallsTitle(sections: readonly Section[], unread: readonly Env[], reading: boolean): string {
  const all = sections.flatMap((s) => s.rows.flatMap((r) => [...r.plates.values()]))
  const [missing, late] = [all.filter((p) => p.kind === 'missing').length, all.filter((p) => p.late).length]
  const found = [missing && `${missing} missing`, late && `${late} not in use yet`].filter(Boolean).join(', ')
  if (unread.length) {
    const who = unread.length > 2 ? many(unread.length, 'environment') : and(unread.map((e) => called(e)))
    return `${found ? `${found}, and ` : ''}${who} can’t be read`
  }
  return found || (reading ? 'Reading what each has…' : 'Nothing is missing')
}

/** `api takes`, `api and mailer take`. */
export const does = (who: readonly string[], verb: string, nobody = 'What reads it'): string =>
  `${and(who) || nobody} ${verb}${who.length > 1 ? '' : 's'}`

/** A person knows the workers that read it; the group they run in is said only where nobody says who reads it. */
const whoReads = (r: Reads): readonly string[] => (r.readers.length ? r.readers : r.groups)
/** What happens to what serves when it gets another value, before a person gives it. */
export function thenText(r: Reads | undefined): string {
  if (r?.when === 'live') return `${does(r.readers, 'take')} it at once. Nothing restarts.`
  if (r?.when === 'restart')
    return `Nothing restarts by itself: ${does(whoReads(r), 'read')} it after a restart, or with the next deploy.`
  if (r?.when === 'deploy') return 'What serves goes on as it is: it is read with the next deploy.'
  return 'iii cloud doesn’t say when it is read. The next deploy reads it.'
}
/** What follows when it is taken away, before a person does it; `going` is the version on its way. */
export function awayText(
  env: Pick<Env, 'status' | 'current'>,
  v: Value | undefined,
  p: Plate,
  readers: readonly string[],
  r: Reads | undefined,
  going: Deployment | null,
): string {
  const out: string[] = []
  // Who reads it stands over the button already: only what they do without it is new.
  if (readers.length && v?.required) out.push(`Without it ${and(readers)} can’t start.`)
  else if (readers.length && v && v.fallback !== null)
    out.push(
      `Without it ${does(readers, 'take')} ${v.fallback && !p.secret ? `“${v.fallback}”` : 'what the code says'}.`,
    )
  else if (readers.length) out.push(`${does(readers, 'work')} without it.`)
  const serves = env.status === 'active' ? env.current : null
  // The one on its way may have taken it already.
  const has = going?.stages.some((s) => s.name === 'config_secrets' && s.finishedAt) ? going : null
  const next = going && !has ? `#${going.number} goes live` : 'the next deploy'
  if (readers.length && serves)
    out.push(
      r?.when === 'live'
        ? 'That counts at once.'
        : `What serves goes on as it is until ${r?.when === 'restart' ? `${does(r.groups, 'restart')} or ` : ''}${next}.`,
    )
  if (readers.length && v?.required) out.push('The next deploy waits until it has one again.')
  const took = tookAt(serves)
  if (serves && p.late && !has) out.push(`#${serves.number} doesn’t have this one yet.`)
  else if (has || (serves && r && (r.when === 'live' || (p.at !== null && took !== null))))
    out.push(`#${(has ?? serves)?.number} is the last version that has it.`)
  out.push(
    p.secret ? 'Nobody can read it, so nobody can bring it back: it has to be given again.' : 'This can’t be undone.',
  )
  return out.join(' ')
}
/** The same once it is there and what serves has the one before; `going` is the version on its way, `left` the groups that didn't restart since. */
export function lateText(r: Reads | undefined, going: Deployment | null, left: readonly string[] = []): string {
  const deploy = going ? `when #${going.number} goes live` : 'with the next deploy'
  // Once some of them restarted, only the others are still to do it.
  const who = r && left.length && left.length < r.groups.length ? left : r ? whoReads(r) : []
  return r?.when === 'restart'
    ? `${and(who)} still ${who.length > 1 ? 'have' : 'has'} the one before. It is read ${deploy}, or after a restart.`
    : `What serves still has the one before. It is read ${deploy}.`
}
