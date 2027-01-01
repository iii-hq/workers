/** What the screens say, from what the worker found: short, and only what is known. */

import type { Hue, StepState, Tone } from '@iii-dev/native-ui'
import type {
  Can,
  Card,
  Check,
  Entry,
  Item,
  Milestone,
  Outcome,
  Pending,
  Person,
  Problem,
  Pull,
  PullFacts,
  Ref,
} from './api'

export const count = (n: number, one: string, many = `${one}s`): string => `${n} ${n === 1 ? one : many}`

/** `a, b and c`. */
export const listed = (parts: readonly string[]): string =>
  parts.length < 2 ? (parts[0] ?? '') : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`

export const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase()
export const isMe = (p: Person | null | undefined, me: Person): boolean => !!p && same(p.login, me.login)

/** A name short enough for a line, else the login. */
export const nameOf = (p: Person): string => (p.name && p.name.length <= 16 ? p.name : p.login)
/** The same, from inside a sentence about the reader. */
export const whoOf = (p: Person, me: Person): string => (isMe(p, me) ? 'You' : nameOf(p))

/** `shop` of `acme/shop`. */
export const shortRepo = (repo: string): string => repo.split('/').pop() ?? repo
/** `#482`, or `acme/mailer#96` from another repository. */
export const refText = (r: Ref, from: string): string => (same(r.repo, from) ? `#${r.number}` : `${r.repo}#${r.number}`)

/** A label's colour on GitHub is any; here it is the nearest of six, or none for a grey. */
export function hueOf(color: string): Hue {
  const n = Number.parseInt(color, 16)
  if (color.length !== 6 || Number.isNaN(n)) return 'none'
  const [r, g, b] = [(n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255]
  const [max, min] = [Math.max(r, g, b), Math.min(r, g, b)]
  if (max - min < 0.12) return 'none'
  const d = max - min
  const at = (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60
  const near: [number, Hue][] = [
    [18, 'rose'],
    [65, 'amber'],
    [155, 'green'],
    [195, 'teal'],
    [240, 'blue'],
    [310, 'purple'],
  ]
  return near.find(([end]) => at < end)?.[1] ?? 'rose'
}

export interface Said {
  text: string
  tone: Tone
}

/** Who approved, or asked for a change: the reader first, so that `You and Mira` can begin a sentence. */
const spoke = (card: Card, me: Person, approved: boolean): string[] => {
  const all = (card.pr?.opinions ?? []).filter((o) => o.approved === approved).map((o) => o.who)
  return [...all.filter((p) => isMe(p, me)), ...all.filter((p) => !isMe(p, me))].map((p) => whoOf(p, me))
}
const approvers = (card: Card, me: Person): string[] => spoke(card, me, true)
const refusers = (card: Card, me: Person): string[] => spoke(card, me, false)
/** `Mira and you`: whose review it waits for. */
const waited = (all: readonly Person[], me: Person): string =>
  listed([...all.filter((p) => !isMe(p, me)).map(nameOf), ...(all.some((p) => isMe(p, me)) ? ['you'] : [])])

const broken = (card: Card): number => (card.pr ? card.pr.checks.failed + card.pr.checks.cancelled : 0)
/** `1 of 5 checks failed`, '' with no checks, or while nobody knows of them. */
function checksSaid(card: Card): string {
  const { total = 0, running = 0 } = card.pr?.checks ?? {}
  const all = count(total, 'check')
  const failed = broken(card)
  return failed ? `${failed} of ${all} failed` : running ? `${running} of ${all} running` : total ? `${all} passed` : ''
}

export type Step = 'answer' | 'review' | 'drafts' | 'fix' | 'merge'
/** What the person does next with it: the first of these that is so, null when nothing of it is up to them. */
export function stepOf(card: Card, me: Person): Step | null {
  const reason = card.waits?.reason
  if (reason === 'reply') return 'answer'
  if (reason === 'review') return 'review'
  if (!reason) return null
  if (card.pr?.draft && isMe(card.author, me)) return 'drafts'
  if (reason === 'checks' || reason === 'conflicts' || reason === 'changes') return 'fix'
  return reason === 'ready' ? 'merge' : null
}

/** The question itself, without who it is for. */
export function asked(text: string, max = 80): string {
  const line = text.replace(/\s+/g, ' ').trim()
  const end = line.indexOf('?')
  const start = end < 0 ? 0 : Math.max(line.lastIndexOf('. ', end), line.lastIndexOf('! ', end)) + 1
  const own = (end < 0 ? line : line.slice(start, end + 1)).replace(/^\s*(?:@[\w-]+[ ,:]*)+/, '').trim()
  return own.length > max ? `${own.slice(0, max - 1).trimEnd()}…` : own
}

/** Why it waits for the reader, or how it stands, in a row. */
export function why(card: Card, me: Person): Said {
  const pr = card.pr
  const waits = card.waits
  const who = waits?.who ? nameOf(waits.who) : null
  const mine = isMe(card.author, me)
  if (card.state === 'MERGED') return { text: 'Merged', tone: 'muted' }
  if (card.state === 'CLOSED') {
    const reason = card.reason === 'NOT_PLANNED' ? 'Not planned' : card.reason === 'DUPLICATE' ? 'Duplicate' : 'Done'
    return { text: card.kind === 'issue' ? reason : 'Closed, not merged', tone: 'muted' }
  }
  if (!pr) {
    const has = card.assignees.some((a) => isMe(a, me))
    const by = card.closers[0] ? `${refText(card.closers[0], card.repo)} closes it` : null
    if (waits?.reason === 'reply' && waits.question && who) {
      return { text: `${who} asks: ${asked(waits.text ?? '')}`, tone: 'warning' }
    }
    if (has) return { text: by ? `Yours, ${by}` : 'Yours, no pull request yet', tone: 'muted' }
    if (waits?.reason === 'reply' && who) return { text: `${who} wrote to you`, tone: 'warning' }
    if (by) return { text: by, tone: 'muted' }
    const names = card.assignees.map(nameOf)
    return {
      text: names.length ? `${listed(names.slice(0, 2))} ${names.length > 1 ? 'have' : 'has'} it` : '',
      tone: 'muted',
    }
  }
  const yes = approvers(card, me)
  const [no] = refusers(card, me)
  const size = pr.files > 1 || pr.additions + pr.deletions > 20 ? count(pr.files, 'file') : null
  const lines = count(Math.max(pr.additions, pr.deletions), 'line')
  if (waits?.reason === 'reply' && waits.question && who) {
    return { text: `${who} asks a question${waits.line ? ` on line ${waits.line}` : ''}`, tone: 'warning' }
  }
  if (waits?.reason === 'review') {
    const what = Math.max(pr.additions, pr.deletions) <= 10 ? lines : size
    return { text: `${who ? `${who} wants` : 'Waits for'} your review${what ? `, ${what}` : ''}`, tone: 'default' }
  }
  const checks = checksSaid(card)
  if (pr.draft) {
    if (pr.conflicts) return { text: 'Draft, has conflicts', tone: 'warning' }
    if (no) return { text: `Draft, ${no} asked for a change`, tone: 'warning' }
    return { text: checks ? `Draft, ${checks}` : 'Draft', tone: broken(card) ? 'danger' : 'muted' }
  }
  if (pr.conflicts) return { text: 'Has conflicts', tone: 'warning' }
  const ok = yes.length ? `${listed(yes.slice(0, 2))} approved` : null
  if (broken(card)) return { text: ok ? `${ok}, ${checks}` : checks, tone: 'danger' }
  if (no) return { text: `${no} asked for a change`, tone: 'warning' }
  if (waits?.reason === 'reply' && who) return { text: `${who} wrote to you`, tone: 'warning' }
  const lead = mine ? 'Yours, ' : ''
  if (pr.autoMerge) return { text: `${ok ?? 'Goes in by itself'}${ok ? ', goes in by itself' : ''}`, tone: 'muted' }
  if (pr.ready) return { text: ok || mine ? `${lead}${ok ? `${ok}, ` : ''}ready` : 'Ready', tone: 'success' }
  if (pr.checks.running) return { text: `${ok ? `${ok}, ` : ''}${checks}`, tone: 'muted' }
  if (pr.waitsFor.length) return { text: `Waits for ${waited(pr.waitsFor.slice(0, 2), me)}`, tone: 'muted' }
  return { text: ok ?? (mine ? 'Yours, no review yet' : 'No review yet'), tone: 'muted' }
}

/** Who approved it or asked for a change, in a sentence; empty when nobody did. */
export function opinionText(card: Card, me: Person): string {
  const no = refusers(card, me)
  if (no.length) return `${listed(no)} asked for a change.`
  const yes = approvers(card, me)
  return yes.length ? `${listed(yes)} approved.` : ''
}

/** How it stands, in two short sentences, from what a list knows. */
export function sayCard(card: Card, me: Person): string {
  const { pr, waits } = card
  const who = waits?.who ? nameOf(waits.who) : null
  if (!pr) {
    const by = card.closers[0]
    const has = card.assignees.some((a) => isMe(a, me))
    if (waits?.reason === 'reply' && who) return `${who} waits for your answer.`
    if (by) return `${has ? 'Yours. ' : ''}It closes by itself when ${refText(by, card.repo)} goes in.`
    return has ? 'Yours. No pull request yet.' : 'No pull request yet.'
  }
  const out: string[] = []
  if (isMe(card.author, me)) out.push('Yours.')
  if (waits?.reason === 'reply' && who) {
    out.push(
      waits.question ? `${who} asks a question${waits.line ? ` on line ${waits.line}` : ''}.` : `${who} wrote to you.`,
    )
  }
  if (waits?.reason === 'review') out.push(who ? `${who} asked for your review.` : 'It waits for your review.')
  // Their question says enough.
  const theirs =
    waits?.reason === 'reply' &&
    waits.question &&
    (card.pr?.opinions ?? []).every((o) => same(o.who.login, waits.who?.login ?? ''))
  const said = theirs ? '' : opinionText(card, me)
  if (said) out.push(said)
  if (pr.draft) out.push('It is a draft.')
  if (pr.conflicts) out.push('It has conflicts.')
  const { total, running } = pr.checks
  const failed = broken(card)
  if (failed) out.push(`${failed} of ${count(total, 'check')} failed.`)
  else if (running) out.push(`${running} of ${count(total, 'check')} still ${running === 1 ? 'runs' : 'run'}.`)
  else if (total) out.push(total === 1 ? 'Its check passed.' : `The ${total} checks passed.`)
  if (pr.ready) out.push('It can go in.')
  return out.join(' ')
}

export const kindIcon = (kind: 'pr' | 'issue') => (kind === 'pr' ? 'git-pull-request' : 'circle-dot')

export type Standing = 'bad' | 'running' | 'ok' | 'waits' | 'draft' | 'in' | 'closed'

/** What stands between a pull request and its branch, and one sentence for all of it. */
export function standing(
  card: Card,
  pull: Pull,
  me: Person,
  milestone: Milestone | null,
): { state: Standing; text: string } {
  const pr = card.pr
  if (card.state === 'MERGED') {
    const left =
      milestone && milestone.open > 0 ? ` ${milestone.title} still waits for ${count(milestone.open, 'other')}.` : ''
    return { state: 'in', text: `It is in ${pull.base}.${left}` }
  }
  if (card.state !== 'OPEN' || !pr) return { state: 'closed', text: 'It was closed without going in.' }
  const yes = approvers(card, me)
  const no = refusers(card, me)
  const out: string[] = []
  if (no.length) out.push(`${listed(no)} asked for a change.`)
  else if (yes.length) out.push(`${listed(yes)} approved.`)
  else if (pr.waitsFor.length) {
    out.push(`Waits for ${waited(pr.waitsFor, me)}.`)
  } else if (pr.draft) out.push('Nobody is asked to review it yet.')
  else if (pr.decision === 'REVIEW_REQUIRED') out.push('It needs an approval.')
  const { total, running } = pr.checks
  const failed = broken(card)
  if (failed) out.push(`${failed} of ${count(total, 'check')} failed.`)
  else if (running) out.push(`${running} of ${count(total, 'check')} still ${running === 1 ? 'runs' : 'run'}.`)
  else if (total) out.push(total === 1 ? 'Its check passed.' : `The ${total} checks passed.`)
  if (pr.conflicts) out.push(`It conflicts with ${pull.base}.`)
  if (pr.draft) return { state: 'draft', text: ['It is a draft.', ...out].join(' ') }
  const approved = !no.length && pr.decision !== 'REVIEW_REQUIRED' && pr.decision !== 'CHANGES_REQUESTED'
  const open = ['CLEAN', 'HAS_HOOKS', 'UNSTABLE'].includes(pull.mergeState)
  if (pull.inQueue) out.push(`It waits its turn in the queue of ${pull.base}.`)
  else if (pull.autoMethod) out.push('It goes in by itself when that is done.')
  else if (open && !failed && !running) out.push('It can go in.')
  else if (pull.mergeState === 'BEHIND') out.push(`It is behind ${pull.base}.`)
  else if (approved && !pr.conflicts && (failed || running))
    out.push(
      pull.openThreads
        ? `${count(pull.openThreads, 'thread')} ${pull.openThreads === 1 ? 'is' : 'are'} open.`
        : 'Nothing else is missing.',
    )
  else if (approved && !pr.conflicts && pull.mergeState === 'BLOCKED') {
    out.push(
      `A rule of ${pull.base} still holds it${pull.openThreads ? `, and ${count(pull.openThreads, 'thread')} ${pull.openThreads === 1 ? 'is' : 'are'} open` : ''}.`,
    )
  }
  const state = failed || pr.conflicts ? 'bad' : running ? 'running' : open && !no.length ? 'ok' : 'waits'
  return { state, text: out.join(' ') }
}

/** How the failed checks of a run ended, to tell a new failure from the old one. */
export const endsOf = (item: Item | null, run: number): string =>
  (item?.pull?.checks ?? [])
    .filter((c) => c.run === run && (c.outcome === 'failed' || c.outcome === 'cancelled'))
    .map((c) => `${c.name} ${c.completed}`)
    .join()

/** The runs that hold a pull request up, each once, by the name of its first broken check. */
export const brokenRuns = (pull: Pull): { run: number; name: string }[] => {
  const runs = new Map<number, string>()
  for (const { outcome, run, name } of pull.checks)
    if ((outcome === 'failed' || outcome === 'cancelled') && run && !runs.has(run)) runs.set(run, name)
  return [...runs].map(([run, name]) => ({ run, name }))
}

export type MergeStep = 'merge' | 'auto' | 'rerun' | 'queue' | 'no'

/** What the merge button does now, and why not when it can't. */
export function mergeStep(card: Card, pull: Pull, can: Can): { step: MergeStep; why: string } {
  const pr = card.pr
  if (!pr || card.state !== 'OPEN' || !can.merge) return { step: 'no', why: '' }
  if (pr.draft) return { step: 'no', why: 'It is still a draft.' }
  if (pr.conflicts) return { step: 'no', why: `Its conflicts with ${pull.base} have to be solved first.` }
  if (pull.queue) return { step: 'queue', why: `${pull.base} takes them in through a queue.` }
  if (['CLEAN', 'HAS_HOOKS', 'UNSTABLE'].includes(pull.mergeState)) return { step: 'merge', why: '' }
  if (broken(card)) {
    const names = [...new Set(pr.checks.broken.map((c) => c.name))]
    const few = names.length > 3 ? [...names.slice(0, 2), count(names.length - 2, 'other')] : names
    const why = `Not yet: ${listed(few) || 'a check'} failed.`
    return { step: can.autoMerge ? (brokenRuns(pull).length ? 'rerun' : 'auto') : 'no', why }
  }
  if (can.autoMerge) {
    const running = pull.checks.find((c) => c.outcome === 'running')
    return {
      step: 'auto',
      why: running ? `Not yet: ${running.name} still runs.` : `Not yet: ${pull.base} asks for more.`,
    }
  }
  if (pull.mergeState === 'BEHIND') return { step: 'no', why: `It is behind ${pull.base}.` }
  if (pull.mergeState === 'UNKNOWN') return { step: 'no', why: 'GitHub is still working out whether it can go in.' }
  return { step: 'no', why: `A rule of ${pull.base} holds it.` }
}

export const wayName = (method: string): string =>
  method === 'squash' ? 'Squash' : method === 'rebase' ? 'Rebase' : 'Merge'
export const waySay = (method: string, commits: number, base: string): string => {
  const its = commits === 1 ? 'Its commit' : commits ? `Its ${commits} commits` : 'Its commits'
  if (method === 'squash') return `${its} become${commits === 1 ? 's' : ''} one in ${base}.`
  if (method === 'rebase') return `${its} go${commits === 1 ? 'es' : ''} on top of ${base}, one by one.`
  return `${its} go${commits === 1 ? 'es' : ''} in as ${commits === 1 ? 'it is' : 'they are'}, with a merge commit.`
}

/** `9:50`, of a check that ended. */
export const took = (from: number | null, to: number | null): string => {
  if (from === null || to === null || to < from) return ''
  const s = Math.round((to - from) / 1000)
  const [h, m, sec] = [Math.floor(s / 3600), Math.floor((s % 3600) / 60), String(s % 60).padStart(2, '0')]
  return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`
}

/** `2 min ago`, in a sentence. */
export const ago = (ms: number): string => {
  const min = Math.floor(ms / 60_000)
  if (min < 1) return 'moments ago'
  return min < 60
    ? `${min} min ago`
    : min < 1440
      ? `${Math.floor(min / 60)} h ago`
      : `${count(Math.floor(min / 1440), 'day')} ago`
}

/** The worst first is what a person looks for; the rest keep their order. */
const ORDER: Record<Outcome, number> = { failed: 0, cancelled: 1, running: 2, passed: 3, skipped: 4 }
export const byOutcome = (checks: readonly Check[]): Check[] =>
  checks.slice().sort((a, b) => ORDER[a.outcome] - ORDER[b.outcome])
export const stepState = (o: Outcome): StepState =>
  o === 'passed'
    ? 'done'
    : o === 'failed'
      ? 'failed'
      : o === 'running'
        ? 'active'
        : o === 'cancelled'
          ? 'blocked'
          : 'skipped'

/** The checks by workflow, the one that needs a look first: how they went, in a few words. `at`: when that was read. */
export function flows(checks: readonly Check[], at: number | null): { title: string; end: string; state: StepState }[] {
  const by = new Map<string, Check[]>()
  for (const c of byOutcome(checks)) {
    const name = c.workflow ?? 'Other checks'
    by.set(name, [...(by.get(name) ?? []), c])
  }
  return [...by].map(([title, all]) => {
    const of = (...o: Outcome[]) => all.filter((c) => o.includes(c.outcome))
    const [bad, now, ok] = [of('failed', 'cancelled'), of('running'), of('passed')]
    const since = now.map((c) => c.started ?? at ?? 0).sort((a, b) => a - b)[0]
    const end = bad.length
      ? `${bad.length} of ${all.length} failed`
      : now.length
        ? [`${now.length} running`, took(since, at)].filter(Boolean).join(', ')
        : ok.length
          ? `${ok.length} passed`
          : 'Skipped'
    return { title, end, state: stepState(all[0].outcome) }
  })
}

/** `16 of 18 passed, 2 running`, of the newest commit. */
export const pipelineSaid = ({ total, passed, failed, cancelled, running }: PullFacts['checks']): string =>
  [
    `${passed} of ${total} passed`,
    failed + cancelled ? `${failed + cancelled} failed` : '',
    running ? `${running} running` : '',
  ]
    .filter(Boolean)
    .join(', ')

const MARKS = 8
/** A mark for each check. Of more than there is room for, each kind has its share, and never none: one that failed shows. */
export function ticksOf(passed: number, failed: number, running: number): Tone[] {
  const all = passed + failed + running
  const share = (n: number, room: number) =>
    all <= MARKS ? n : n && Math.min(room, Math.max(1, Math.round((n * MARKS) / all)))
  const kept = passed ? 1 : 0
  const bad = share(failed, MARKS - kept - (running ? 1 : 0))
  const going = share(running, MARKS - kept - bad)
  const good = all <= MARKS ? passed : passed && MARKS - bad - going
  const of = (n: number, tone: Tone): Tone[] => Array(n).fill(tone)
  return [...of(good, 'success'), ...of(bad, 'danger'), ...of(going, 'attention')]
}

/** This long after a push nothing may have started yet. */
const JUST = 2 * 60_000
/** Why there is no check on the newest commit: only what is known. */
export function noChecks(i: Item): { title: string; detail: string; conflicts?: true } {
  const { card, talk, readAt } = i
  const open = card.state === 'OPEN'
  if (i.problems.length)
    return { title: 'No checks', detail: 'GitHub kept something of this pull request back, so there may be some.' }
  if (open && card.pr?.conflicts) {
    return {
      title: 'No checks on this commit',
      detail: `It conflicts with ${i.pull?.base}, and GitHub starts no workflow of a pull request until that is solved.`,
      conflicts: true,
    }
  }
  const pushed = talk.filter((e) => e.kind === 'commits' || e.kind === 'force_pushed').map((e) => e.at ?? 0)
  if (open && (readAt ?? 0) - Math.max(card.created ?? 0, ...pushed) < JUST)
    return { title: 'No checks yet', detail: 'The newest commit is from moments ago: nothing started yet.' }
  return i.pull?.lastRun
    ? { title: 'No checks on this commit', detail: 'Nothing ran on it.' }
    : { title: 'No checks', detail: 'The newest commit has none.' }
}

/** A name for a check that may be long: `CI / Unit tests` keeps its end. */
export const checkName = (name: string): string => (name.length > 40 ? `…${name.slice(-39)}` : name)

/** One line of the conversation that is not somebody speaking. */
export function eventText(e: Entry, me: Person): { icon: string; text: string } | null {
  const who = whoOf(e.who, me)
  const target = e.target ? (isMe(e.target, me) ? 'you' : nameOf(e.target)) : 'somebody'
  const self = !!e.target && same(e.target.login, e.who.login)
  switch (e.kind) {
    case 'commits':
      return {
        icon: 'git-commit-horizontal',
        text:
          e.commits.length === 1
            ? `${who}: ${e.commits[0].headline}`
            : `${who} added ${count(e.commits.length, 'commit')}`,
      }
    case 'force_pushed':
      return { icon: 'git-commit-horizontal', text: `${who} rewrote the branch` }
    case 'review_requested':
      return { icon: 'eye', text: `${who} asked for ${target === 'you' ? 'your' : `${target}’s`} review` }
    case 'merged':
      return { icon: 'git-merge', text: `${who} merged it` }
    case 'closed': {
      const how = e.tie ? `${e.tie.kind === 'pr' ? 'Pull request ' : ''}#${e.tie.number} closed it` : `${who} closed it`
      return { icon: 'circle-check', text: e.state === 'NOT_PLANNED' ? `${how}, not planned` : how }
    }
    case 'reopened':
      return { icon: 'rotate-ccw', text: `${who} opened it again` }
    case 'ready':
      return { icon: 'git-pull-request', text: `${who} took it out of draft` }
    case 'draft':
      return { icon: 'git-pull-request', text: `${who} made it a draft` }
    case 'assigned':
      return { icon: 'user-round', text: self ? `${who} took it` : `${who} gave it to ${target}` }
    case 'unassigned':
      return { icon: 'user-round', text: self ? `${who} let it go` : `${who} took it from ${target}` }
    case 'milestoned':
      return { icon: 'milestone', text: `${who} put it in ${e.state ?? 'a milestone'}` }
    case 'demilestoned':
      return { icon: 'milestone', text: `${who} took it out of ${e.state ?? 'its milestone'}` }
    case 'auto_merge':
      return { icon: 'git-merge', text: `${who} asked for it to go in by itself` }
    case 'dismissed':
      return {
        icon: 'circle-x',
        text: `${who} dismissed ${e.target ? `${isMe(e.target, me) ? 'your' : `${target}’s`} review` : 'a review'}`,
      }
    case 'mentioned':
      return e.tie ? { icon: 'link', text: `${who} mentioned it in #${e.tie.number}, ${e.tie.title}` } : null
    default:
      return null
  }
}

export const fileName = (path: string): string => path.slice(path.lastIndexOf('/') + 1)
export const folderOf = (path: string): string => path.slice(0, path.lastIndexOf('/') + 1)

/** GitHub's code for a failure, in words that say what to do. */
export function failureText(code: string, message: string): { title: string; detail: string } {
  switch (code) {
    case 'not_signed_in':
      return {
        title: 'GitHub is not signed in here',
        detail: 'On the engine’s computer, run gh auth login, or give the github worker a token in its settings.',
      }
    case 'bad_token':
      return {
        title: 'GitHub refused the login',
        detail: 'It has expired or was taken back. Sign in again with gh auth login on the engine’s computer.',
      }
    case 'missing_scope':
      return { title: 'The login may not see this', detail: message }
    case 'saml':
      return { title: 'The organisation asks for its own sign-in', detail: message }
    case 'forbidden':
      return { title: 'GitHub did not allow it', detail: message }
    case 'head_moved':
      return { title: 'Somebody pushed since you looked', detail: 'Nothing was sent.' }
    case 'base_moved':
      return { title: 'It goes into another branch now', detail: 'Nothing was merged.' }
    case 'merge_unknown':
      return { title: 'GitHub isn’t ready for that yet', detail: 'Nothing was merged. Try again in a moment.' }
    case 'too_big':
      return {
        title: 'It is too big to show here',
        detail: 'More was written than this page takes at once. All of it is on GitHub.',
      }
    case 'not_found':
      return { title: 'It is not there', detail: 'It was deleted or moved, or this login can’t see it.' }
    case 'rate_limited':
      return { title: 'GitHub asks to wait', detail: 'The hour’s requests of this login are used up.' }
    case 'offline':
      return { title: 'GitHub did not answer', detail: 'The engine could not reach it.' }
    case 'gh_not_found':
      return {
        title: 'The engine’s computer has no gh',
        detail: 'The github worker talks to GitHub with it: install the GitHub CLI there.',
      }
    case 'token_unavailable':
    case 'token_not_found':
    case 'token_forbidden':
    case 'token_failed':
    case 'invalid_token_reference':
      return { title: 'The token could not be read', detail: message }
    case 'function_not_found':
      return { title: 'This needs a newer github worker', detail: 'Update it on the engine.' }
    case 'timeout':
      return { title: 'It took too long', detail: message }
    case 'unavailable':
      return { title: 'GitHub gave no answer', detail: 'See whether it is there before you do it again.' }
    default:
      if (/HTTP 50[0234]/.test(message))
        return {
          title: 'GitHub did not answer in time',
          detail: 'It is GitHub, not your connection. Try again in a moment.',
        }
      return { title: 'It didn’t work', detail: message }
  }
}

/** Why nothing of a repository is here, in its row. */
export const notRead = (p: Problem): string =>
  p.code === 'not_found' ? 'Not there, or you can’t see it' : failureText(p.code, p.message).title

/** What was open and not looked at, '' when all of it was. */
export const unread = (p: Pick<Pending, 'leftOut'>): string =>
  p.leftOut ? `${p.leftOut} more open ${p.leftOut === 1 ? 'one was' : 'ones were'} not looked at.` : ''

/**
 * The words for an empty list of what waits: that nothing does is only said
 * when all of it was read now. `old`: why there is no newer reading;
 * `chosen`: the person keeps this page to some repositories.
 */
export function nothing(
  p: Pick<Pending, 'leftOut' | 'problems' | 'repos'>,
  old: Problem | null,
  chosen: boolean,
): { title: string; detail: string; sure: boolean } {
  if (old) {
    const { title } = failureText(old.code, old.message)
    return { title: 'Nothing waited at the last look', detail: `${title}, so there may be more now.`, sure: false }
  }
  const lost = p.repos.filter((r) => r.problem).map((r) => r.repo)
  const unknown = [
    lost.length ? `${listed(lost.slice(0, 3))} could not be read.` : '',
    p.problems.length ? 'GitHub kept some of it back.' : '',
    unread(p),
  ]
    .filter(Boolean)
    .join(' ')
  if (unknown) return { title: 'Nothing waits in what was read', detail: unknown, sure: false }
  if (chosen)
    return { title: 'Nothing waits here', detail: 'Only the repositories you chose are looked at.', sure: true }
  return { title: 'Nothing waits for you', detail: 'New ones show here.', sure: true }
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const DAY = 86_400_000
/**
 * The day of a milestone: a date, which GitHub gives as that day in UTC. It
 * is never "today" here, since a script doesn't know the reader's zone, and
 * late only once the day is over everywhere, by the clock of the engine's
 * computer (`now`: when it was read).
 */
export function dueText(due: number, now: number | null): string {
  const d = new Date(due)
  const day = `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`
  return now !== null && now > Math.floor(due / DAY) * DAY + 1.5 * DAY ? `${day}, late` : day
}
