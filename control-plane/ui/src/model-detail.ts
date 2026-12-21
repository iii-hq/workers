/**
 * The detail's rules (work-B §6, empresa §1.8) and the stop preview's blast
 * classes (work-B §7), free of React: the lens (origin, path, fans), its
 * sentences, the status chips, the origin link's words and the tags.
 */

import { isTerminalAgent, isTicket, ORIGIN_WORD, originKey, type OriginKey, terminalAgentWord, terminalStatus, ticketKey, ticketTitle } from './company'
import { kindWord, managedByIii, pathOf, stateWord } from './model'
import { isScheduled, nextRun } from './model-work'
import { isOutside, outsideKind, outsideTitle } from './model-outside'
import type { ActivityDetail, Explain, GraphResponse, OriginLink, Preview, PreviewItem } from './types'

// --- message and the footer ------------------------------------------------

/** The Message box is for agents that take messages (the capability `message`). */
export function takesMessages(activity: Pick<ActivityDetail, 'capabilities' | 'kind'>): boolean {
  return activity.capabilities.includes('message') && (activity.kind.startsWith('agent') || isTerminalAgent(activity.kind))
}

/** "Open chat" is offered for agent sessions the chat can reach. */
export function hasChat(activity: Pick<ActivityDetail, 'kind'>): boolean {
  return activity.kind.startsWith('agent')
}

export function managementChip(activity: Pick<ActivityDetail, 'management'> & { kind?: string; attributes?: Record<string, unknown> | null }): string {
  if (activity.kind === 'container') return 'Docker'
  if (activity.kind && isOutside(activity as never)) return 'Outside iii'
  if (activity.management === 'adopted') return 'Adopted'
  if (activity.kind && isTerminalAgent(activity.kind)) return 'In a terminal'
  return managedByIii(activity) ? 'Managed' : 'Watched'
}

const ENDED_STATES = ['completed', 'stopped', 'failed']

/** The word of the detail's mast: live words for what lives, the same ended words for what ended. */
export function mastWord(activity: Pick<ActivityDetail, 'kind' | 'provider' | 'observed_state' | 'health' | 'attention_count'> & { reason?: string | null }): string {
  const live = !ENDED_STATES.includes(activity.observed_state)
  if (live && isTerminalAgent(activity.kind)) return terminalStatus(activity, activity.attention_count > 0).word
  if (live && isScheduled(activity) && (activity.observed_state === 'waiting' || activity.observed_state === 'running')) return 'Scheduled'
  return stateWord(activity.observed_state)
}

/** "next run in 5 min" for a schedule that waits for its next run; nothing for anything else. */
export function mastNextRun(activity: Pick<ActivityDetail, 'kind' | 'provider' | 'observed_state' | 'next_run_at'>, now: number): string | null {
  if (!isScheduled(activity) || (activity.observed_state !== 'waiting' && activity.observed_state !== 'running')) return null
  return nextRun(activity, now)
}

/** The origin chip of the status line: shown when the origin is not You. */
export function originChip(startedFrom: string | null | undefined): string | null {
  const key = originKey(startedFrom)
  if (!key || key === 'you') return null
  return `From ${ORIGIN_WORD[key]}`
}

/** What the origin link says, by origin (empresa §1.6, last column). */
export function originLinkWord(key: OriginKey | null, ticket?: string): string | null {
  switch (key) {
    case 'chat':
      return 'Open chat'
    case 'slack':
      return 'Open in Slack'
    case 'telegram':
      return 'Open in Telegram'
    case 'whatsapp':
      return 'Open in WhatsApp'
    case 'email':
      return 'Open mail'
    case 'ticket':
      return ticket ? `Open ${ticket}` : 'Open ticket'
    case 'schedule':
      return 'Open schedule'
    case 'cloud':
      return 'Open in iii cloud'
    case 'terminal':
      return 'Open pane'
    default:
      return null
  }
}

/** The link of an origin, with its word; nothing when the control plane resolved none. */
export function originAction(origin: OriginLink | null, ticket?: string): { word: string; link: NonNullable<OriginLink['link']> } | null {
  if (!origin?.link) return null
  const word = originLinkWord(originKey(origin.started_from), ticket)
  return word ? { word, link: origin.link } : null
}

/** The activity a link points at inside this Console (`page_id` is this page), or null. */
export function ownActivityId(link: OriginLink['link'], pageId: string): string | null {
  const id = link?.page_id === pageId ? link.context?.activity_id : null
  return typeof id === 'string' && id ? id : null
}

// --- the lens -------------------------------------------------------------------------

export interface LensPill {
  id: string
  name: string
  kind: string
  /** The starter ended: struck through, hollow glyph. */
  ended?: boolean
  note?: string
}

export interface LensOrigin {
  /** you | chat | … | outside (watched or unknown starter). */
  key: OriginKey | 'outside'
  label: string
}

export interface LensModel {
  origin: LensOrigin
  /** Starters from the root down, not including this item. */
  steps: LensPill[]
  self: LensPill
  /** The starter is gone: the mark of an orphan. */
  cut: boolean
  children: LensPill[]
  usedBy: LensPill[]
}

export function lensOrigin(activity: Pick<ActivityDetail, 'management' | 'started_from' | 'from_cloud'>, ownerType: string): LensOrigin {
  if (!managedByIii(activity) && !activity.started_from) return { key: 'outside', label: 'Outside iii' }
  let key = originKey(activity.started_from)
  if (!key) key = activity.from_cloud ? 'cloud' : ownerType === 'user' ? 'you' : ownerType === 'schedule' ? 'schedule' : null
  if (!key) return { key: 'outside', label: 'Outside iii' }
  return { key, label: ORIGIN_WORD[key] }
}

/** Children (`spawned_by` this one) and consumers, from the graph around it. */
export function fansOf(id: string, graph: GraphResponse | null, explain: Explain): { children: LensPill[]; usedBy: LensPill[] } {
  const nodes = new Map((graph?.nodes ?? []).map((n) => [n.id, n]))
  const pill = (nodeId: string, name: string): LensPill => {
    const n = nodes.get(nodeId)
    return { id: nodeId, name: n?.label ?? name, kind: n?.kind ?? 'other', note: n?.name && n.label !== n.name ? n.name : undefined }
  }
  const children: LensPill[] = []
  for (const e of graph?.edges ?? []) {
    if (e.relation === 'spawned_by' && e.target_id === id) {
      const n = nodes.get(e.source_id)
      children.push(pill(e.source_id, n?.name ?? 'Activity'))
    }
  }
  const usedBy = explain.dependents.map((d) => pill(d.activity_id, d.name))
  return { children, usedBy }
}

export function lensOf(activity: ActivityDetail, explain: Explain, graph: GraphResponse | null): LensModel {
  const path = pathOf(explain)
  const selfEntry = path[path.length - 1]
  const starters = path.slice(0, -1)
  const orphan = explain.reason.code === 'orphan' || activity.parent_ended === true
  const steps: LensPill[] = starters.map((p, i) => ({ id: p.id, name: p.name, kind: p.kind, ended: orphan && i === starters.length - 1 }))
  const { children, usedBy } = fansOf(activity.id, graph, explain)
  return {
    origin: lensOrigin(activity, explain.initiated_by.owner_type),
    steps,
    self: { id: selfEntry?.id ?? activity.id, name: activity.label, kind: activity.kind, note: activity.name },
    cut: orphan,
    children,
    usedBy,
  }
}

const NUMBER_WORDS = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine']

function count(n: number): string {
  return NUMBER_WORDS[n] ?? String(n)
}

function runsInside(n: number): string | null {
  if (n === 0) return null
  return n === 1 ? 'One thing runs inside it.' : `${count(n)} things run inside it.`
}

/** The sentence under the lens: each origin and each case has its own. */
export function lensSentence(activity: ActivityDetail, lens: LensModel, parent: { kind: string; name: string } | null, port: number | null): string {
  const inside = runsInside(lens.children.length)
  const join = (head: string) => (inside ? `${head} ${inside}` : head)
  if (isTerminalAgent(activity.kind)) return join('Started in a terminal.')
  // A saved schedule says who saved it; with nothing to say it falls through to the origin's sentence.
  if (isScheduled(activity)) {
    if (parent) return join(`Your ${kindWord(parent.kind)} saved it.`)
    if (lens.origin.key === 'you') return join('You saved this schedule.')
  }
  if (lens.origin.key === 'outside') return 'It was running before iii saw it. iii does not know who started it.'
  if (lens.cut) return `Its ${parent ? kindWord(parent.kind).toLowerCase() : 'starter'} ended and nothing uses it. Stopping it breaks nothing.`
  if (parent && isTicket(parent.kind)) return join(`You put ${ticketKey(parent)} in its hands.`)
  switch (lens.origin.key) {
    case 'slack':
    case 'telegram':
    case 'whatsapp':
    case 'email':
      return join(`You asked for it from ${lens.origin.label}. Its answers go back to the same thread.`)
    case 'chat':
      return join('You asked for it in Chat.')
    case 'schedule':
      return join('A schedule started it.')
    case 'cloud':
      return join(`Started from iii cloud as ${a(kindWord(activity.kind))}.`)
    case 'terminal':
      return join('Started in a terminal.')
    default:
      break
  }
  if (port != null && lens.usedBy.length > 0) {
    const others = lens.usedBy.length === 1 ? 'one other uses it' : `${count(lens.usedBy.length).toLowerCase()} others use it`
    return `${parent ? `Your ${kindWord(parent.kind)} started it.` : 'You started it.'} It listens on :${port}, and ${others}.`
  }
  if (activity.kind.startsWith('agent') && !parent) return join('You started it.')
  return join(parent ? `Your ${kindWord(parent.kind)} started it.` : 'You started it.')
}

function a(word: string): string {
  return /^[aeiou]/i.test(word) ? `an ${word}` : `a ${word}`
}

/** The ticket in the path, when the item sits under one. */
export function ticketOf(lens: LensModel): { key: string; title: string } | null {
  for (const s of lens.steps) {
    if (isTicket(s.kind)) return { key: ticketKey({ name: s.name }), title: ticketTitle({ name: s.name }) }
  }
  return null
}

/** A pill in the lens reads "KAN-7 Ticket title" for a ticket, else its name. */
export function pillText(p: LensPill): { head: string; tail: string | null } {
  if (isTicket(p.kind)) return { head: ticketKey({ name: p.name }), tail: ticketTitle({ name: p.name }) }
  if (isTerminalAgent(p.kind)) return { head: terminalAgentWord({ label: p.name, name: p.name }), tail: null }
  return { head: p.name, tail: p.note ?? null }
}

// --- detail states (§6.2) --------------------------------------------------------------

export type DetailMood = 'loading' | 'finished' | 'disconnected' | 'observed' | 'live' | 'outside' | 'outside_ended'

export function detailMood(activity: Pick<ActivityDetail, 'kind' | 'management' | 'observed_state'> & { attributes?: Record<string, unknown> | null }): DetailMood {
  if (isOutside(activity)) return ['completed', 'stopped', 'failed'].includes(activity.observed_state) && activity.kind !== 'container' ? 'outside_ended' : 'outside'
  if (!managedByIii(activity)) return 'observed'
  if (activity.observed_state === 'unknown') return 'disconnected'
  if (['completed', 'stopped', 'failed'].includes(activity.observed_state)) return 'finished'
  return 'live'
}

/** "It finished 4m ago" needs the age from the caller; without one it just says it finished. */
export function finishedHeadline(ago: string): string {
  return !ago ? 'It finished' : ago === 'just now' ? 'It finished just now' : `It finished ${ago} ago`
}

/** Where a message to this agent can be followed: its chat, or for a terminal agent its pane. */
export function messageBoxCopy(activity: Pick<ActivityDetail, 'kind'>): { open: 'chat' | 'pane'; openLabel: string; note: string } {
  return isTerminalAgent(activity.kind)
    ? { open: 'pane', openLabel: 'Open pane', note: 'It reads it at its next step. The whole conversation is in its terminal pane.' }
    : { open: 'chat', openLabel: 'Open chat', note: 'It reads it at its next step. The whole conversation is in Chat.' }
}

// --- the preview's blast (§7) ------------------------------------------------------------

export type BlastEffect = 'stop' | 'keep' | 'aff' | 'skip' | 'uses'

export interface BlastTag {
  effect: BlastEffect
  text: string
}

/** What an action will do to what it touches: "Will run", "Will pause", "Will stop". */
export function willWord(verb: string): string {
  return ['run', 'pause', 'resume', 'restart'].includes(verb) ? `Will ${verb}` : 'Will stop'
}

/** The first tile's hint: memory only fits what stops running; Run and Resume say what starts. */
function willHint(verb: string, memory: string | null): string {
  if (verb === 'run') return 'Starts a run now'
  if (verb === 'resume') return 'Runs on its schedule again'
  return memory ?? 'Nothing running'
}

/** True when the action deletes the item: the Stop of a saved schedule (the machine says `deleted`; an older one does not). */
export function deletesItem(item: Pick<PreviewItem, 'effect'>, verb: string, kind?: string | null): boolean {
  return item.effect != null ? item.effect === 'deleted' : verb === 'stop' && kind === 'schedule'
}

export const DELETES_SCHEDULE = 'Deletes the saved schedule: it will not run again.'

/** The tag a row shows while the preview is open. */
export function blastTag(effect: BlastEffect, port?: number | null, verb = 'stop'): BlastTag {
  switch (effect) {
    case 'stop':
      return { effect, text: willWord(verb) }
    case 'keep':
      return { effect, text: 'Kept · shared' }
    case 'aff':
      return { effect, text: port != null ? `Loses :${port}` : 'Loses its target' }
    case 'uses':
      return { effect, text: port != null ? `Uses :${port}` : 'Uses it' }
    default:
      return { effect, text: 'Skipped' }
  }
}

export interface BlastTile {
  effect: 'stop' | 'keep' | 'aff' | 'skip'
  n: number
  word: string
  hint: string
}

/** The four tiles of the panel, in the order of the board. */
export function blastTiles(preview: Preview, verb: string, memory: string | null): BlastTile[] {
  return [
    { effect: 'stop', n: preview.will_apply.length, word: willWord(verb), hint: willHint(verb, memory) },
    { effect: 'keep', n: preview.kept_shared.length, word: 'Kept', hint: 'Used by other work' },
    { effect: 'aff', n: preview.impacted.length, word: 'Lose their target', hint: 'Something they use stops' },
    { effect: 'skip', n: preview.skipped.length, word: 'Skipped', hint: "Can't do this" },
  ]
}

/** The panel's title: "Stop Agent session?", "Pause background work?", "Stop unused work?". */
export function previewHeadline(action: string, target: { selector?: string }, title: string): string {
  if (target.selector === 'background') return 'Pause background work?'
  if (target.selector === 'unused') return 'Stop unused work?'
  const verb = action.charAt(0).toUpperCase() + action.slice(1)
  return `${verb} ${title}?`
}

/** The note a bulk action carries above its tiles. */
export function bulkNote(target: { selector?: string }): string | null {
  return target.selector === 'background' ? 'Agent sessions you started and work that waits for you are not background work.' : null
}

/** The confirm button: always carries the count; Pause is primary, Stop destructive. */
export function confirmLabel(action: string, n: number): string {
  return `${action.charAt(0).toUpperCase() + action.slice(1)} ${n}`
}

export function isDestructive(action: string): boolean {
  return action === 'stop' || action === 'close' || action === 'restart'
}

/** The line under "Include shared work": who loses what. */
export function sharedNote(kept: PreviewItem[], verb: string): string | null {
  const first = kept[0]
  if (!first) return null
  const rest = kept.length > 1 ? ` and ${kept.length - 1} more` : ''
  return `Also ${verb} ${first.name}${rest}. Work that uses ${kept.length === 1 ? 'it' : 'them'} would lose ${kept.length === 1 ? 'it' : 'them'}.`
}

/** What a settled command says: "Stopped 3", "Paused 2". */
export function doneHeadline(action: string, n: number): string {
  const past: Record<string, string> = { stop: 'Stopped', pause: 'Paused', resume: 'Resumed', restart: 'Restarted', close: 'Closed' }
  return `${past[action] ?? 'Done'} ${n}`
}

/** The blast lens of a one-target preview: the target, what it takes down with it, and who uses what is kept. */
export function blastLens(
  preview: Preview,
  targetId: string,
  title: string,
  names: ReadonlyMap<string, { label: string; kind: string }>,
): LensModel {
  const seen = new Set<string>([targetId])
  const children: LensPill[] = []
  for (const item of [...preview.will_apply, ...preview.kept_shared, ...preview.impacted, ...preview.skipped]) {
    if (seen.has(item.activity_id)) continue
    seen.add(item.activity_id)
    const known = names.get(item.activity_id)
    children.push({ id: item.activity_id, name: item.label ?? known?.label ?? item.name, kind: known?.kind ?? 'other', note: item.name })
  }
  const usedBy: LensPill[] = []
  for (const item of preview.kept_shared) {
    for (const id of item.used_by ?? []) {
      if (seen.has(id)) continue
      seen.add(id)
      const known = names.get(id)
      usedBy.push({ id, name: known?.label ?? 'Other work', kind: known?.kind ?? 'other', note: known ? undefined : id })
    }
  }
  return {
    origin: { key: 'you', label: 'You' },
    steps: [],
    self: { id: targetId, name: title, kind: names.get(targetId)?.kind ?? 'other' },
    cut: false,
    children,
    usedBy,
  }
}

const PAST: Record<string, string> = { stop: 'stopped', pause: 'paused', resume: 'resumed', restart: 'restarted', close: 'closed' }
const ING: Record<string, string> = { stop: 'Stopping', pause: 'Pausing', resume: 'Resuming', restart: 'Restarting', close: 'Closing' }

export function progressive(action: string, n: number): string {
  return `${ING[action] ?? 'Working on'} ${n}…`
}

/** The refusals of work-B §7 in their words; anything else falls back to the control plane's own. */
export function refusalCopy(
  code: string,
  message: string,
  action: string,
  title: string,
): { headline: string; detail: string; next: 'again' | 'close' | 'policies' } {
  const did = PAST[action] ?? 'changed'
  if (code === 'preview_expired') return { headline: 'This preview expired', detail: `Work changed since it was made. Nothing was ${did}.`, next: 'again' }
  if (code === 'not_found') return { headline: 'It is no longer there', detail: `The ${title} ended before you confirmed. Nothing else was ${did}.`, next: 'close' }
  return { headline: 'Refused', detail: message || 'The control plane did not allow this.', next: code === 'forbidden' ? 'policies' : 'close' }
}

// --- what runs outside iii (mensagens.md §5.2 to §5.4, §6) ----------------------------------------

/** The StatusPanel of an outside row's detail: what it is and what iii can do about it. */
export function outsideDetailPanel(activity: Pick<ActivityDetail, 'kind' | 'attributes' | 'observed_state' | 'capabilities'> & { process?: { pid?: number } | null }): { headline: string; detail: string } {
  const kind = outsideKind(activity as never)
  const cwd = typeof activity.attributes?.cwd === 'string' ? activity.attributes.cwd : null
  if (activity.observed_state === 'completed' || activity.observed_state === 'stopped' || activity.observed_state === 'failed') {
    if (kind !== 'container') return { headline: 'It ended outside iii', detail: 'Its process is gone. This stays in History; nothing was running for iii to clean up.' }
  }
  switch (kind) {
    case 'agent':
      return activity.capabilities.includes('open')
        ? { headline: 'Running in another terminal', detail: "It runs in a background session you can open. iii can't type into it: answering happens there. You can stop it from here." }
        : { headline: 'Answer it in the terminal where it runs', detail: `It runs in another terminal${cwd ? `, in ${cwd}` : ''}, not in tmux, so iii can't type into it: answering and approving happen there. You can stop it from here.` }
    case 'container':
      return { headline: 'Not from iii compose', detail: "Started by Docker itself or another tool. iii can stop and restart it; its settings stay with Docker." }
    case 'process':
      return { headline: "iii didn't start this", detail: 'Found by how much of this machine it uses. iii can stop it, not restart it.' }
    default:
      return { headline: "iii didn't start this", detail: 'Found by the port it holds. iii can stop it, not restart it.' }
  }
}

/** The sentence under the lens for something outside iii. */
export function outsideSentence(activity: Pick<ActivityDetail, 'kind' | 'attributes' | 'started_at'> & { name: string }, now: number): string {
  const kind = outsideKind(activity as never)
  const cwd = typeof activity.attributes?.cwd === 'string' ? activity.attributes.cwd : null
  const ago = activity.started_at != null ? `, started ${Math.max(0, Math.round((now - activity.started_at) / 3600000))} h ago` : ''
  if (kind === 'agent') return `Found by its process: ${outsideTitle(activity as never).title}${cwd ? ` in ${cwd}` : ''}. iii didn't start it.`
  if (kind === 'container') return `Container ${activity.name}${ago}. Docker started it, not iii.`
  return `${outsideTitle(activity as never).title}${ago}. iii didn't start it.`
}
