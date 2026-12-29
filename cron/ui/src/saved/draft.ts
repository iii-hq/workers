/**
 * What the editor of a saved schedule holds, and what it asks the worker for.
 * A field the editor does not show is never sent, so it stays as it is.
 */

import { validateCron } from '../lib/cron'
import type { Cadence, Schedule } from '../lib/schedules'

type Json = Record<string, unknown>

/** How the times are given. `expression` is for what the others cannot say. */
export type Mode = 'fixed' | 'once' | 'interval' | 'expression'

export interface Draft {
  name: string
  prompt: string
  enabled: boolean
  mode: Mode
  /** `HH:MM`, on the clock of `timezone`. */
  time: string
  /** Counted from Monday, 0. */
  days: readonly number[]
  minutes: number
  /** `YYYY-MM-DDTHH:MM`, on the clock of `timezone`. */
  runAt: string
  expression: string
  /** The worker says that `expression` names one time. */
  once: boolean
  timezone: string
  /** The chat somebody chose; empty: one of its own. */
  chat: string
  /** `model:<id>` or `profile:<id>`, for a chat of its own. */
  runsAs: string
  /** Where runs go when nobody chose an existing chat. */
  eachRun: 'same_chat' | 'new_chat' | 'fresh_session'
  /** A run that finds nothing is left alone; not in a chosen chat. */
  quiet: boolean
  /** Function and input stay together when a concurrent edit is read back. */
  onlyIf?: { functionId: string; namespace: string; input: string }
  /** What runs its chats when that is not iii's own agent. Shown, and not changed here. */
  harness: string
}

export const EVERY_DAY = [0, 1, 2, 3, 4, 5, 6]
const DAY_NAMES = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']

/**
 * The lengths an expression says exactly, in minutes: the ones that divide an
 * hour or a day. Any other would run at uneven gaps.
 */
export const INTERVALS = [1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30, 60, 120, 180, 240, 360, 480, 720]

export const intervalLabel = (minutes: number): string => {
  if (minutes === 1) return 'minute'
  if (minutes === 60) return 'hour'
  return minutes < 60 ? `${minutes} minutes` : `${minutes / 60} hours`
}

/** `YYYY-MM-DDTHH:MM` as a clock in `timezone` shows the instant. */
export function localTime(at: number, timezone: string): string {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone: timezone,
    hourCycle: 'h23',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  }).formatToParts(at)
  const part = (type: string) => parts.find((entry) => entry.type === type)?.value ?? '00'
  return `${part('year')}-${part('month')}-${part('day')}T${part('hour')}:${part('minute')}`
}

/** A new schedule: weekdays at nine, on the reader's clock. */
export function newDraft(timezone: string, now: number, over: Partial<Draft> = {}): Draft {
  const nextHour = Math.floor(now / 3_600_000) * 3_600_000 + 3_600_000
  return {
    name: '',
    prompt: '',
    enabled: true,
    mode: 'fixed',
    time: '09:00',
    days: [0, 1, 2, 3, 4],
    minutes: 60,
    runAt: localTime(nextHour, timezone),
    expression: '',
    once: false,
    timezone,
    chat: '',
    runsAs: '',
    eachRun: 'same_chat',
    quiet: false,
    harness: '',
    ...over,
  }
}

function timesOf(cadence: Cadence, timezone: string): Partial<Draft> {
  // One that starts off the hour (`0 15 * * * *`) is no plain interval.
  if (cadence.kind === 'every' && cadence.phaseMs === 0 && INTERVALS.includes(cadence.everyMs / 60_000))
    return { mode: 'interval', minutes: cadence.everyMs / 60_000 }
  if (cadence.kind === 'once' && cadence.at % 60_000 === 0)
    return { mode: 'once', runAt: localTime(cadence.at, timezone) }
  // On another clock than the schedule's, the times are not the ones written.
  if (cadence.kind === 'days' && cadence.timezone === timezone) {
    const [time, ...more] = cadence.times
    if (time && more.length === 0 && /^\d\d:\d\d$/.test(time)) return { mode: 'fixed', time, days: cadence.days }
  }
  return { mode: 'expression' }
}

/** A saved schedule as the editor shows it; `agent` is its whole target, from `get`. */
export function draftOf(schedule: Schedule, agent: Json | undefined, now: number): Draft {
  const text = (value: unknown) => (typeof value === 'string' ? value : '')
  const profile = text(agent?.profile)
  const model = text(agent?.model)
  const check = agent?.only_if as Json | undefined
  return newDraft(schedule.timezone, now, {
    name: schedule.name,
    prompt: text(agent?.prompt),
    enabled: schedule.enabled,
    expression: schedule.expression,
    once: schedule.cadence.kind === 'once',
    ...timesOf(schedule.cadence, schedule.timezone),
    chat: text(agent?.session_id),
    runsAs: profile ? `profile:${profile}` : model ? `model:${model}` : '',
    eachRun: agent?.each_run === 'new_chat' || agent?.each_run === 'fresh_session' ? agent.each_run : 'same_chat',
    quiet: agent?.quiet === true,
    onlyIf:
      check && text(check.function_id)
        ? {
            functionId: text(check.function_id),
            namespace: text(check.namespace),
            input: JSON.stringify(check.input, null, 2) ?? '',
          }
        : undefined,
    harness: agent?.harness === 'iii' ? '' : text(agent?.harness),
  })
}

/**
 * The draft with its times given another way. An interval is saved in UTC, so a
 * saved one has no timezone somebody chose: a time of day is then the reader's.
 */
export function withMode(draft: Draft, mode: Mode, viewer: string, now: number, before?: Draft): Draft {
  const unchosen = before?.mode === 'interval' && before.timezone === 'UTC' && draft.timezone === 'UTC'
  if (!unchosen || (mode !== 'fixed' && mode !== 'once')) return { ...draft, mode }
  return { ...draft, mode, timezone: viewer, runAt: newDraft(viewer, now).runAt }
}

/** When it runs, as the worker takes it. */
export function timesFor(draft: Draft): { expression: string; timezone: string } {
  const [hour = '0', minute = '0'] = draft.time.split(':')
  switch (draft.mode) {
    case 'fixed': {
      const days =
        draft.days.length === 7
          ? '*'
          : [...draft.days]
              .sort((a, b) => a - b)
              .map((day) => DAY_NAMES[day])
              .join(',')
      return { expression: `0 ${Number(minute)} ${Number(hour)} * * ${days}`, timezone: draft.timezone }
    }
    case 'interval': {
      // In UTC, which never changes its clock: the gaps stay even.
      if (draft.minutes < 60)
        return { expression: `0 ${draft.minutes === 1 ? '*' : `*/${draft.minutes}`} * * * *`, timezone: 'UTC' }
      const hours = draft.minutes / 60
      return { expression: `0 0 ${hours === 1 ? '*' : `*/${hours}`} * * *`, timezone: 'UTC' }
    }
    case 'once': {
      const [year, month, day, at, past] = draft.runAt.split(/[-T:]/).map(Number)
      return { expression: `0 ${past} ${at} ${day} ${month} * ${year}`, timezone: draft.timezone }
    }
    case 'expression':
      return { expression: draft.expression.trim(), timezone: draft.timezone }
  }
}

const isTimezone = (timezone: string): boolean => {
  try {
    new Intl.DateTimeFormat('en-US', { timeZone: timezone })
    return timezone !== ''
  } catch {
    return false
  }
}

/**
 * What is missing before it can be saved. The worker checks everything again.
 * A single time that passed is no fault of a change to something else.
 */
export function problemOf(
  draft: Draft,
  { startsAgent, now, before }: { startsAgent: boolean; now: number; before?: Draft },
): string | null {
  if (!draft.name.trim()) return 'Give it a name.'
  if (startsAgent && !draft.prompt.trim()) return 'Say what the agent should do.'
  // Another harness has a default of its own.
  if (startsAgent && !draft.chat && !draft.harness && !draft.runsAs) return 'Choose the model its chat runs on.'
  if (startsAgent && !draft.chat && draft.eachRun === 'fresh_session' && draft.prompt.trim().startsWith('/'))
    return 'Say what to do in the fresh session instead of sending a slash command.'
  if (startsAgent && !draft.chat && draft.quiet && draft.prompt.trim().startsWith('/'))
    return 'A prompt that starts with “/” is a command, and its run can’t be a quiet one.'
  if (startsAgent && draft.onlyIf) {
    if (!draft.onlyIf.functionId) return 'Choose a function for Only if.'
    try {
      if (draft.onlyIf.input.trim()) JSON.parse(draft.onlyIf.input)
    } catch {
      return 'The input for Only if must be JSON.'
    }
  }
  if (draft.mode === 'fixed' && !/^\d\d:\d\d$/.test(draft.time)) return 'Choose a time.'
  if (draft.mode === 'fixed' && draft.days.length === 0) return 'Choose at least one day.'
  if (draft.mode !== 'interval' && !isTimezone(draft.timezone))
    return `“${draft.timezone}” is not a timezone, such as Europe/Paris.`
  if (draft.mode === 'once') {
    if (!/^\d{4}-\d\d-\d\dT\d\d:\d\d$/.test(draft.runAt)) return 'Choose a date and a time.'
    const moved = !before || timesFor(draft).expression !== timesFor(before).expression
    if (moved && draft.runAt <= localTime(now, draft.timezone)) return 'That time has passed.'
  }
  return draft.mode === 'expression' ? validateCron(draft.expression) : null
}

// After a lost save, get returns formatted input, and {} for blank or null.
function checkKey(check: Draft['onlyIf']): string | undefined {
  if (!check) return undefined
  const input = JSON.parse(check.input.trim() || '{}') ?? {}
  return JSON.stringify([check.functionId, check.namespace, input])
}

function conditionFor(check: Draft['onlyIf'], before?: Draft): Json {
  // Let the worker keep unchanged input. JSON numbers may have lost precision here.
  if (before && checkKey(check) === checkKey(before.onlyIf)) return {}
  if (!check) return before?.onlyIf ? { only_if: null } : {}
  return {
    only_if: {
      function_id: check.functionId,
      ...(check.namespace ? { namespace: check.namespace } : {}),
      ...(check.input.trim() ? { input: JSON.parse(check.input) } : {}),
    },
  }
}

/**
 * The target's agent for a chat chosen, or one of its own on a model or profile.
 * `saved` is the one it has, which the editor `shown`.
 */
function agentFor(draft: Draft, saved: Json = {}, shown?: Draft): Json {
  const prompt = draft.prompt.trim()
  const condition = conditionFor(draft.onlyIf, shown)
  // What else there is says how a chat of its own is made: a chat somebody chooses now has none of it.
  if (draft.chat) return { prompt, session_id: draft.chat, ...condition }
  const { chat: _chat, session_id: _session, each_run: _each, quiet: _quiet, only_if: _check, ...kept } = saved
  // Beside a profile a model may be saved that isn't shown: it stays as long as
  // nobody chooses another chat, or something else to run as.
  if (!shown || shown.chat || shown.runsAs !== draft.runsAs) {
    delete kept.model
    delete kept.profile
    const split = draft.runsAs.indexOf(':')
    if (split > 0) kept[draft.runsAs.slice(0, split)] = draft.runsAs.slice(split + 1)
  }
  return {
    ...kept,
    ...condition,
    prompt,
    ...(draft.eachRun !== 'same_chat' || (shown && shown.eachRun !== draft.eachRun) ? { each_run: draft.eachRun } : {}),
    ...(draft.quiet || shown?.quiet ? { quiet: draft.quiet } : {}),
  }
}

// The only time must not be lost to a computer that was off, or to a run in progress.
const FOR_ONCE = { missed: 'run_once', overlap: 'queue' }
const FOR_MANY = { missed: 'skip', overlap: 'skip' }

/** Whether it runs one time only. An expression says so in many ways: the worker knows. */
const isOnce = (draft: Draft): boolean => draft.mode === 'once' || (draft.mode === 'expression' && draft.once)

/** The payload of `cron::schedules::create`. */
export function createRequest(draft: Draft, id: string): Json {
  return {
    id,
    name: draft.name.trim(),
    ...timesFor(draft),
    enabled: draft.enabled,
    target: { agent: agentFor(draft) },
    ...(isOnce(draft) ? FOR_ONCE : {}),
  }
}

/** A schedule as it was read, and how the editor showed it. */
export interface Before {
  schedule: Schedule
  revision?: number
  /** What it starts, when it starts an agent. */
  agent?: Json
  draft: Draft
}

/** The payload of `cron::schedules::update`: only what was changed. `null` when nothing was. */
export function updateRequest(draft: Draft, { schedule, revision, agent, draft: before }: Before): Json | null {
  const changed: Json = {}
  if (draft.name.trim() !== before.name) changed.name = draft.name.trim()
  if (draft.enabled !== before.enabled) changed.enabled = draft.enabled
  const [times, shown] = [timesFor(draft), timesFor(before)]
  const touched =
    draft.mode !== before.mode || times.expression !== shown.expression || times.timezone !== shown.timezone
  // Against what is saved, which the fields may say in other words.
  if (touched && (times.expression !== schedule.expression || times.timezone !== schedule.timezone)) {
    Object.assign(changed, times)
    // What it has fits as long as it stays the one or the other, however it is written.
    const once = isOnce(draft)
    if (once !== (schedule.cadence.kind === 'once')) Object.assign(changed, once ? FOR_ONCE : FOR_MANY)
  }
  // A chosen chat keeps its own model, and has nothing else to choose here.
  const own =
    !draft.chat && (draft.runsAs !== before.runsAs || draft.eachRun !== before.eachRun || draft.quiet !== before.quiet)
  const checkChanged = checkKey(draft.onlyIf) !== checkKey(before.onlyIf)
  if (agent && (draft.chat !== before.chat || own)) {
    changed.target = { agent: agentFor(draft, agent, before) }
  } else if (agent && (checkChanged || draft.prompt.trim() !== before.prompt.trim())) {
    const { chat: _chat, only_if: _check, ...kept } = agent
    changed.target = { agent: { ...kept, ...conditionFor(draft.onlyIf, before), prompt: draft.prompt.trim() } }
  }
  if (Object.keys(changed).length === 0) return null
  return { id: schedule.id, ...(revision === undefined ? {} : { revision }), ...changed }
}

/** What only a chat of the schedule's own has: whoever changes it means one. */
const OF_ITS_OWN = ['runsAs', 'eachRun', 'quiet'] as const
const TIMES = ['mode', 'time', 'days', 'minutes', 'runAt', 'expression', 'once', 'timezone'] as const

/**
 * The draft on top of a schedule that was changed meanwhile: what was edited
 * stays, and the rest is as it is saved now. The times are one thing, and so is
 * the chat with what it is made with. `typed` is what was edited too, though it
 * may stand as it did `before`.
 */
export function rebased(draft: Draft, before: Draft, now: Draft, typed: Iterable<keyof Draft> = []): Draft {
  const edited = (key: keyof Draft) => JSON.stringify(draft[key]) !== JSON.stringify(before[key])
  const mine = (Object.keys({ ...before, ...draft }) as (keyof Draft)[]).filter(edited)
  const kept = new Set([...mine, ...typed])
  if (TIMES.some((key) => kept.has(key))) for (const key of TIMES) kept.add(key)
  if (OF_ITS_OWN.some((key) => kept.has(key))) {
    kept.add('chat')
    // A chat somebody else chose has no model of its own to take over.
    if (now.chat !== before.chat) kept.add('runsAs')
  }
  // Taken out of a chat somebody chose, it is made as shown here: that chat has nothing of it.
  if (kept.has('chat') && !draft.chat && now.chat) for (const key of OF_ITS_OWN) kept.add(key)
  // A model or a profile is of the harness it was chosen for.
  if (now.harness !== before.harness) kept.delete('runsAs')
  return { ...now, ...Object.fromEntries([...kept].map((key) => [key, draft[key]])) }
}

/** 32 hexadecimal digits: a save asked for twice makes one schedule. */
export const newId = (): string =>
  [...crypto.getRandomValues(new Uint8Array(16))].map((byte) => byte.toString(16).padStart(2, '0')).join('')

export interface Template {
  title: string
  prompt: string
  when: string
  times: Partial<Draft>
}

/** Starting points while nothing is scheduled. T3 Code's (MIT, Copyright (c) 2026 T3 Tools Inc.). */
export const TEMPLATES: readonly Template[] = [
  {
    title: 'Nightly dependency check',
    prompt: 'Update outdated dependencies and open a PR if tests pass.',
    when: 'Daily at 02:00',
    times: { mode: 'fixed', time: '02:00', days: EVERY_DAY },
  },
  {
    title: 'Triage new issues',
    prompt: 'Label and summarize issues opened since yesterday.',
    when: 'Weekdays at 09:30',
    times: { mode: 'fixed', time: '09:30', days: [0, 1, 2, 3, 4] },
  },
  {
    title: 'Watch flaky tests',
    prompt: 'Rerun the flaky suite and report tests that failed twice.',
    when: 'Every 6 hours',
    times: { mode: 'interval', minutes: 360 },
  },
]
