/**
 * "Is it live?" on the screen of a message (design/cloud.md 3.7). The machine says which change the message asks about
 * and where it is (`brief.live`), checked against production at every reading. A message that doesn't ask has no card,
 * and one whose change nobody can tell has no answer: what the project has live says nothing of a change. The project's
 * line gives what is around the answer: its place on the way, trouble, and iii cloud not answering. Free of React.
 */

import { type CloudView, type LineStep, type LineTone, lineOf } from './cloud-line'
import type { CloudProject, MessageBrief, MessageChange, MessageContext, MessageLive } from './types'

export interface CloudAnswer {
  id: string
  /** Its name, for when the project is linked to several. */
  name: string
  /** `live`: up; `way`: in a deployment; `here`: it waits; `unsure`: nobody can tell. */
  shape: 'live' | 'way' | 'here' | 'unsure'
  tone: LineTone
  /** What the mark holds. */
  sign: 'check' | 'up' | 'wait' | '!' | '?'
  /** Whether something is live beside it. */
  serving: boolean
  title: string
  /** The change the answer is about: the title of its commit, as text. */
  change: string | null
  fact: string
  /** The six steps, while a deployment runs. */
  steps: LineStep[]
  /** Where what is live opens, only when that is the answer. */
  visit: string | null
  /** The sentence for the box; null when the person had better write it. */
  reply: string | null
}

/** "09:00" today, "yesterday at 09:00", "Dec 20 at 09:00": the viewer's clock. */
export function sinceText(at: number, now: number): string {
  const d = new Date(at)
  const time = d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
  const days = Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(at).setHours(0, 0, 0, 0)) / 86_400_000)
  if (days <= 0) return time
  return `${days === 1 ? 'yesterday' : d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })} at ${time}`
}

/** The address as a person writes it, and only one a browser may open. */
function addressOf(url: string | null | undefined): { href: string; host: string } | null {
  if (!url || !/^https?:\/\//.test(url)) return null
  return { href: url, host: url.replace(/^https?:\/\//, '').replace(/\/+$/, '') }
}

/** "#41, since 09:00": what production serves now. */
function servesText(p: CloudProject, now: number): string {
  const live = p.environment?.live
  if (!live) return 'nothing'
  const at = live.at ? Date.parse(live.at) : Number.NaN
  return `#${live.number}${Number.isNaN(at) ? '' : `, since ${sinceText(at, now)}`}`
}

/** Which change it is, nobody can tell: what is live, and no word on the change. */
function unsure(p: CloudProject, now: number): CloudAnswer {
  return {
    id: p.id,
    name: p.name,
    shape: 'unsure',
    tone: 'idle',
    sign: '?',
    serving: p.environment?.live != null,
    title: "Can't tell which change",
    change: null,
    fact: `Live now: ${servesText(p, now)}`,
    steps: [],
    visit: null,
    reply: null,
  }
}

function answerOf(p: CloudProject, live: MessageLive, lang: string | null | undefined, now: number): CloudAnswer {
  const change = live.commit?.title || null
  const loud = lineOf(p).stations.find((s) => s.loud)
  const base = { id: p.id, name: p.name, change, serving: p.environment?.live != null, steps: [], visit: null, reply: null }
  // The person who wrote reads the sentence: it is only there in the language it is written in.
  const said = (text: string) => (lang === 'en' ? text : null)

  if (live.answer === 'live') {
    const address = addressOf(live.url)
    const visit = address?.href ?? null
    // Up and in trouble, or stopped: a ready-made "yes" would mislead.
    if (loud?.at === 'live') return { ...base, shape: 'live', tone: loud.tone, sign: '!', title: loud.title, fact: `It is in ${servesText(p, now)}`, visit }
    return {
      ...base,
      shape: 'live',
      tone: 'ok',
      sign: 'check',
      title: 'Live now',
      fact: `In ${servesText(p, now)}`,
      visit,
      reply: said(address ? `Yes, it's live: ${address.host}` : "Yes, it's live."),
    }
  }
  if (live.answer === 'moving') {
    const running = loud?.at === 'way' && loud.tone === 'run'
    return {
      ...base,
      shape: 'way',
      tone: 'run',
      sign: 'up',
      title: 'On its way',
      fact: running ? `#${live.deployment} ${p.environment?.latest?.stage ? `at ${loud.detail}` : loud.detail.toLowerCase()}` : `In #${live.deployment}`,
      steps: running && loud.ring.length > 1 ? loud.ring : [],
      reply: said(`It's on its way: #${live.deployment} is ${live.stage === 'build' ? 'building' : 'deploying'} now.`),
    }
  }
  return { ...base, shape: 'here', tone: 'ink', sign: 'wait', title: 'Not live yet', fact: base.serving ? `Live now: ${servesText(p, now)}` : 'Nothing is live yet', reply: said("Not yet, it isn't live.") }
}

export interface CloudKnows {
  answers: CloudAnswer[]
  /** When it is from, while iii cloud doesn't answer: then there is no sentence to use. */
  asOf: number | null
}

/** Something went live after the machine checked the change: its answer waits for the next reading. */
function overtaken(p: CloudProject, live: MessageLive): boolean {
  const [went, read] = [Date.parse(p.environment?.live?.at ?? ''), Date.parse(live.read_at ?? '')]
  return went > read
}

/**
 * The card's answer. Null when the message doesn't ask whether something is live, or there is nothing to say of it: no
 * worker, no link, no production.
 */
export function cloudKnows(view: CloudView | null, brief: MessageBrief | null | undefined, now: number): CloudKnows | null {
  const live = brief?.live
  if (!live || view?.kind !== 'lines') return null
  const projects = view.projects.map((p) => p.project).filter((p) => p.environment)
  const asked = ['live', 'moving', 'not_live'].includes(live.answer) ? projects.find((p) => p.name === live.project) : undefined
  const answers = asked && !overtaken(asked, live) ? [answerOf(asked, live, brief?.lang, now)] : (asked ? [asked] : projects).map((p) => unsure(p, now))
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
