import { observerActivityPairKey } from '@/components/observer-activity/grouping'
import {
  activityFromObserverRecord,
  type ObserverRegistration,
} from '@/components/observer-activity/model'
import { isTroubleOver } from '@/lib/model-trouble'
import { observerNoticeHeadline } from '@/lib/observer-notice'
import { notificationBindingId } from '@/lib/sessions/entry-mapper'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  SystemMessage,
  UserMessage,
} from '@/types/chat'
import { type FlatTimelineRow, rowEntryIds } from './transcript-window'
import { type Fold, holdsMore, QUESTION_IDS } from './turn-folds'

/**
 * Which short updates of a chat a newer reply has replaced. The rule is
 * T3 Code's (`selectSupersededTurnFoldUpdateIds`, see ade/NOTICE), read from
 * iii's messages.
 */

/** From this length on a reply is a finding, not an update: it never folds. */
export const UPDATE_MAX_CHARS = 120

/** A question may still wait for an answer, whoever wrote after it. */
const QUESTION_RE = /[?？؟]/

/** The calls that change files, by what iii (`touches` in ide/src/turns.rs) and
 *  the agents' harnesses name them. */
const FILE_CHANGE_RE =
  /^(?:coder::(?:(?:create|update|delete)-file|move|scaffold-worker)|shell::fs::(?:write|sed|rm|mv)|claude-code::(?:Edit|MultiEdit|Write|NotebookEdit)|codex::apply_patch|agent::(?:edit|delete|move))$/

const LOST: ReadonlySet<string | undefined> = new Set([
  'delivery_failed',
  'expired',
  'invalidated',
])

export interface SupersededUpdates {
  /** Every message that folds: the updates, and what led to each of them. */
  folded: ReadonlySet<string>
  /** The replies among them, which are what the line counts. */
  updates: ReadonlySet<string>
}

/** What one wake, or one message of the person, set off. */
interface Run {
  ids: string[]
  updates: string[]
  /**
   * What the wake was about (`sourceOf`). Null for a run that answers the
   * person, and for one whose reply can speak for more: neither folds.
   */
  source: string | null
  /** Something in it must stay in sight, so all of it does. */
  stays: boolean
  replied: boolean
  /** Its last row is a reply the agent ended on. */
  ended: boolean
}

/** They say when, and not what the agent waits for. */
const CLOCKS: ReadonlySet<string> = new Set([
  'harness::on-timer',
  'cron::on-tick',
])

/** The same text whatever order an agent wrote the fields in. */
function keyOf(parts: unknown[]): string {
  return JSON.stringify(parts, (_, value) =>
    value && typeof value === 'object' && !Array.isArray(value)
      ? Object.fromEntries(
          Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)),
        )
      : value,
  )
}

/**
 * What a wake was about: the observed function and what of it was asked for.
 * An agent often sets up a new observer for each wait, so the observer's id
 * alone would find no two updates about the same pull request. The id stands
 * in where nothing else is known, or where two waits could not be told apart.
 */
function sourceOf(
  wake: UserMessage,
  record: SystemMessage | undefined,
  registration: ObserverRegistration | undefined,
): string | null {
  // No event: the harness says that an observer ended or loses events.
  if (observerNoticeHeadline(wake.content)) return null
  const id = wake.observerId ?? notificationBindingId(wake.id) ?? null
  const activity =
    (record && activityFromObserverRecord(record, registration)) ??
    registration?.activity
  // `observer` is the model's word for a function nobody knows.
  if (!activity || activity.functionId === 'observer') return id
  const { functionId, args, filters, conditions, action, label } = activity
  // Every sub-agent has news of its own.
  if (functionId === 'harness::child-report') return null
  const words = [action, label]
  if (CLOCKS.has(functionId)) {
    return words.some(Boolean) ? keyOf([functionId, words]) : id
  }
  const config = [args, filters, conditions].map((part) =>
    part && Object.keys(part).length > 0 ? part : null,
  )
  return keyOf([functionId, config.some(Boolean) ? config : words])
}

function isBrief(reply: AssistantMessage): boolean {
  return (
    reply.content.trim().length < UPDATE_MAX_CHARS &&
    !QUESTION_RE.test(reply.content) &&
    !holdsMore(reply)
  )
}

/** Said on the way to more calls. An older transcript has no `stopReason`. */
function isNote(reply: AssistantMessage, next: Message | undefined): boolean {
  return (
    reply.streaming === true ||
    (reply.stopReason === undefined
      ? next?.role === 'function-call'
      : reply.stopReason === 'function_call') ||
    (reply.content.trim() === '' && !reply.pictures?.length)
  )
}

/**
 * The brief replies to a wake that a later reply about the same thing
 * replaced, each with the wake and the calls before it: "No new mail." says
 * nothing about the deploy another wake reported. The first reply after a
 * message of the person, or after a question to them, never counts, even when
 * a wake had to deliver it. A progress note replaces nothing, and neither does
 * a reply that was cut off: the update above it is still the newest.
 *
 * `idle` says whether the chat's last run is over. `keepsInSight` is the list's
 * word on a call, as for `createTurnFolds`, and `registrations` are the list's,
 * by message id.
 */
export function supersededUpdates(
  messages: readonly Message[],
  {
    idle,
    keepsInSight,
    registrations,
  }: {
    idle: boolean
    registrations?: ReadonlyMap<string, ObserverRegistration>
    keepsInSight: (call: FunctionCallMessage) => boolean
  },
): SupersededUpdates {
  const folded = new Set<string>()
  const updates = new Set<string>()
  // A wake's record can land before the message that wakes the agent.
  const wakeKeys = new Set<string>()
  const records = new Map<string, SystemMessage>()
  for (const m of messages) {
    if (m.role !== 'user' && m.role !== 'system') continue
    const key = observerActivityPairKey(m)
    if (!key) continue
    if (m.role === 'user') wakeKeys.add(key)
    else records.set(key, m)
  }
  const runs = new Map<string, Run>()
  // Events since the last reply: the list shows them with the next wake.
  let waiting: string[] = []

  let earlier: Run[] = []
  const startRun = (source: string | null): Run => ({
    ids: [],
    updates: [],
    source,
    stays: false,
    replied: false,
    ended: false,
  })
  let run = startRun(null)
  const endRun = () => {
    if (run.replied) {
      const replaced = earlier.filter((past) => past.source === run.source)
      for (const past of replaced) {
        for (const id of past.ids) folded.add(id)
        for (const id of past.updates) updates.add(id)
      }
      earlier = earlier.filter((past) => past.source !== run.source)
    }
    if (run.source && !run.stays) earlier.push(run)
  }

  messages.forEach((m, index) => {
    if (m.role === 'user') {
      // `/compact` asks the agent nothing.
      if (m.command) return
      if (m.validation) {
        run.ids.push(m.id)
        run.ended = false
        return
      }
      endRun()
      if (!m.notification && !m.reaction) {
        earlier = []
        waiting = []
        run = startRun(null)
        return
      }
      const key = observerActivityPairKey(m)
      const source = sourceOf(
        m,
        key ? records.get(key) : undefined,
        registrations?.get(m.id),
      )
      // Two wakes with no reply between them can share the one that comes. And
      // where the person had no answer yet, the reply to a wake is that answer.
      const alone = run.replied || run.source === source
      run = startRun(alone ? source : null)
      run.ids.push(...waiting, m.id)
      waiting = []
      if (key) runs.set(key, run)
      return
    }
    if (m.role === 'system' && m.kind === 'observer-fired') {
      // An event that got lost is the person's to see, and that an observer is
      // over which nobody ended.
      if (LOST.has(m.observer?.outcome)) return
      const key = observerActivityPairKey(m)
      const own = key ? runs.get(key) : undefined
      if (own) own.ids.push(m.id)
      else if (run.ended || (key && wakeKeys.has(key))) waiting.push(m.id)
      else run.ids.push(m.id)
      return
    }
    run.ids.push(m.id)
    run.ended = false
    if (m.role === 'system') {
      // What only the model was told goes with the run. A failure, a stop or
      // a compaction is the person's to see.
      const quiet =
        m.kind === 'skills' ||
        m.kind === 'model-note' ||
        isTroubleOver(m) ||
        m.id.endsWith(':checklist')
      if (!quiet) run.stays = true
    } else if (m.role === 'thought') {
      if (m.streaming) run.stays = true
    } else if (m.role === 'function-call') {
      if (QUESTION_IDS.has(m.functionId)) {
        // What follows answers the person, not the wake.
        run.stays = true
        run.source = null
        earlier = []
      } else if (
        m.running ||
        m.pendingApproval ||
        FILE_CHANGE_RE.test(m.functionId) ||
        keepsInSight(m)
      ) {
        run.stays = true
      }
    } else if (
      m.stopReason === 'error' ||
      m.stopReason === 'aborted' ||
      m.stopReason === 'length'
    ) {
      run.stays = true
    } else {
      if (m.streaming || !isBrief(m)) run.stays = true
      if (isNote(m, messages[index + 1])) return
      run.replied = true
      run.ended = m.stopReason === 'end'
      run.updates.push(m.id)
    }
  })
  // A working chat's last run replaces nothing before it is over. One that
  // ended on its reply is: the chat works on the next wake.
  if (idle || run.ended) endRun()
  return { folded, updates }
}

/** Only the reply that is being written has more words than before. */
function onlyWritesOn(before: readonly Message[], now: readonly Message[]) {
  const last = now.length - 1
  const [a, b] = [before[last], now[last]]
  return (
    before.length === now.length &&
    a?.role === 'assistant' &&
    b?.role === 'assistant' &&
    a.id === b.id &&
    a.streaming === true &&
    b.streaming === true &&
    now.every((message, index) => index === last || message === before[index])
  )
}

const sameFold = (a: Fold, b: Fold) =>
  a.key === b.key &&
  a.label === b.label &&
  a.anchor === b.anchor &&
  a.hidden.size === b.hidden.size &&
  [...a.hidden].every((id) => b.hidden.has(id))

type Asked = Parameters<typeof supersededUpdates>[1] & {
  messages: readonly Message[]
}

/**
 * One fold for each stretch of rows that a newer reply replaced: "4 earlier
 * updates". Like `createTurnFolds`, a list has its own: it hands out the same
 * folds as long as they are, and a stretch that grows keeps its key, or the
 * line would lose the keyboard's focus when an older page puts a row before it.
 */
export function createUpdateFolds() {
  let asked: Asked | undefined
  let superseded: SupersededUpdates = { folded: new Set(), updates: new Set() }
  let previous: readonly Fold[] = []
  return (
    rows: readonly FlatTimelineRow[],
    {
      isInUse,
      ...now
    }: Asked & {
      /** By key: somebody reads this row. It joins the others afterwards. */
      isInUse: (rowKey: string) => boolean
    },
  ): readonly Fold[] => {
    const known =
      asked?.idle === now.idle &&
      asked.keepsInSight === now.keepsInSight &&
      (asked.messages === now.messages
        ? asked.registrations === now.registrations
        : onlyWritesOn(asked.messages, now.messages))
    if (!known) superseded = supersededUpdates(now.messages, now)
    asked = now

    const { folded, updates } = superseded
    const keys = new Set(previous.map(({ key }) => key))
    const behind = new Set(previous.flatMap(({ hidden }) => [...hidden]))
    const folds: Fold[] = []
    let stretch: FlatTimelineRow[] = []
    const flush = () => {
      const hidden = stretch.flatMap(rowEntryIds)
      const count = hidden.filter((id) => updates.has(id)).length
      // A wake that said nothing is no update to count.
      if (count > 0) {
        const names = stretch.map((row) => `updates:${row.key}`)
        folds.push({
          key: names.find((name) => keys.has(name)) ?? names[0],
          label: `${count} earlier ${count === 1 ? 'update' : 'updates'}`,
          anchor: stretch[0].key,
          hidden: new Set(hidden),
        })
      }
      stretch = []
    }
    for (const row of rows) {
      const ids = rowEntryIds(row)
      if (
        ids.length > 0 &&
        ids.every((id) => folded.has(id)) &&
        (ids.some((id) => behind.has(id)) || !isInUse(row.key))
      ) {
        stretch.push(row)
      } else flush()
    }
    flush()

    const next = folds.map(
      (fold) => previous.find((one) => sameFold(one, fold)) ?? fold,
    )
    if (
      next.length !== previous.length ||
      next.some((fold, index) => fold !== previous[index])
    ) {
      previous = next
    }
    return previous
  }
}
