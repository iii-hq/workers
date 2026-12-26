/**
 * "Is it live?" on the screen of a message (design/cloud.md 3.7). The machine says which change the message asks about
 * and where it is (`brief.live`), checked against production at every reading. A message that doesn't ask has no card,
 * and one whose change nobody can tell has no answer: what the project has live is said as that, and never as the change
 * (D-347). The project's line gives what is around the answer: its place on the way, trouble, and iii cloud not answering. Free of React.
 */

import { type CloudView, type LineStep, type LineTone, lineOf } from './cloud-line'
import { hhmm, monthDay } from './dates'
import type { CloudProject, MessageBrief, MessageChange, MessageContext, MessageLive, MessageLiveNow } from './types'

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
}

/** "09:00" today, "yesterday at 09:00", "Dec 20 at 09:00": the viewer's clock. */
export function sinceText(at: number, now: number): string {
  const days = Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(at).setHours(0, 0, 0, 0)) / 86_400_000)
  if (days <= 0) return hhmm(at)
  return `${days === 1 ? 'yesterday' : monthDay(at)} at ${hhmm(at)}`
}

/** "#41, since 09:00": what production serves now. */
function servesText(p: CloudProject, now: number): string {
  const live = p.environment?.live
  if (!live) return 'nothing'
  const at = live.at ? Date.parse(live.at) : Number.NaN
  return `#${live.number}${Number.isNaN(at) ? '' : `, since ${sinceText(at, now)}`}`
}

/** "Production runs #41 · Add coupons isn't live yet": what the machine says of `p` while it still is what serves. */
function runsText(p: CloudProject, runs: MessageLiveNow | null | undefined): string | null {
  if (!runs || runs.project !== p.name || runs.deployment !== p.environment?.live?.number) return null
  const { count, not_live: titles = [] } = runs
  const said = `Production runs #${runs.deployment}`
  if (!count) return said
  return `${said} · ${count === 1 && titles[0] ? `${titles[0]} isn't live yet` : `${count} change${count === 1 ? " isn't" : "s aren't"} live yet`}`
}

/** Which change it is, nobody can tell: what is live, and no word on the change. */
function unsure(p: CloudProject, now: number, live: MessageLive, who?: string | null): CloudAnswer {
  const runs = live.answer === 'unknown' && !live.commit ? runsText(p, live.now) : null
  return {
    id: p.id,
    name: p.name,
    shape: 'unsure',
    tone: 'idle',
    sign: '?',
    serving: p.environment?.live != null,
    title: !runs ? "Can't tell which change" : who ? `Which change does ${who} mean?` : 'Which change is it?',
    change: null,
    fact: runs ?? `Live now: ${servesText(p, now)}`,
    steps: [],
    visit: null,
  }
}

function answerOf(p: CloudProject, live: MessageLive, now: number): CloudAnswer {
  const change = live.commit?.title || null
  const loud = lineOf(p).stations.find((s) => s.loud)
  const base = { id: p.id, name: p.name, change, serving: p.environment?.live != null, steps: [], visit: null }

  if (live.answer === 'live') {
    // Only an address a browser may open.
    const visit = live.url && /^https?:\/\//.test(live.url) ? live.url : null
    // Up and in trouble, or stopped.
    if (loud?.at === 'live') return { ...base, shape: 'live', tone: loud.tone, sign: '!', title: loud.title, fact: `It is in ${servesText(p, now)}`, visit }
    return {
      ...base,
      shape: 'live',
      tone: 'ok',
      sign: 'check',
      title: 'Live now',
      fact: `In ${servesText(p, now)}`,
      visit,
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
    }
  }
  return { ...base, shape: 'here', tone: 'ink', sign: 'wait', title: 'Not live yet', fact: base.serving ? `Live now: ${servesText(p, now)}` : 'Nothing is live yet' }
}

export interface CloudKnows {
  answers: CloudAnswer[]
  /** When it is from, while iii cloud doesn't answer. */
  asOf: number | null
  /** It can be told as it is. Not when it is old, when nobody can tell, nor of a change that is up and in trouble. */
  sure: boolean
}

/** Something went live after the machine checked the change: its answer waits for the next reading. */
function overtaken(p: CloudProject, live: MessageLive): boolean {
  const [went, read] = [Date.parse(p.environment?.live?.at ?? ''), Date.parse(live.read_at ?? '')]
  return went > read
}

/**
 * The card's answer. Null when the message doesn't ask whether something is live, or there is nothing to say of it: no
 * worker, no link, no production. `who` asks.
 */
export function cloudKnows(view: CloudView | null, brief: MessageBrief | null | undefined, now: number, who?: string | null): CloudKnows | null {
  const live = brief?.live
  if (!live || view?.kind !== 'lines') return null
  const projects = view.projects.map((p) => p.project).filter((p) => p.environment)
  const asked = ['live', 'moving', 'not_live'].includes(live.answer) ? projects.find((p) => p.name === live.project) : undefined
  const answers = asked && !overtaken(asked, live) ? [answerOf(asked, live, now)] : (asked ? [asked] : projects).map((p) => unsure(p, now, live, who))
  if (answers.length === 0) return null
  return { answers, asOf: view.asOf, sure: view.asOf == null && answers.every((a) => a.sign !== '?' && a.sign !== '!') }
}

/**
 * What to say back, one sentence for the whole screen: the machine writes it from the same answer the card shows. None
 * for a message that asks whether something is live while its card can't tell it as it is, or has nothing to check it by.
 */
export const readyReply = (brief: MessageBrief | null | undefined, knows: CloudKnows | null): string | null => (brief?.live && !knows?.sure ? null : brief?.reply || null)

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
