/**
 * An agent's work on an environment, as the worker keeps it: what was handed
 * over, how far the agent may go, what it did there and what was seen since.
 * What the agent wrote is a stranger's text (model/text.ts). What the worker
 * doesn't say isn't guessed: `unknown` stays unknown.
 */

import { among, type Deployment, each, type Json, list, num, obj, str, time } from './api'
import { clean, oneLine } from './text'
import { and, grouped, HOUR, lasting, MINUTE, many } from './words'

/** How far an agent may go: it reads, it prepares a fix, or it fixes production too. */
export const REACHES = ['look', 'prepare', 'production'] as const
export type Reach = (typeof REACHES)[number]
export const isReach = (v: unknown): v is Reach => REACHES.includes(v as Reach)

const OUTCOMES = ['sending', 'sent', 'done', 'failed', 'not_sent', 'unknown'] as const
const ACTIONS = ['deploy', 'rollback', 'retry', 'cancel', 'restart', 'set'] as const
/** Something it did in the environment. */
export interface Acted {
  id: string
  at: number
  action: (typeof ACTIONS)[number]
  /** A deployment's id, a commit, a group, `engine`, or a variable's name. */
  target: string
  why: string
  outcome: (typeof OUTCOMES)[number]
  production: boolean
  /** The deployment to go back to; null: the worker gives no way back. */
  undo: string | null
  /** The deployment it made. */
  deployment: string | null
  value: string | null
  was: string | null
  note: string | null
}
/** What was seen since the change, each only where it was read. */
export interface Seen {
  /** All of the time that was looked at: what is said of the problem is said of it, and of no more. */
  from: number
  to: number
  /** `to`: iii cloud counts late, and a count can be hours older than the look. `before`: the hour before the version that had the problem. */
  requests: { to: number; counted: number; failed: number; before: { counted: number; failed: number } | null } | null
  /** Of its own time, for iii cloud keeps an hour of a queue: messages that went through, and tries that failed. */
  queue: { name: string; from: number; to: number; out: number; failed: number; waiting: number } | null
  /** Whether every line of the log was read, or only the problem's words were looked for; null: neither is said. */
  whole: boolean | null
}
/** Looking for the problem again. Nobody can see that it is gone: only how long it wasn't seen. */
export interface Verify {
  state: 'verifying' | 'not_seen' | 'came_back' | 'not_known'
  since: number
  until: number
  deployment: string | null
  /** A restart is asked for, and what restarts isn't ready yet. */
  restarting: boolean
  note: string | null
  /** When it was there again. */
  backAt: number | null
  seen: Seen | null
  /** What a person should weigh beside it, in the worker's words. */
  doubts: readonly { kind: string | null; text: string }[]
  nextLook: number | null
}
/** A measurement as numbers; each choice is a line of its own. */
export interface Measure {
  title: string
  unit: string
  limit: number | null
  series: readonly { name: string; points: readonly number[] }[]
  x: readonly string[]
  choices: readonly { label: string; points: readonly number[] }[]
}
export interface Changed {
  pull: { number: number; url: string } | null
  files: readonly { path: string; added: number; removed: number }[]
  count: number
  added: number
  removed: number
}

const STATES = ['starting', 'working', 'waiting_for_you', 'waiting', 'stalled', 'done', 'stopped'] as const
/** The most deployments to production before it asks the person, as the worker counts them. */
export const DEPLOYS = 3
const KINDS = ['live_fix', 'deploy_fix', 'ready', 'auto', 'ask', 'import', 'pull_request'] as const

/** The screen that let it act on production, and when. */
export interface Let {
  at: number
  /** `on Android`; null: it isn't said. */
  on: string | null
  /** What there is to doubt about it, where it may not be the person's; null: nothing. */
  stranger: string | null
}

export interface Hand {
  handoff: string
  /** Of the worker's list; `status` says less of one, and nothing of what it did. */
  whole: boolean
  kind: (typeof KINDS)[number]
  title: string
  environmentId: string | null
  production: boolean
  /** Somebody else's: it is seen, and nothing here acts on it. */
  mine: boolean
  /** Whose it is, by the name iii cloud has. */
  by: string | null
  /** When and where what it was handed went wrong. */
  moment: Moment | null
  session: string | null
  state: (typeof STATES)[number]
  question: string | null
  /** What was answered to the last thing it asked, wherever that was. */
  answered: { question: string | null; at: number; said: string } | null
  startedAt: number | null
  since: number | null
  reach: Reach
  /** Why the worker took production back from it. */
  reachNote: string | null
  /** Its deployments to production since the person last said how far it goes, and the most before it asks again. */
  deploys: { made: number; most: number }
  /** Who last let it act on production. */
  let: Let | null
  acts: readonly Acted[]
  changed: Changed | null
  measure: Measure | null
  verify: Verify | null
  result: 'not_seen' | 'came_back' | 'changed' | 'changed_nothing' | 'stopped' | null
}

const line = (v: unknown, most = 400): string | null => oneLine(str(v) ?? '', most) || null
const numbers = (v: unknown): number[] => list(v).flatMap((n) => num(n) ?? [])

const readAct = (a: Json): Acted | null => {
  const [id, at, action] = [str(a.id), time(a.at), among(a.action, ACTIONS)]
  return id && at !== null && action
    ? {
        id,
        at,
        action,
        target: oneLine(str(a.target) ?? '', 120),
        why: line(a.why) ?? '',
        outcome: among(a.outcome, OUTCOMES) ?? 'unknown',
        production: a.production === true,
        undo: str(a.undo),
        deployment: str(a.deployment_id),
        value: line(a.value, 120),
        was: line(a.was, 120),
        note: line(a.note),
      }
    : null
}
const readSeen = (s: Json | null): Seen | null => {
  const [from, to] = [time(s?.from), time(s?.to)]
  if (!s || from === null || to === null) return null
  const counts = (o: Json | null) => {
    const [counted, failed] = [num(o?.counted), num(o?.failed)]
    return counted !== null && failed !== null ? { counted, failed } : null
  }
  const [r, q] = [obj(s.requests), obj(s.queue)]
  const [requests, name] = [counts(r), line(q?.name, 80)]
  const [out, failed, waiting] = [num(q?.out), num(q?.failed), num(q?.waiting)]
  const [first, last] = [time(q?.from), time(q?.to)]
  const whole = obj(s.log)?.whole
  return {
    from,
    to,
    requests: requests && { ...requests, to: time(r?.to) ?? to, before: counts(obj(r?.before)) },
    queue:
      name && first !== null && last !== null && out !== null && failed !== null && waiting !== null
        ? { name, from: first, to: last, out, failed, waiting }
        : null,
    whole: typeof whole === 'boolean' ? whole : null,
  }
}
const readVerify = (v: Json | null): Verify | null => {
  const [since, until] = [time(v?.since), time(v?.until)]
  if (!v || since === null || until === null) return null
  const restart = obj(v.restart)
  return {
    state: among(v.state, ['verifying', 'not_seen', 'came_back', 'not_known']) ?? 'not_known',
    since,
    until,
    deployment: str(v.deployment_id),
    restarting: !!restart && restart.ready !== true,
    note: line(v.note),
    backAt: time(v.came_back_at),
    seen: readSeen(obj(v.seen)),
    doubts: each(v.doubts, (d) => {
      const text = line(d.text)
      return text ? { kind: str(d.kind), text } : null
    }),
    nextLook: time(v.next_look_at),
  }
}
const readMeasure = (m: Json | null): Measure | null => {
  if (!m) return null
  const series = each(m.series, (s) => ({ name: line(s.name, 60) ?? '', points: numbers(s.points) }))
  return {
    title: line(m.title, 120) ?? 'What it measured',
    unit: line(m.unit, 12) ?? '',
    limit: num(m.limit),
    series: series.filter((s) => s.points.length > 1),
    x: list(m.x).flatMap((x) => line(x, 24) ?? []),
    choices: each(m.choices, (c) => {
      const label = line(c.label, 80)
      return label ? { label, points: numbers(c.series) } : null
    }),
  }
}
const readChanged = (c: Json | null): Changed | null => {
  if (!c) return null
  const pull = obj(c.pull_request)
  const [number, url] = [num(pull?.number), str(pull?.url)]
  const files = each(c.files, (f) => {
    const path = line(f.path, 300)
    return path ? { path, added: num(f.added) ?? 0, removed: num(f.removed) ?? 0 } : null
  })
  const count = num(c.file_count) ?? files.length
  const pr = number && url?.startsWith('https://github.com/') ? { number, url } : null
  return count || pr ? { pull: pr, files, count, added: num(c.added) ?? 0, removed: num(c.removed) ?? 0 } : null
}

/** When and where something went wrong. */
export interface Moment {
  from: number
  to: number
  deployment: string | null
  worker: string | null
  group: string | null
}
const readMoment = (m: Json | null): Moment | null => {
  const [from, to] = [time(m?.from), time(m?.to)]
  return m && from !== null && to !== null
    ? { from, to, deployment: str(m.deployment_id), worker: line(m.worker, 80), group: str(m.group) }
    : null
}
/** What was answered, one for each thing it asked at once: the options by their words, and words of one's own only as that. */
const readAnswered = (a: Json | null, mine: boolean): Hand['answered'] => {
  const [at, said] = [time(a?.at), toldText(a?.answers, mine)]
  return at !== null && said ? { question: str(a?.question_id), at, said } : null
}
/** The same of an answer that is sent, to tell it from one given at another place. */
export const toldText = (answers: unknown, mine = true): string =>
  each(answers, (o) => {
    const picked = list(o.picked).flatMap((p) => line(p, 80) ?? [])
    if (o.skipped === true) return 'nothing to one of them'
    return (
      and(
        [...picked.map((p) => `“${p}”`), ...(o.own_words === true ? [`in ${mine ? 'your' : 'their'} own words`] : [])],
        4,
      ) || null
    )
  }).join('; ')

/** What was handed over, where the worker kept no words of it. */
const NAMELESS: Record<Hand['kind'], string> = {
  live_fix: 'Something is wrong while it runs',
  deploy_fix: 'A version didn’t go live',
  ready: 'Getting it ready to go live',
  auto: 'Deploys by itself',
  ask: 'A question',
  import: 'Bringing a project in',
  pull_request: 'A pull request',
}

/** The kinds of screen the worker knows (`given.screen`); of what has none, nobody knows where it was said. */
const SCREENS: Record<string, string> = {
  android: 'on Android',
  apple: 'on iPhone or iPad',
  computer: 'on a computer',
  web: 'in a browser',
}

/** The device says whether it is the one this was started on. Where nobody can tell, a connection made since is all there is to go by. */
const strangeOf = (g: Json): string | null =>
  g.known_device === false
    ? 'on another device than the one that started it.'
    : typeof g.known_device !== 'boolean' && g.new_connection === true
      ? 'by a screen that connected after this began.'
      : null

/** `on iPhone or iPad, another device than the one that started it.`: where production was given. */
export const givenOn = (l: { on: string | null; stranger: string | null }): string | null =>
  l.on && l.stranger ? `${l.on}, ${l.stranger.replace(/^on /, '')}` : (l.on ?? l.stranger)

/** One hand-off: of `iii-cloud::handoffs`, or the little `status` says of it. */
export function readHand(h: Json): Hand | null {
  const handoff = str(h.id) ?? str(h.handoff_id)
  if (!handoff) return null
  const kind = among(h.kind, KINDS) ?? 'live_fix'
  const startedAt = time(h.started_at)
  const given = each(Array.isArray(h.given) ? h.given : [h.given], (g) => ({
    at: time(g.at) ?? 0,
    reach: among(g.reach, REACHES) ?? 'production',
    on: SCREENS[str(g.screen) ?? ''] ?? null,
    stranger: strangeOf(g),
  }))
  return {
    handoff,
    whole: !!str(h.id),
    kind,
    title: line(h.title, 200) ?? NAMELESS[kind],
    environmentId: str(h.environment_id),
    production: h.production === true,
    mine: h.own !== false,
    by: line(h.started_by, 60),
    moment: readMoment(obj(h.moment)),
    session: str(h.session_id),
    state: among(h.state, STATES) ?? 'working',
    question: line(h.question, 1000),
    answered: readAnswered(obj(h.answered), h.own !== false),
    startedAt,
    since: time(h.last_activity_at) ?? startedAt,
    reach: among(h.reach, REACHES) ?? 'look',
    reachNote: line(h.reach_note),
    deploys: { made: num(obj(h.deploys)?.made) ?? 0, most: num(obj(h.deploys)?.most) ?? DEPLOYS },
    let: given.filter((g) => g.reach === 'production' && g.at).pop() ?? null,
    acts: each(h.acts, readAct).sort((a, b) => b.at - a.at),
    changed: readChanged(obj(h.changed)),
    measure: readMeasure(obj(h.measure)),
    verify: readVerify(obj(h.verify)),
    result: among(h.result, ['not_seen', 'came_back', 'changed', 'changed_nothing', 'stopped']),
  }
}

// ── What it was given ───────────────────────────────────────────────────────

/** What the person looked at when they handed it over, as the worker kept it (`handoff::brief`). */
export interface Given extends Moment {
  /** What the log said then, each sentence once. */
  said: readonly { id: string; text: string; worker: string | null; count: number; isNew: boolean }[]
  /** What couldn't be read for it. */
  unread: number
}
export function readGiven(raw: unknown): Given | null {
  const [m, e] = [readMoment(obj(obj(raw)?.moment)), obj(obj(raw)?.evidence)]
  if (!m) return null
  return {
    ...m,
    said: each(obj(e?.written_by_others)?.said, (s) => {
      const text = line(s.sample) ?? line(s.say)
      return text
        ? {
            id: str(s.id) ?? text,
            text,
            worker: line(s.worker, 80),
            count: num(s.count) ?? 1,
            isNew: s.state === 'new',
          }
        : null
    }),
    unread: list(e?.unread).length,
  }
}

// ── Its chat ────────────────────────────────────────────────────────────────

export interface Choice {
  label: string
  description: string | null
  recommended: boolean
}
export interface Question {
  header: string
  text: string
  choices: readonly Choice[]
  several: boolean
}
export interface Feed {
  /** The last things said there, the newest last. */
  lines: readonly { id: string; role: 'agent' | 'person' | 'tool'; text: string }[]
  /** What it asks now: questions that are answered together. */
  ask: { id: string; questions: readonly Question[] } | null
}
const readQuestion = (q: Json): Question | null => {
  const text = clean(str(q.question) ?? '', 1500).trim()
  return text
    ? {
        // It goes back as it came: the worker finds the question by it.
        header: str(q.header) ?? '',
        text,
        several: q.multi_select === true,
        choices: each(q.choices, (c) => {
          const label = str(c.label)
          return label ? { label, description: line(c.description), recommended: c.recommended === true } : null
        }),
      }
    : null
}
export function readFeed(raw: unknown): Feed | null {
  const o = obj(raw)
  if (!o) return null
  const [ask] = each(o.asks, (a) => {
    const [id, first] = [str(a.question_id), readQuestion(a)]
    return id && first ? { id, questions: [first, ...each(a.more, readQuestion)] } : null
  })
  return {
    ask: ask ?? null,
    lines: each(o.lines, (l) => {
      const [id, text] = [str(l.id), clean(str(l.text) ?? '', 1200).trim()]
      const said = [text, line(l.path, 200)].filter((x) => x).join(' ')
      return id && said ? { id, role: among(l.role, ['agent', 'person', 'tool']) ?? 'tool', text: said } : null
    }),
  }
}

// ── How it goes ─────────────────────────────────────────────────────────────

/** Whether it has used the deployments it may make before it asks again. */
export const usedUp = (h: Hand): boolean => h.deploys.made >= h.deploys.most
export const isOpen = (h: Hand): boolean => h.state !== 'done' && h.state !== 'stopped'
/** Whether it may act on production now: never without saying so. */
export const isLoose = (h: Hand): boolean => h.production && h.reach === 'production' && isOpen(h)

/** One that may act on production, or was let to and no longer may: a day long that is said too. */
export interface Free {
  hand: Hand
  now: boolean
  let: Let | null
  project: string | null
}
/** Of `status.production`. */
export function readFree(p: Json): Free | null {
  const h = readHand({ ...p, given: [p.given], production: true, reach: 'production' })
  return h && { hand: h, now: p.now === true, let: h.let, project: line(p.project, 80) }
}
/**
 * All of them, by either answer, the ones that may now first: one that a question holds back only reads by the list and
 * may act again after it, and one the list doesn't have, or couldn't be read, is never left unsaid. What the list knows
 * of one stays.
 */
export function freeOf(hands: readonly Hand[], told: readonly Free[]): readonly Free[] {
  const listed = new Map(hands.map((h) => [h.handoff, h]))
  const said = told.map((f): Free => {
    const hand = listed.get(f.hand.handoff)
    return hand ? { ...f, hand, now: f.now || isLoose(hand) } : f
  })
  const ids = new Set(said.map((f) => f.hand.handoff))
  const others = hands.filter((h) => isLoose(h) && !ids.has(h.handoff))
  const all = [...said, ...others.map((h): Free => ({ hand: h, now: true, let: h.let, project: null }))]
  return [...all.filter((f) => f.now), ...all.filter((f) => !f.now)]
}
/** The same of one alone, as its page has it: over is over, whatever was said before, and it stays said. */
export function freeOne(h: Hand, told: readonly Free[]): Free | null {
  const one = isOpen(h) ? freeOf([h], told).find((f) => f.hand === h) : null
  if (one?.now) return one
  return h.production && h.let ? { hand: h, now: false, let: h.let, project: null } : null
}
/** Whether it does nothing in an environment, whatever the person says. */
export const onlyReads = (h: Hand): boolean => h.kind === 'ask' || h.kind === 'import' || h.kind === 'pull_request'

export type Stage =
  | 'starting'
  | 'looking'
  | 'preparing'
  | 'acting'
  | 'maybe'
  | 'asks'
  | 'watching'
  | 'back'
  | 'waiting'
  | 'quiet'
  | 'not_seen'
  | 'came_back'
  | 'not_known'
  | 'yours'
  | 'changed'
  | 'nothing'
  | 'stopped'

/** Whether it came back once the first watch was over: that is told to the person, and to no agent. */
const isLater = (v: Verify | null): boolean => !!v && (v.backAt ?? v.seen?.to ?? v.since) > v.until
/** Whether the problem is there again and no agent was told: a person has to. */
export const isBack = (h: Hand): boolean =>
  h.verify?.state === 'came_back' ? !isOpen(h) || isLater(h.verify) : h.state === 'done' && h.result === 'came_back'
/**
 * Whether what came back is the problem itself, by the worker's words for it: they say so too of a worker that wasn't
 * ready, and there nobody saw the problem again.
 */
export const isItself = (v: Verify): boolean =>
  /^(The log said the same|It restarted) |requests (had )?failed\.$/.test(v.note ?? '')
/** Since when it is there again, as far as it is said. */
export const backSince = (h: Hand): number | null => h.verify?.backAt ?? h.verify?.seen?.to ?? h.since

/** What it is at, in the order a person cares: its question first, then what it sends, then what it waits for. */
export function stageOf(h: Hand): Stage {
  // It is looked for after the agent is done, or stopped: that it is there again comes before how the agent ended.
  if (!isOpen(h) && isBack(h)) return 'came_back'
  if (h.state === 'stopped') return 'stopped'
  const v = h.verify?.state
  const last = h.acts[0]?.outcome
  if (h.state === 'done') {
    if (v === 'verifying') return 'watching'
    if (v) return v
    if (h.result === 'not_seen') return h.result
    if (last === 'unknown') return 'maybe'
    if (h.result === 'changed_nothing') return 'nothing'
    // Its change is there and production is the person's: nothing went out by itself.
    return h.changed && h.production && !h.acts.some((a) => a.outcome !== 'not_sent') ? 'yours' : 'changed'
  }
  if (h.state === 'waiting_for_you') return 'asks'
  if (last === 'sending' || last === 'sent') return 'acting'
  // The newest thing it did, and nobody knows whether it went out: that comes before what it does since.
  if (last === 'unknown') return 'maybe'
  if (h.state === 'stalled') return 'quiet'
  if (v === 'verifying') return 'watching'
  if (v) return v === 'came_back' && !isLater(h.verify) ? 'back' : v
  if (h.state === 'starting') return 'starting'
  if (h.changed) return 'preparing'
  return h.state === 'waiting' ? 'waiting' : 'looking'
}

/** `#56`, by its id; null: it isn't among the versions read. */
export type Numbered = (id: string | null) => string | null

const DOES: Record<Acted['action'], readonly [did: string, doing: string, after: string]> = {
  deploy: ['Deployed', 'Deploying', ''],
  rollback: ['Put', 'Putting', ' back'],
  retry: ['Sent', 'Sending', ' again'],
  cancel: ['Stopped', 'Stopping', ' on its way'],
  restart: ['Restarted', 'Restarting', ''],
  set: ['Set', 'Setting', ''],
}
/** What it did, as it went: done, on its way, or not known. */
export function actSays(a: Acted, numbered: Numbered): string {
  const made = a.action === 'deploy' ? numbered(a.deployment) : null
  const to = a.value === null ? '' : ` to ${a.value}`
  const it =
    a.action === 'deploy'
      ? (made ?? (a.target.slice(0, 7) || 'its change'))
      : a.action === 'restart'
        ? a.target === 'engine'
          ? 'the engine'
          : a.target
        : a.action === 'set'
          ? a.target + to
          : (numbered(a.target) ?? 'an earlier version')
  const [did, doing, after] = DOES[a.action]
  switch (a.outcome) {
    case 'done':
      return made ? `${made} went live` : `${did} ${it}${after}`
    case 'sending':
    case 'sent':
      return made ? `${made} is going live` : `${doing} ${it}${after}`
    default: {
      const how = a.outcome === 'unknown' ? 'Not known' : a.outcome === 'failed' ? 'Failed' : 'Not sent'
      return `${how}: ${doing.toLowerCase()} ${it}${after}`
    }
  }
}
const MAYBE = 'It may have gone out'
const LOOK = 'Look at the version that serves.'
/** What else is to know of it. What may have gone out is never called done nor failed. */
export const actNote = (a: Acted): string | null =>
  a.outcome === 'unknown'
    ? `${MAYBE}. ${LOOK}`
    : (a.note ?? (a.action === 'set' && a.was !== null ? `It was ${a.was}.` : null))

/** For how long it was looked for, of what was seen: only what is over a minute. */
const lookedAt = (v: Verify | null): string[] =>
  v?.seen && v.seen.to - v.seen.from >= MINUTE ? [lasting(v.seen.to - v.seen.from)] : []

const oneIn = ({ counted, failed }: { counted: number; failed: number }): string =>
  failed && counted >= 2 * failed
    ? `1 in ${grouped(Math.round(counted / failed))}`
    : `${grouped(failed)} of ${grouped(counted)}`
/** What a queue did, said of the time it was counted in: often only the last hour of all that was seen. */
function queueSays(q: NonNullable<Seen['queue']>, all: boolean, now: number): string {
  const long = q.to - q.from
  const time = long < 55 * MINUTE ? lasting(long).replace(/^1 (?=minute)/, '') : 'hour'
  const when = all ? '' : ` in the last ${time}${now - q.to > 10 * MINUTE ? ' of that time' : ''}`
  const waits = q.waiting ? `, ${grouped(q.waiting)} ${q.waiting === 1 ? 'waits' : 'wait'}` : ''
  if (!q.out && !q.failed) return `${q.name}: no message${when}${waits}.`
  return `${q.name}: ${many(q.out, 'message')}${when}, ${q.failed ? `${many(q.failed, 'try', 'tries')} failed` : 'none failed again'}${waits}.`
}
/** What was read since the change, in a line: only facts, each with its numbers and of its own time. */
export function factsOf(v: Verify | null, now: number): string {
  if (!v?.seen) return ''
  const { requests: r, queue: q, whole, from } = v.seen
  const yet = v.state === 'verifying' || v.nextLook !== null
  /** Its queue was counted from the beginning too: only then nobody used it, where none came by either way. */
  const all = !!q && q.from - from < 2 * MINUTE
  const nobody = all && !q.out && !q.failed && !q.waiting
  // Counted up to 10 minutes before the look, as a rule. "Since" of any longer would be of a time nobody counted.
  const when =
    r && v.seen.to - r.to > 10 * MINUTE
      ? ` in the first ${lasting(r.to - v.since).replace(/^1 (?=\w+$)/, '')}`
      : ' since'
  return [
    !r
      ? `The requests ${yet ? 'aren’t counted yet' : 'weren’t counted'}.`
      : r.counted
        ? // What came back may be these: then it is said already, with the same two numbers.
          !v.note?.endsWith(`, ${r.failed} of ${r.counted} requests had failed.`) &&
          `${many(r.counted, 'request')}${when}, ${grouped(r.failed)} failed.`
        : `${nobody ? 'Nobody used it' : 'No request'}${when}.`,
    // What still fails is told beside it with the same two numbers; and of none before there is nothing to say.
    r?.counted &&
      r.before?.counted &&
      !v.doubts.some((d) => d.kind === 'still_failing') &&
      `Before the problem, ${oneIn(r.before)} failed.`,
    q && !(nobody && r && !r.counted) && queueSays(q, all, now),
    whole !== null && (whole ? 'Every line of the log was read.' : 'The log was searched for its words.'),
  ]
    .filter((x) => x)
    .join(' ')
}

/** The biggest line of its page: what it is at, from across the room. */
export function sentenceOf(h: Hand, numbered: Numbered): string {
  const v = h.verify
  switch (stageOf(h)) {
    case 'starting':
      return 'It is starting'
    case 'looking':
      return h.kind === 'ask' ? 'It looks for an answer' : 'It looks for the cause'
    case 'preparing':
      return 'It prepares the fix'
    case 'acting':
      return actSays(h.acts[0], numbered)
    case 'maybe':
      return MAYBE
    case 'asks':
      return 'It waits for your answer'
    case 'watching':
      return v?.restarting ? 'It waits for the restart' : ['Not seen so far', ...lookedAt(v)].join(', ')
    case 'back':
      return 'It came back. The agent looks again'
    case 'waiting':
      return 'It waits for something to finish'
    case 'quiet':
      return 'Nothing is heard from it'
    case 'not_seen':
      return ['Not seen again', ...lookedAt(v)].join(' in ')
    case 'came_back':
      return 'It came back'
    case 'not_known':
      return !v?.seen ? 'Couldn’t look for it' : v.nextLook ? 'It can’t be told yet' : 'It can’t be told'
    case 'yours':
      return 'Its fix is ready. You deploy it'
    case 'changed':
      return 'It is done'
    case 'nothing':
      return 'It changed nothing'
    case 'stopped':
      return 'It was stopped'
  }
}

/** What shows it, under the sentence. */
export function proofOf(h: Hand, now: number): string {
  const v = h.verify
  const sent = sentSoFar(h)
  switch (stageOf(h)) {
    case 'watching':
      return v?.restarting
        ? 'Once it is ready, it is watched for the same problem.'
        : `Watched for ${v ? lasting(v.until - v.since) : 'a while'}.`
    case 'back':
    case 'came_back':
      return v?.note ?? 'What came back wasn’t said.'
    case 'not_known':
      return v?.note ?? 'What would show it couldn’t be read.'
    case 'maybe':
      return LOOK
    case 'quiet':
      return `The last thing it did was ${lasting(now - (h.since ?? now))} ago. Its chat says more.`
    case 'stopped':
      return sent
        ? `${sent}. That stays as it is.`
        : h.production
          ? 'Nothing of it went to production.'
          : 'Nothing was sent.'
    case 'yours':
      return h.changed?.pull
        ? `Merge pull request #${h.changed.pull.number}, and it goes live.`
        : 'It is in its own copy of the code.'
    case 'nothing':
      return 'What it found is in its chat.'
    case 'asks':
      if (!h.mine) return 'The person it works for answers it.'
      return h.reach === 'production' ? 'Nothing goes to production until you answer.' : 'It goes on once you answer.'
    default:
      return ''
  }
}

/** What is to be sent for one question: the options picked, or words of the person's own. */
export interface Answered {
  picked: readonly string[]
  own: string
  /** Words of the person's own go with the options, not in their place. */
  several: boolean
}
/** The button says what it sends: a short option in its own words, a longer one never. */
export function answerText(all: readonly Answered[]): string {
  if (all.length > 1) return all.every((a) => a.own || a.picked.length) ? `Send your ${all.length} answers` : 'Answer'
  const { picked, own, several } = all[0] ?? { picked: [], own: '', several: false }
  if (own) return several && picked.length ? 'Answer with these and your words' : 'Answer in your words'
  if (picked.length > 1) return `Answer with these ${picked.length}`
  const label = oneLine(picked[0] ?? '', LABEL + 1)
  if (!label) return 'Answer'
  if (label.length > LABEL) return 'Answer with this one'
  return label.length > SHORT ? `Answer “${label}”` : `Answer ${label}`
}
/** An option of so many letters is a stop of the dial, and is said as it is. */
export const SHORT = 10
const LABEL = 24
/** What comes of the answer, at the button's other end. */
export const thenText = (h: Hand): string =>
  h.production && h.reach === 'production' && !usedUp(h) ? 'Then it deploys' : 'Then it goes on'

/** What went out already, in a sentence without its dot; null: nothing. What may have gone out is said as that. */
export function sentSoFar(h: Hand, numbered: Numbered = () => null): string | null {
  const out = h.acts.filter((a) => a.outcome === 'sent' || a.outcome === 'done')
  const maybe = h.acts.filter((a) => a.outcome === 'unknown' || a.outcome === 'sending').length
  const said = out.map((a) => actSays({ ...a, outcome: 'done' }, numbered)).reverse()
  const parts = [
    ...(said.length
      ? [
          `Already sent: ${and(
            said.map((s, i) => (i ? s.charAt(0).toLowerCase() + s.slice(1) : s)),
            4,
          )}`,
        ]
      : []),
    ...(maybe ? [`${many(maybe, 'thing')} may have gone out`] : []),
  ]
  return parts.length ? parts.join('. ') : null
}

/** The ones that ask, then the ones at work, then what is over, the newest first. */
export const inTurn = (all: readonly Hand[]): Hand[] => {
  const rank = (h: Hand) => (stageOf(h) === 'asks' ? 0 : isOpen(h) ? 1 : 2)
  return [...all].sort((a, b) => rank(a) - rank(b) || (b.startedAt ?? 0) - (a.startedAt ?? 0))
}

const NUMBERS = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six']
/** `One asks you, two at work`, and what came of the ones that are done. */
export function headlineOf(all: readonly Hand[]): { title: string; detail: string } {
  const open = all.filter(isOpen)
  const asks = open.filter((h) => stageOf(h) === 'asks').length
  const work = open.length - asks
  const n = (k: number, first: boolean) => {
    const word = NUMBERS[k] ?? String(k)
    return first ? word : word.toLowerCase()
  }
  const over = all.filter((h) => !isOpen(h))
  const count = (stage: Stage, says: string) => {
    const k = over.filter((h) => stageOf(h) === stage).length
    return k ? [`${k} ${says}`] : []
  }
  const parts = [
    ...count('not_seen', 'not seen again'),
    ...count('came_back', 'came back'),
    ...count('not_known', 'not known'),
    ...count('yours', over.length === 1 ? 'is yours to deploy' : 'yours to deploy'),
    ...count('nothing', 'changed nothing'),
    ...count('stopped', 'stopped'),
  ]
  return {
    title: !open.length
      ? 'No agent is at work'
      : [
          ...(asks ? [`${n(asks, true)} ${asks === 1 ? 'asks' : 'ask'} you`] : []),
          ...(work ? [`${n(work, !asks)} at work`] : []),
        ].join(', '),
    detail: !over.length ? '' : `Of ${over.length} done${parts.length ? `, ${and(parts, 6)}` : ''}.`,
  }
}

/**
 * The act whose version serves now, with where it goes back to: undoing an
 * older one would take away what came after it. Only when the worker gives it.
 */
export function undoOf(
  h: Hand,
  all: readonly Deployment[],
): { act: Acted; target: Deployment; serving: Deployment } | null {
  const serving = all.find((d) => d.current)
  const act = h.acts.find((a) => a.undo && a.deployment === serving?.id)
  const target = all.find((d) => d.id === act?.undo)
  return act && serving && target && target.id !== serving.id ? { act, target, serving } : null
}

/** The stretch its graph shows: a while before the trouble, to the end of what is watched. null: older than the day that is counted. */
export function stretchOf(given: Given, verify: Verify | null, now: number, day: { from: number; every: number }) {
  const down = (t: number) => Math.floor(t / day.every) * day.every
  const lead = Math.max(2 * day.every, Math.min(HOUR, (given.to - given.from) / 2))
  const from = down(given.from - lead)
  if (given.from < day.from) return null
  const end = Math.max(given.to, verify ? watchedTo(verify, now) + day.every : 0, isLate(given, now) ? 0 : now)
  return { from: Math.max(day.from, from), to: down(end) + day.every }
}
/** The least of a day that is still seen as a bar. */
const LEAST = 0.012
/** Where a bar stands in a day, in parts of it: what began after its last bar is at its end, and what was over before its first at the beginning. */
export function placeIn(
  span: { from: number; to: number },
  from: number,
  to: number,
): { before: number; wide: number } {
  const at = (t: number) => Math.min(1, Math.max(0, (t - span.from) / Math.max(1, span.to - span.from)))
  const before = Math.min(at(from), 1 - LEAST)
  return { before, wide: Math.max(LEAST, at(to) - before) }
}
/** Where its watching ends: what is over ended with its last look, whatever was planned. */
export const watchedTo = (v: Verify, now: number): number =>
  v.state === 'came_back' && v.backAt
    ? v.backAt
    : Math.max(v.since, v.state === 'verifying' ? v.until : (v.seen?.to ?? Math.min(v.until, now)))
/** Whether it was so long ago that "now" would make its trouble too small to see. */
const isLate = (given: Given, now: number): boolean => now - given.to > 6 * HOUR
