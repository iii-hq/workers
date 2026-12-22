/**
 * "Is it live?" on the screen of a message: what iii cloud runs of the project
 * the message is about, as an answer to give (design/cloud.md 3.7). It reads
 * the same `cloud` as the project's line, which is kept up to date. The
 * context of the message is a photo of when it came: only what doesn't age is
 * taken from it, the title of the commit that is live and where a change went
 * up. Free of React.
 */

import { type CloudView, type LineStep, type LineTone, lineOf } from './cloud-line'
import type { CloudEnvironment, CloudProject, MessageChange, MessageContext } from './types'

export interface CloudAnswer {
  id: string
  /** Its name, for when the project is linked to several. */
  name: string
  /** `live`: up; `way`: a deployment; `here`: commits that wait; `unsure`: nobody can tell. */
  shape: 'live' | 'way' | 'here' | 'unsure'
  tone: LineTone
  /** What the mark holds. */
  sign: 'check' | 'up' | 'cut' | '!' | '?' | (string & {})
  /** Whether something is live beside it. */
  serving: boolean
  title: string
  fact: string
  /** The six steps, while a deployment runs. */
  steps: LineStep[]
  /** Where what is live opens. Only when that is the answer: beside "Not live yet" it would open the old one. */
  visit: string | null
  /** The sentence for the box; null when the person had better write it. */
  reply: string | null
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`
const NOT_YET = "Not yet, it isn't live."

/** "09:00" today, "yesterday at 09:00", "Dec 20 at 09:00": the viewer's clock. */
export function sinceText(at: number, now: number): string {
  const d = new Date(at)
  const time = d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
  const days = Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(at).setHours(0, 0, 0, 0)) / 86_400_000)
  if (days <= 0) return time
  return `${days === 1 ? 'yesterday' : d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })} at ${time}`
}

/** The address as a person writes it, and only one a browser may open. */
function addressOf(url: string | null): { href: string; host: string } | null {
  if (!url || !/^https?:\/\//.test(url)) return null
  return { href: url, host: url.replace(/^https?:\/\//, '').replace(/\/+$/, '') }
}

function waitingCommits(e: CloudEnvironment): { count: number; here: number } {
  const count = e.not_live?.count ?? 0
  return { count, here: Math.max(0, count - (e.not_live?.on_github ?? 0)) }
}

/** The title of the commit that is live, when the message's context knew this same deployment. */
function titleOf(p: CloudProject, context: MessageContext | null | undefined): string | null {
  const known = context?.cloud?.find((c) => c.project === p.name && c.environment === p.environment?.name)
  return known?.live && known.live.deployment === p.environment?.live?.number ? (known.live.changes?.[0] ?? null) : null
}

function answerOf(p: CloudProject, context: MessageContext | null | undefined, now: number): CloudAnswer | null {
  const e = p.environment
  if (!e) return null
  const line = lineOf(p)
  const loud = line.stations.find((s) => s.loud)
  const address = addressOf(e.url)
  const number = e.live ? `#${e.live.number}` : null
  const since = line.since == null ? null : sinceText(line.since, now)
  const base = { id: p.id, name: p.name, serving: e.live != null, steps: [], visit: null }
  const visit = e.live ? (address?.href ?? null) : null

  // Up and in trouble, or stopped: a ready-made "yes" would mislead.
  if (loud?.at === 'live')
    return { ...base, shape: 'live', tone: loud.tone, sign: '!', title: loud.title, fact: loud.detail, visit, reply: null }

  if (loud?.at === 'way' && loud.tone === 'run')
    return {
      ...base,
      shape: 'way',
      tone: 'run',
      sign: 'up',
      title: 'On its way',
      fact: `#${e.latest?.number} ${e.latest?.stage ? `at ${loud.detail}` : loud.detail.toLowerCase()}`,
      steps: loud.ring.length > 1 ? loud.ring : [],
      reply: `It's on its way: #${e.latest?.number} is ${e.latest?.stage === 'build' ? 'building' : 'deploying'} now.`,
    }

  if (loud?.at === 'way' && loud.tone !== 'ink')
    return { ...base, shape: 'way', tone: loud.tone, sign: loud.tone === 'stuck' ? 'cut' : '!', title: 'Not live yet', fact: `${loud.title}. ${loud.detail}`, reply: NOT_YET }

  const { count, here } = waitingCommits(e)
  if (loud) {
    const up = count - here
    const where = here === 0 ? `on GitHub${e.branch ? `, ${e.branch}` : ''}` : up === 0 ? 'on this machine' : `: ${here} on this machine, ${up} on GitHub`
    return {
      ...base,
      shape: here > 0 ? 'here' : 'way',
      tone: 'ink',
      sign: count > 99 ? '99+' : String(count),
      title: 'Not live yet',
      fact: `${plural(count, 'commit')}${where.startsWith(':') ? '' : ' '}${where}`,
      // Only when all of them are here: the sentence goes to somebody else.
      reply: up === 0 ? 'Not yet. The changes are on my machine.' : NOT_YET,
    }
  }

  if (!number) return { ...base, shape: 'live', tone: 'idle', sign: '', title: 'Not live yet', fact: 'No deployment is live', reply: NOT_YET }

  // Git couldn't count what isn't up: not the same as nothing.
  if (!e.not_live) {
    const title = titleOf(p, context)
    const what = [number, title].filter(Boolean).join(', ')
    return {
      ...base,
      shape: 'unsure',
      tone: 'idle',
      sign: '?',
      title: "Can't tell which change",
      fact: `Live now: ${what}${since ? `, since ${since}` : ''}`,
      reply: title ? `Live now is "${title}"${since ? `, since ${since}` : ''}. Is that the one?` : null,
    }
  }
  return {
    ...base,
    shape: 'live',
    tone: 'ok',
    sign: 'check',
    title: since ? `Live since ${since}` : 'Live',
    fact: [number, address?.host].filter(Boolean).join(', '),
    visit,
    reply: `Yes, live${since ? ` since ${since}` : ''}${address ? `: ${address.host}` : '.'}`,
  }
}

export interface CloudKnows {
  answers: CloudAnswer[]
  /** When it is from, while iii cloud doesn't answer: then there is no sentence to use. */
  asOf: number | null
}

/** The card's answers, one per project of iii cloud. Null where there is nothing to say: no worker, no link, no answer yet. */
export function cloudKnows(view: CloudView | null, context: MessageContext | null | undefined, now: number): CloudKnows | null {
  if (view?.kind !== 'lines') return null
  const answers = view.projects.map((p) => answerOf(p.project, context, now)).filter((a): a is CloudAnswer => a != null)
  if (answers.length === 0) return null
  return { answers: view.asOf ? answers.map((a) => ({ ...a, reply: null })) : answers, asOf: view.asOf }
}

/**
 * Whether a change is live, in words; null when nobody knows, and then nothing is said. "Not live yet" was true when the
 * message came: it is said only while the same deployments are still the ones that serve.
 */
export function upWord(live: MessageChange['live'], view: CloudView | null, context: MessageContext | null | undefined): string | null {
  if (live == null || view?.kind !== 'lines' || view.asOf) return null
  const projects = view.projects.map((p) => p.project)
  if (live) {
    const p = projects.find((x) => x.name === live.project)
    // Rolled back to before it: no longer up.
    if (!p?.environment?.live || p.environment.live.number < live.deployment) return null
    return `Live in ${projects.length > 1 ? `${live.project} ` : ''}#${live.deployment}`
  }
  const same = projects.every((p) => {
    const then = context?.cloud?.find((c) => c.project === p.name && c.environment === p.environment?.name)
    return then != null && (then.live?.deployment ?? null) === (p.environment?.live?.number ?? null)
  })
  return same ? 'Not live yet' : null
}
