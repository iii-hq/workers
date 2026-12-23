/** What needs the person, in the order it matters. One sentence each. */

import { type Hand, stageOf } from './agents'
import type { Bars, Deployment, Env, Project, Vitals } from './api'
import { beganAt, failingNow, isBad, type State, stateOf, sum } from './day'
import { changeBefore, type Ready, readyOf } from './versions'
import { and, called, grouped, HOUR, lasting, needsOf, shareText, stoppedAt } from './words'

export type NeedKind = 'failing' | 'held' | 'question' | 'failed' | 'ready'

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
}

/** What is known of an environment beyond the summary: null where it can't be read, undefined until that is answered. */
export interface Known {
  bars?: Bars | null
  vitals?: Vitals | null
  deployments?: readonly Deployment[] | null
}

/** The secrets a version waits for, each once. */
export const missingOf = (d: Deployment): string[] => [
  ...new Set(d.asks.flatMap((a) => (a.code === 'SECRET_MISSING' && a.name ? [a.name] : []))),
]

/** Production broken, production waiting, a question, another one broken, a version that didn't go up, one ready to. */
const RANK = (n: Need): number => {
  const prod = n.env.production
  if (n.kind === 'failing') return prod ? 0 : 3
  if (n.kind === 'held') return prod ? 1 : 4
  if (n.kind === 'question') return 2
  if (n.kind === 'failed') return prod ? 3.5 : 4.5
  return 5
}

/** What breaks, from what was read: never a guess at why. */
export function troubleOf(e: Env, known: Known = {}): string {
  if (e.startFailure && !e.startFailure.retrying) return 'It didn’t start'
  const looping = e.health?.looping ?? []
  if (looping.length) {
    const details = (known.vitals?.events ?? []).filter((v) => v.worker && looping.includes(v.worker))
    const memory = details.some((v) => /oom|out of memory|exit(ed)?( code)? 13[47]/i.test(v.detail))
    return `${and(looping)} ${looping.length > 1 ? 'keep' : 'keeps'} ${memory ? 'running out of memory' : 'restarting'}`
  }
  if (e.health?.status === 'down') return 'It doesn’t answer'
  const bad = failingNow(known.bars ?? e.bars)
  return bad ? shareText(bad.errors, bad.requests) : 'It isn’t well'
}

/** The version it began with, and how much of it fails. */
export function troubleDetail(e: Env, known: Known, since: number | null): string {
  const out: string[] = []
  const all = known.deployments ?? (e.current ? [e.current] : [])
  // Said with a part of the answer it would be another cause a second later.
  const change = since === null || known.deployments === undefined ? null : changeBefore(all, since, 6 * HOUR)
  if (change && since !== null) {
    out.push(`It began ${lasting(since - (change.finishedAt as number))} after #${change.number} went live.`)
  }
  const bad = failingNow(known.bars ?? e.bars)
  // The title says it already when nothing else is known.
  if (bad && (e.health?.looping.length || e.health?.status === 'down')) {
    out.push(`${shareText(bad.errors, bad.requests)}.`)
  }
  return out.join(' ')
}

export function needsOfAll(
  projects: readonly Project[],
  agents: readonly Hand[],
  known: (envId: string) => Known = () => ({}),
): Need[] {
  const out: Need[] = []
  const blank = { deployment: null, agent: null, ready: null }
  const byId = new Map(projects.flatMap((p) => p.envs.map((e) => [e.id, e] as const)))
  for (const project of projects) {
    for (const env of project.envs) {
      const k = known(env.id)
      const state = stateOf(env, k.bars ?? env.bars)
      if (state === 'failing') {
        const since = beganAt(k.bars ?? env.bars, k.vitals)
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
    if (stageOf(agent) !== 'asks' || !env) continue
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

/** `One is failing, one waits. The rest is well.` */
export function headline(
  needs: readonly Need[],
  projects: readonly Project[],
  state: (e: Env) => State = stateOf,
): { title: string; detail: string } {
  const envs = projects.flatMap((p) => p.envs)
  const urgent = needs.filter((n) => n.kind !== 'ready')
  const ready = needs.length - urgent.length
  const n = (kind: NeedKind) => urgent.filter((x) => x.kind === kind).length
  const number = (k: number) => ['none', 'one', 'two', 'three', 'four', 'five', 'six'][k] ?? String(k)
  const parts = [
    n('failing') && `${number(n('failing'))} ${n('failing') === 1 ? 'is' : 'are'} failing`,
    n('held') && `${number(n('held'))} ${n('held') === 1 ? 'waits' : 'wait'}`,
    n('question') && (n('question') === 1 ? 'an agent asks' : `${number(n('question'))} agents ask`),
    n('failed') && `${number(n('failed'))} didn’t go live`,
  ].filter((x): x is string => !!x)
  const rest = envs.filter((e) => !urgent.some((u) => u.env.id === e.id))
  const well = rest.filter((e) => ['well', 'going'].includes(state(e))).length
  const unread = rest.filter((e) => state(e) === 'unread').length
  const tail = [
    well && (well === rest.length ? 'The rest is well.' : `${number(well)} ${well === 1 ? 'is' : 'are'} well.`),
    unread && `${number(unread)} can’t be read.`,
  ].filter((x): x is string => !!x)
  const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)
  if (!urgent.length) {
    const live = envs.filter((e) => e.current && e.status === 'active').length
    return {
      title: ready ? 'Nothing is wrong' : 'Nothing needs you',
      detail: !live ? 'Nothing is live yet.' : unread ? cap(tail.join(' ')) : 'Everything that is live answers.',
    }
  }
  return {
    title: `${urgent.length} ${urgent.length === 1 ? 'needs' : 'need'} you`,
    detail: `${cap(parts.join(', '))}. ${tail.map(cap).join(' ')}`.trim(),
  }
}

/** How many of a day's requests failed, when it is worth a word: `79 of 836 failed`. */
export function failedText(b: Bars): string | null {
  const [requests, errors] = [sum(b.requests), sum(b.errors)]
  return isBad(requests, errors) ? `${grouped(errors)} of ${grouped(requests)} failed` : null
}
