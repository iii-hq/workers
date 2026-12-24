/** What needs the person, in the order it matters. One sentence each. */

import { backSince, type Hand, isBack, isItself, onlyReads, stageOf } from './agents'
import type { Bars, Deployment, Env, Project, Vitals } from './api'
import {
  badStretches,
  beganAt,
  type Fresh,
  freshOf,
  isBad,
  isCounted,
  isUp,
  liveOf,
  loopingIn,
  looseBy,
  ownIn,
  type Serves,
  type State,
  servesOf,
  stateOf,
  sum,
} from './day'
import { beganText, type Ready, readyOf } from './versions'
import { and, called, DAY, grouped, HOUR, lasting, needsOf, shareText, stoppedAt } from './words'

export type NeedKind = 'failing' | 'changed' | 'back' | 'off' | 'part' | 'held' | 'question' | 'failed' | 'ready'

export interface Need {
  key: string
  kind: NeedKind
  env: Env
  /** Since when, where something says it. */
  since: number | null
  title: string
  detail: string
  deployment: Deployment | null
  agent: Hand | null
  ready: Ready | null
  /** Of one that just changed: what nobody can say yet. */
  fresh: Fresh | null
}

/** Something that is broken now, and not only waits. */
export const isBroken = (n: Need): boolean => n.kind === 'failing' || n.kind === 'back'
/** It asks something of the person, and isn't only told: what just changed keeps its place until there is a word of it. */
export const isUrgent = (n: Need): boolean => n.kind !== 'ready' && n.kind !== 'changed'

/** What is known of an environment beyond the summary: null where it can't be read, undefined until that is answered. */
export interface Known {
  bars?: Bars | null
  vitals?: Vitals | null
  deployments?: readonly Deployment[] | null
  /** How it is, where that was told already. */
  state?: State
}

/** The secrets a version waits for, each once. */
export const missingOf = (d: Deployment): string[] => [
  ...new Set(d.asks.flatMap((a) => (a.code === 'SECRET_MISSING' && a.name ? [a.name] : []))),
]

/** Production broken, broken again, off or partly up, production waiting, a question, another one broken, a version that didn't go up, one ready to. */
const RANK = (n: Need): number => {
  const prod = n.env.production
  if (n.kind === 'failing') return prod ? 0 : 3
  if (n.kind === 'changed') return prod ? 0.1 : 3.1
  if (n.kind === 'back') return prod ? 0.2 : 3.2
  if (n.kind === 'off') return 0.4
  if (n.kind === 'part') return 0.6
  if (n.kind === 'held') return prod ? 1 : 4
  if (n.kind === 'question') return 2
  if (n.kind === 'failed') return prod ? 3.5 : 4.5
  return 5
}

/** `1 request in 12 fails`. By no count of its own it is said without a number. null: no requests do. */
export function failsText(e: Env, known: Known = {}): string | null {
  const { bad, guess } = ownIn(e, known.bars ?? e.bars)
  return bad && (guess ? `Requests have failed since #${e.current?.number} came` : shareText(bad.errors, bad.requests))
}
/** What breaks, from what was read: never a guess at why. */
export function troubleOf(e: Env, known: Known = {}): string {
  if (e.startFailure && !e.startFailure.retrying) return 'It didn’t start'
  const [looping, live] = [loopingIn(e), liveOf(e)]
  if (looping.length) {
    const details = (known.vitals?.events ?? []).filter(
      (v) => v.at >= (live ?? 0) && v.worker && looping.includes(v.worker),
    )
    const memory = details.some((v) => /oom|out of memory|exit(ed)?( code)? 13[47]/i.test(v.detail))
    return `${and(looping)} ${looping.length > 1 ? 'keep' : 'keeps'} ${memory ? 'running out of memory' : 'restarting'}`
  }
  if (e.health?.status === 'down' || e.health?.status === 'stopped') return 'It doesn’t answer'
  return failsText(e, known) ?? 'It isn’t well'
}

/** `#56 is back, as #58`: what just came, and nothing of how it does. */
export function cameText(e: Env, known: Known = {}): string {
  const d = e.current
  const back = d?.type === 'rollback' && known.deployments?.find((x) => x.id === d.rollbackOf)
  return back ? `#${back.number} is back, as #${d.number}` : `#${d?.number} is live`
}
/** What failed until it came: `1 request in 12 failed, then #58 came`. null: no requests did. */
export function untilText(e: Env, known: Known): string | null {
  const { was: bad } = ownIn(e, known.bars ?? e.bars)
  return bad && `${shareText(bad.errors, bad.requests).replace(/fails?$/, 'failed')}, then #${e.current?.number} came`
}

/** What isn't up of one that is partly up, by name where it was read. */
export function partOf(known: Known = {}): string {
  const out = (known.vitals?.workers ?? []).filter((w) => !w.ready).map((w) => w.worker)
  return out.length ? `${and(out)} ${out.length > 1 ? 'aren’t' : 'isn’t'} ready` : 'Not every worker is ready'
}

/** The version it began with, and how much of it fails. */
export function troubleDetail(e: Env, known: Known, since: number | null): string {
  const out: string[] = []
  const all = known.deployments ?? (e.current ? [e.current] : [])
  // Said with a part of the answer it would be another cause a second later.
  const bars = known.bars ?? e.bars
  const began =
    since === null || known.deployments === undefined ? null : beganText(all, since, 6 * HOUR, looseBy(bars, since))
  if (began) out.push(began)
  const fails = failsText(e, known)
  // The title says it already when nothing else is known.
  if (fails && (loopingIn(e).length || e.health?.status === 'down')) out.push(`${fails}.`)
  return out.join(' ')
}

/** Each way this app says that something is wrong, as what was: since it came back it may have been well. */
const AGAIN: readonly [now: RegExp, then: string][] = [
  [/ keeps? running out of memory$/, ' ran out of memory again'],
  [/ keeps? restarting$/, ' restarted again'],
  [/ keeps? filling up$/, ' filled up again'],
  [/ doesn’t answer$/, ' stopped answering again'],
  [/ fails?$/, ' failed again'],
]
const again = (title: string): string | null => {
  const [now, then] = AGAIN.find(([now]) => now.test(title)) ?? []
  return now && then ? title.replace(now, then) : null
}
/** Nobody saw the problem itself again: its worker only wasn't ready. */
const unwell = (h: Hand) => !!h.verify && !isItself(h.verify) && 'It wasn’t well after what an agent did'
/** A problem that came back, by its name. */
export const pastOf = (h: Hand): string => unwell(h) || (again(h.title) ?? h.title)
/** The same where nothing beside it says that it is there again. */
export const cameBack = (h: Hand): string => unwell(h) || (again(h.title) ?? `Came back: ${h.title}`)
export const saidOf = (n: Need): string => (n.kind === 'back' && n.agent ? cameBack(n.agent) : n.title)
/** A day of it was well since it came back, by all that is counted: whoever wasn't there for it has nothing to do. */
export const isOver = (h: Hand, env: Env, bars: Bars, now: number): boolean =>
  now - (backSince(h) ?? now) >= DAY && servesOf(env, bars) === 'well' && !badStretches(bars).length
/** The one whose problem is there again, until it is taken up: an agent has it once more, or another version serves. */
export const backOf = (env: Env, all: readonly Hand[]): Hand | null =>
  all.find((h) => {
    const at = backSince(h) ?? Infinity
    return (
      h.environmentId === env.id &&
      isBack(h) &&
      (env.current?.finishedAt ?? 0) <= at &&
      !all.some((x) => x.environmentId === env.id && (x.startedAt ?? 0) > at && !onlyReads(x))
    )
  }) ?? null

export function needsOfAll(
  projects: readonly Project[],
  agents: readonly Hand[],
  known: (envId: string) => Known = () => ({}),
  /** The one that is told as back there: not one that is over, or put away. */
  back: (env: Env) => Hand | null = (env) => backOf(env, agents),
): Need[] {
  const out: Need[] = []
  const blank = { deployment: null, agent: null, ready: null, fresh: null }
  const byId = new Map(projects.flatMap((p) => p.envs.map((e) => [e.id, e] as const)))
  for (const project of projects) {
    for (const env of project.envs) {
      const k = known(env.id)
      const bars = k.bars ?? env.bars
      const state = k.state ?? stateOf(env, bars)
      const fresh = state === 'changed' && freshOf(env, bars)
      if (fresh) {
        out.push({
          ...blank,
          key: `changed:${env.id}`,
          kind: 'changed',
          env,
          since: liveOf(env),
          title: cameText(env, k),
          detail: fresh.says,
          fresh,
          deployment: env.current,
        })
      } else if (state === 'failing') {
        const since = beganAt(bars, k.vitals, env)
        out.push({
          ...blank,
          key: `failing:${env.id}`,
          kind: 'failing',
          env,
          since,
          title: troubleOf(env, k),
          detail: troubleDetail(env, k, since),
          deployment: env.current,
        })
      } else if (env.production && env.status === 'stopped' && env.ownerOnly) {
        // Nobody of the team turned it off: iii cloud's own list of what needs a person has it too.
        out.push({
          ...blank,
          key: `off:${env.id}`,
          kind: 'off',
          env,
          since: null,
          title: 'It is stopped',
          detail: 'Ask an owner of the team.',
        })
      } else if (env.production && env.status === 'active' && env.current && servesOf(env, bars) === 'part') {
        out.push({
          ...blank,
          key: `part:${env.id}`,
          kind: 'part',
          env,
          since: null,
          title: partOf(k),
          detail: `#${env.current.number} serves without ${k.vitals ? 'it' : 'all of it'}.`,
          deployment: env.current,
        })
      }
      const latest = env.latest
      if (latest?.status === 'needs_action' && env.status === 'active') {
        out.push({
          ...blank,
          key: `held:${latest.id}`,
          kind: 'held',
          env,
          since: latest.createdAt,
          title: `#${latest.number} ${needsOf(latest)}`,
          detail: env.current ? `#${env.current.number} serves until then.` : 'Nothing serves until then.',
          deployment: latest,
        })
      } else if (latest?.status === 'failed' && env.status === 'active') {
        out.push({
          ...blank,
          key: `failed:${latest.id}`,
          kind: 'failed',
          env,
          since: latest.finishedAt ?? latest.createdAt,
          title: `#${latest.number} didn’t go live`,
          detail: `It stopped ${stoppedAt(latest)}. ${env.current ? `#${env.current.number} still serves.` : 'Nothing serves.'}`,
          deployment: latest,
        })
      }
    }
    const ready = readyOf(project)
    if (ready) {
      out.push({
        ...blank,
        key: `ready:${ready.to.id}:${ready.from.current?.id}`,
        kind: 'ready',
        env: ready.to,
        since: ready.from.current?.finishedAt ?? null,
        title: `${project.name} has something new waiting on ${ready.from.name}`,
        detail: ready.from.current?.message ?? '',
        deployment: ready.from.current,
        ready,
      })
    }
  }
  for (const agent of agents) {
    const env = agent.environmentId ? byId.get(agent.environmentId) : undefined
    if (!env) continue
    if (agent === back(env)) {
      const failing = out.find((n) => n.kind === 'failing' && n.env.id === env.id)
      // One trouble is one card: the one that shows how much of it fails.
      if (failing) {
        failing.agent = agent
        failing.detail = [failing.detail, 'It came back after what an agent did.'].filter((x) => x).join(' ')
      } else
        out.push({
          ...blank,
          key: `again:${agent.handoff}`,
          kind: 'back',
          env,
          since: backSince(agent),
          title: pastOf(agent),
          detail: agent.verify?.note ?? '',
          agent,
        })
    }
    if (stageOf(agent) !== 'asks') continue
    out.push({
      ...blank,
      key: `question:${agent.handoff}`,
      kind: 'question',
      env,
      since: agent.since,
      title: agent.question ?? 'It needs an answer to go on',
      detail: `An agent, about ${called(env)}`,
      agent,
    })
  }
  return out.sort((a, b) => RANK(a) - RANK(b) || (a.since ?? 0) - (b.since ?? 0) || a.key.localeCompare(b.key))
}

/** The versions being made now. */
export const goingOf = (projects: readonly Project[]): { env: Env; deployment: Deployment }[] =>
  projects.flatMap((p) =>
    p.envs.flatMap((env) =>
      env.latest && ['queued', 'in_progress'].includes(env.latest.status) ? [{ env, deployment: env.latest }] : [],
    ),
  )

/** What there is to go by: who needs a person, and what of it all was read. */
export interface Heard {
  needs: readonly Need[]
  projects: readonly Project[]
  state?: (e: Env) => State
  serves?: (e: Env) => Serves
  /** What isn't among the projects, or is old: a team by its name. `at`: when it was last read; null: never. */
  unread?: readonly { name: string; at: number | null }[]
  now?: number
}
export interface Head {
  title: string
  detail: string
  /** The mark beside it: `well` only where all of it was read, and all of it is. */
  mark: 'well' | 'changed' | 'part' | 'unread'
}
const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)
const number = (k: number) => ['none', 'one', 'two', 'three', 'four', 'five', 'six'][k] ?? String(k)
const areIs = (names: readonly string[], what: string): string | null =>
  names.length ? `${and(names)} ${names.length > 1 ? 'are' : 'is'} ${what}.` : null

/**
 * The one sentence that says how everybody is, on every first page and on Home: `2 need you`, `Nothing needs you`.
 * A person reads it and puts the phone away: what wasn't read is in it by its name, and `everything` is said only
 * where all of it was read and is well.
 */
export function headline(of: Heard): Head {
  const { needs, projects, state = stateOf, serves = servesOf, unread = [], now = 0 } = of
  const envs = projects.flatMap((p) => p.envs)
  const urgent = needs.filter(isUrgent)
  const rest = envs.filter((e) => !urgent.some((u) => u.env.id === e.id))
  const live = rest.filter((e) => e.current && e.status === 'active')
  // Asked once of each: there may be ninety.
  const each = live.map((e) => serves(e))
  const are = (how: Serves) => live.filter((_, i) => each[i] === how).map(called)
  // Those whose requests alone aren't counted are named by their team.
  const lost = live.filter((e) => serves(e) === 'unread' && !isUp(e)).map(called)
  const dark = [...unread.filter((u) => u.at === null).map((u) => u.name), ...lost]
  const old = unread.filter((u) => u.at !== null)
  const since = old.length
    ? `${and(old.map((u) => u.name))} ${old.length > 1 ? 'were' : 'was'} last read ${lasting(now - Math.min(...old.map((u) => u.at ?? 0)))} ago`
    : ''
  const [fresh, quiet] = [are('changed'), are('quiet')]
  const some = [
    // The title names them where there is nothing worse to say.
    fresh.length
      ? urgent.length || dark.length || old.length
        ? `${and(fresh)} just changed.`
        : `Whether ${fresh.length > 1 ? 'they work' : 'it works'} isn’t known yet.`
      : null,
    quiet.length ? `No request was counted in ${and(quiet)} since ${quiet.length > 1 ? 'they' : 'it'} changed.` : null,
    areIs(are('part'), 'partly up'),
    areIs(are('starting'), 'starting'),
    areIs(rest.filter((e) => e.production && state(e) === 'stopped').map(called), 'stopped'),
  ].filter((x): x is string => !!x)
  // A project keeps the name it has: only what isn't one begins with a capital.
  const cant = dark.length
    ? `${dark[0] === unread.find((u) => u.at === null)?.name ? cap(and(dark, 2)) : and(dark, 2)} can’t be read`
    : ''
  if (!urgent.length) {
    const well = are('well').length
    const all = well === live.length
    const mark =
      cant || since ? 'unread' : all ? 'well' : well + fresh.length + quiet.length === live.length ? 'changed' : 'part'
    const calm = fresh.length
      ? `${and(fresh, 2)} just changed`
      : !needs.length
        ? 'Nothing needs you'
        : all
          ? 'Nothing is wrong'
          : 'Nothing is urgent'
    const how = !live.length
      ? envs.some((e) => e.status === 'stopped')
        ? 'Nothing is live.'
        : 'Nothing is live yet.'
      : all
        ? 'Everything that is live answers.'
        : well
          ? 'The rest answers.'
          : ''
    const detail =
      cant || since
        ? [
            cant && since && `${since}.`,
            since ? 'Nothing needed you then.' : live.length > lost.length && 'Nothing else needs you.',
            ...some,
          ]
        : all
          ? [how, ...some]
          : [...some, how]
    return { title: cant || since || calm, detail: detail.filter((x) => x).join(' '), mark }
  }
  const n = (kind: NeedKind) => urgent.filter((x) => x.kind === kind).length
  const parts = [
    n('failing') && `${number(n('failing'))} ${n('failing') === 1 ? 'is' : 'are'} failing`,
    n('back') && `${number(n('back'))} came back`,
    n('off') && `${number(n('off'))} ${n('off') === 1 ? 'is' : 'are'} stopped`,
    n('part') && `${number(n('part'))} ${n('part') === 1 ? 'is' : 'are'} partly up`,
    n('held') && `${number(n('held'))} ${n('held') === 1 ? 'waits' : 'wait'}`,
    n('question') && (n('question') === 1 ? 'an agent asks' : `${number(n('question'))} agents ask`),
    n('failed') && `${number(n('failed'))} didn’t go live`,
  ].filter((x): x is string => !!x)
  const well = are('well').length
  const tail = [
    ...some,
    well &&
      (well === rest.length && !dark.length && !old.length
        ? 'The rest is well.'
        : `${cap(number(well))} ${well === 1 ? 'is' : 'are'} well.`),
    cant && `${cant}.`,
    since && `${since}.`,
  ]
  return {
    title: `${dark.length || old.length ? 'At least ' : ''}${urgent.length} ${urgent.length === 1 ? 'needs' : 'need'} you`,
    detail: [`${cap(parts.join(', '))}.`, ...tail].filter((x) => x).join(' '),
    mark: cant || since ? 'unread' : 'part',
  }
}

/** What a day without a story is called: quiet only where all of it was read, and no request failed. */
export function quietText(of: Heard & { bars: (e: Env) => Bars }): string {
  const { projects, state = stateOf, unread = [], bars } = of
  const envs = projects.flatMap((p) => p.envs)
  const failing = envs.filter((e) => state(e) === 'failing').map(called)
  if (failing.length) return `${and(failing)} ${failing.length > 1 ? 'are' : 'is'} failing.`
  const live = envs.filter((e) => e.current && e.status === 'active')
  if (unread.length || live.some((e) => state(e) === 'unread')) return 'Nothing stands out in what was read.'
  if (live.some((e) => ['part', 'back', 'changed', 'quiet'].includes(state(e)) || sum(bars(e).errors) > 0))
    return 'Nothing stands out.'
  return envs.some((e) => isCounted(bars(e))) ? 'A quiet day: no request failed.' : 'No visits were counted.'
}

/** How many of a day's requests failed, when it is worth a word: `79 of 836 failed`. */
export function failedText(b: Bars): string | null {
  const [requests, errors] = [sum(b.requests), sum(b.errors)]
  return isBad(requests, errors) ? `${grouped(errors)} of ${grouped(requests)} failed` : null
}
