import type { Host, ObserveSource } from '@iii-dev/console-ui'

/** The function every schedule observes; its args are `{ expression }`. */
export const ON_TICK_FN = 'cron::on-tick'

/** The harness's own observer target: observers that notify a session. */
const HARNESS_DELIVER_FN = 'harness::observer::deliver'

export interface SessionCronTask {
  /** The session a fire notifies. Every schedule the page creates gets its own,
      so a routine never lands in whatever chat happened to be open. */
  sessionId: string
  sessionTitle?: string
  /** Made by an agent in an ordinary chat (not by this page, which gives each
      schedule a session of its own): the row names that chat. */
  fromChat?: boolean
  observerId: string
  expression: string
  target?: string
  label?: string
  conditions: unknown[]
  once: boolean
  maxFires?: number
  expiresAt?: number
  fires: number
  createdAt: number
}

/** An observer of `cron::on-tick` that a worker created for one of its own
    functions, as `engine::observers::list` reports it. */
export interface SystemCronObserver {
  id: string
  /** The function each fire calls. */
  functionId: string
  workerName: string
  expression: string
  state: string
  fires: number
  filters?: Record<string, unknown>
}

export interface FunctionSummary {
  functionId: string
  workerName: string
  description?: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function stringValue(value: unknown): string | undefined {
  return typeof value === 'string' && value.length > 0 ? value : undefined
}

function numberValue(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function rows(value: unknown, key: string): unknown[] {
  return isRecord(value) && Array.isArray(value[key]) ? value[key] : []
}

/** A harness row's target: a function id, or `{ function_id }`. */
function targetFunctionId(value: unknown): string | undefined {
  return isRecord(value) ? stringValue(value.function_id) : stringValue(value)
}

/** Observe a function with a browser-local handler, following the console's
    own convention: `on()` registers under `<fn>::<browserId>`, so the observer
    must target that id, and the observer is disposed before the handler. */
export function subscribe<T>(
  host: Host,
  handlerId: string,
  source: ObserveSource,
  onEvent: (event: T) => void,
): () => void {
  const offHandler = host.iii.on<T>(handlerId, onEvent)
  const offObserver = host.iii.observe(
    source,
    `${handlerId}::${host.iii.browserId}`,
  )
  return () => {
    try {
      offObserver()
    } finally {
      offHandler()
    }
  }
}

async function listSessionCronTasks(host: Host, sessionId: string): Promise<SessionCronTask[]> {
  const response = await host.iii.call('harness::observers::list', {
    session_id: sessionId,
  })
  return rows(response, 'observers')
    .map((row): SessionCronTask | null => {
      if (!isRecord(row) || row.function_id !== ON_TICK_FN) return null
      const observerId = stringValue(row.observer_id)
      const args = isRecord(row.args) ? row.args : {}
      const expression = stringValue(args.expression)
      if (!observerId || !expression) return null
      return {
        sessionId,
        observerId,
        expression,
        target: targetFunctionId(row.target),
        label: stringValue(row.label),
        conditions: Array.isArray(row.conditions) ? row.conditions : [],
        once: row.once === true,
        maxFires: numberValue(row.max_fires),
        expiresAt: numberValue(row.expires_at),
        fires: numberValue(row.fires) ?? 0,
        createdAt: numberValue(row.created_at) ?? 0,
      }
    })
    .filter((task): task is SessionCronTask => task !== null)
    .sort((left, right) => right.createdAt - left.createdAt)
}

export async function removeSessionCronTask(host: Host, sessionId: string, observerId: string): Promise<boolean> {
  const response = await host.iii.call('harness::observers::dispose', {
    session_id: sessionId,
    observer_id: observerId,
  })
  return isRecord(response) && response.removed === true
}

const LAST_MODEL_KEY = 'iii-chat-last-model'

/** A session that has never taken a turn has no model to inherit, so the send
    has to name one, and the console's own last pick is the only defensible
    source. Picking off the catalogue instead looks helpful and is not: the
    first entry is arbitrary, and a model that cannot emit function calls
    burns the whole turn failing to register anything. Undefined here means
    the caller asks the operator to choose. */
export function resolveModel(host: Host, conversationId?: string | null): string | undefined {
  // The console knows what the operator picked, including a draft they have
  // not sent yet. Storage is the fallback for a console that predates the
  // chat host API.
  const live = host.chat?.composerModel?.(conversationId ?? undefined)
  if (live) return live
  try {
    return window.localStorage?.getItem(LAST_MODEL_KEY) ?? undefined
  } catch {
    return undefined
  }
}

/** Where a message went, and the turn it started. None when it joined one that
    was already running. */
export interface Sent {
  sessionId: string
  turnId?: string
}

function startedTurn(response: unknown): string | undefined {
  if (!isRecord(response)) return undefined
  if (response.merged === true || response.queued === true || response.deduplicated === true) return undefined
  return stringValue(response.turn_id)
}

export async function sendToSession(host: Host, sessionId: string, message: string, model?: string): Promise<Sent> {
  const response = await host.iii.call('harness::send', {
    session_id: sessionId,
    message,
    ...(model ? { model } : {}),
  })
  return { sessionId, turnId: startedTurn(response) }
}

/** Marks a session as one this page created to own a schedule, so the list
    can find every routine again without depending on the open conversation. */
export const SCHEDULE_SESSION_METADATA = { cron_ui: true, kind: 'schedule' }

interface ScheduleSession {
  sessionId: string
  title?: string
}

const SESSION_PAGE = 200

/** Reading every session at once would open one socket per schedule. */
const READ_CONCURRENCY = 8

/** Every session this page created, followed across pages. The metadata
    filter is applied by session-manager, so an operator with hundreds of
    chats does not lose schedules behind a page of unrelated conversations. */
async function listScheduleSessions(host: Host): Promise<ScheduleSession[]> {
  const found: ScheduleSession[] = []
  const seenCursors = new Set<string>()
  let cursor: string | undefined
  for (;;) {
    const response = await host.iii.call('session::list', {
      metadata: { cron_ui: true },
      limit: SESSION_PAGE,
      ...(cursor ? { cursor } : {}),
    })
    for (const row of rows(response, 'sessions')) {
      if (!isRecord(row)) continue
      const sessionId = stringValue(row.session_id)
      if (sessionId) found.push({ sessionId, title: stringValue(row.title) })
    }
    const next = isRecord(response) ? stringValue(response.next_cursor) : undefined
    // A repeated cursor means the store is paging in circles; stop rather
    // than fetch forever.
    if (!next || seenCursors.has(next)) return found
    seenCursors.add(next)
    cursor = next
  }
}

/** Read many sessions' schedules, `READ_CONCURRENCY` at a time. One
    unreadable session must not blank the whole list. */
async function readSchedules(
  host: Host,
  sessions: ReadonlyMap<string, string | undefined>,
  readTitle = false,
): Promise<SessionCronTask[]> {
  const pending = [...sessions]
  const collected: SessionCronTask[] = []
  const readers = Array.from({ length: Math.min(READ_CONCURRENCY, pending.length) }, async () => {
    for (;;) {
      const entry = pending.pop()
      if (!entry) return
      const [sessionId, title] = entry
      try {
        const tasks = await listSessionCronTasks(host, sessionId)
        const sessionTitle = readTitle && tasks.length ? await sessionField(host, sessionId, 'title') : title
        for (const task of tasks) {
          collected.push({ ...task, sessionTitle })
        }
      } catch {
        // One unreadable session must not blank the whole list.
      }
    }
  })
  await Promise.all(readers)
  return collected
}

/** The ids of every harness-owned observer of `cron::on-tick`: every
    schedule an agent made with `harness::observe`, in whatever chat. The
    engine knows these exist but not who owns them (their target is the
    harness's delivery hop), so the owner is found by the session scan below.
    With `state`, only those in it. */
async function harnessScheduleIds(host: Host, state?: string): Promise<Set<string>> {
  const response = await host.iii.call('engine::observers::list', {
    function_id: ON_TICK_FN,
  })
  const ids = new Set<string>()
  for (const row of rows(response, 'observers')) {
    if (!isRecord(row) || row.function_id !== ON_TICK_FN || (state && row.state !== state)) continue
    const id = stringValue(row.id)
    if (id && targetFunctionId(row.target) === HARNESS_DELIVER_FN) ids.add(id)
  }
  return ids
}

/** Observer id → owning chat, remembered across refreshes so a schedule made
    in an old chat is found again without re-scanning every session. */
const knownOwners = new Map<string, string>()

/** Find the chats that own `missing` schedules: most recently updated first
    (an agent's schedule lives in a chat someone just used), stopping as soon
    as every one is found. */
async function findScheduleOwners(
  host: Host,
  missing: Set<string>,
  alreadyRead: Set<string>,
): Promise<SessionCronTask[]> {
  const found: SessionCronTask[] = []
  const take = (tasks: SessionCronTask[]) => {
    for (const task of tasks) {
      knownOwners.set(task.observerId, task.sessionId)
      if (missing.delete(task.observerId)) found.push(task)
    }
  }
  // Only owner ids carry over to the next read.
  const remembered = new Map<string, string | undefined>()
  for (const id of missing) {
    const owner = knownOwners.get(id)
    if (owner && !alreadyRead.has(owner)) remembered.set(owner, undefined)
  }
  for (const sessionId of remembered.keys()) alreadyRead.add(sessionId)
  take(await readSchedules(host, remembered, true))

  const seenCursors = new Set<string>()
  let cursor: string | undefined
  while (missing.size > 0) {
    const response = await host.iii.call('session::list', {
      limit: SESSION_PAGE,
      ...(cursor ? { cursor } : {}),
    })
    const page = new Map<string, string | undefined>()
    for (const row of rows(response, 'sessions')) {
      if (!isRecord(row)) continue
      const sessionId = stringValue(row.session_id)
      if (!sessionId || alreadyRead.has(sessionId)) continue
      alreadyRead.add(sessionId)
      page.set(sessionId, stringValue(row.title))
    }
    take(await readSchedules(host, page))
    const next = isRecord(response) ? stringValue(response.next_cursor) : undefined
    if (!next || seenCursors.has(next)) break
    seenCursors.add(next)
    cursor = next
  }
  return found
}

/** Every schedule: the ones this page made (each in a session of its own),
    the open conversation's, and every one an agent made in any other chat —
    a person looks for a job they asked a chat to schedule here, on the Cron
    page. The last are found only when the engine reports a harness schedule
    the first two reads did not, so an operator with no such schedule pays
    for one extra call. */
export async function listAllSchedules(host: Host, conversationId?: string): Promise<SessionCronTask[]> {
  const sessions = await listScheduleSessions(host)
  const ids = new Map<string, string | undefined>()
  for (const session of sessions) ids.set(session.sessionId, session.title)
  if (conversationId && !ids.has(conversationId)) {
    ids.set(conversationId, undefined)
  }
  const pageSessions = new Set(sessions.map((session) => session.sessionId))
  const collected = (await readSchedules(host, ids)).map((task) =>
    pageSessions.has(task.sessionId) ? task : { ...task, fromChat: true },
  )

  let harnessIds: Set<string>
  try {
    harnessIds = await harnessScheduleIds(host)
  } catch {
    // Without the engine's list the page still shows its own schedules.
    return collected
  }
  for (const task of collected) harnessIds.delete(task.observerId)
  if (harnessIds.size === 0) return collected
  try {
    const found = await findScheduleOwners(host, harnessIds, new Set(ids.keys()))
    return [...collected, ...found.map((task) => ({ ...task, fromChat: true }))]
  } catch {
    return collected
  }
}

/** The agent's observe surface: `harness::observe` creates the schedule's
    observer, `harness::unobserve` retires the one it replaces. */
const OBSERVE_FN = 'harness::observe'
const UNOBSERVE_FN = 'harness::unobserve'

/** What a schedule session's policy must allow. The harness refuses to
    observe a function the session's policy does not allow ("an observer
    reads the calls of the function it observes"), and a call delivery's
    target must be callable by the observer too — without both, the agent's
    one `harness::observe` is refused and nothing is scheduled. */
export function scheduleSessionAllow(target?: string): string[] {
  return [OBSERVE_FN, UNOBSERVE_FN, ON_TICK_FN, ...(target ? [target] : [])]
}

/** Create a schedule in a session of its own. The policy is exactly the two
    calls a schedule needs; one the approval gate holds is released by
    `releaseScheduleCalls`. */
export async function createSchedule(
  host: Host,
  input: { title: string; instruction: string; model: string; target?: string },
): Promise<Sent> {
  const response = await host.iii.call('harness::send', {
    message: input.instruction,
    model: input.model,
    session: {
      title: input.title,
      metadata: SCHEDULE_SESSION_METADATA,
    },
    options: {
      max_turns: 6,
      functions: {
        allow: scheduleSessionAllow(input.target),
        expose: 'native',
      },
    },
  })
  const sessionId = isRecord(response) ? stringValue(response.session_id) : undefined
  if (!sessionId) {
    throw new Error('Harness accepted the request without naming a session')
  }
  return { sessionId, turnId: startedTurn(response) }
}

/** The approval gate's functions, when a worker provides them. */
const LIST_PENDING_FN = 'approval::list-pending'
const RESOLVE_FN = 'approval::resolve'

/** Whether every one of `functionIds`, all of one worker, is registered. A call to a missing
    function is logged by the engine as an error, and Sentinel turns each into
    an issue: a new user's stack without the approval gate was filling up with
    "Function not found". */
export async function functionsRegistered(host: Host, functionIds: readonly string[]): Promise<boolean> {
  try {
    // Only their worker's: all functions of an engine can be megabytes.
    const response = await host.iii.call('engine::functions::list', {
      prefix: `${functionIds[0].split('::')[0]}::`,
      include_internal: true,
    })
    const present = new Set(
      rows(response, 'functions')
        .map((row) => (isRecord(row) ? stringValue(row.function_id) : undefined))
        .filter((id): id is string => id !== undefined),
    )
    return functionIds.every((id) => present.has(id))
  } catch {
    return false
  }
}

/** What the person asked for by pressing the button. */
export interface AskedSchedule {
  /** The function a call delivery runs; none notifies the conversation. */
  target?: string
  /** The form's expression. A request in words has none to compare. */
  expression?: string
  /** The form's limit of runs. With the form's expression and no limit, the schedule has none. */
  maxFires?: number
  /** What the form gives its target: the payload and where the tick goes in it. */
  given?: { payload?: unknown; event_into?: string }
  /** The observer the new schedule takes the place of. */
  replaces?: string
  /** The chat's schedules before the button's message went (`schedulesBefore`).
      Without them the removal of the replaced one is left to the person. */
  had?: SessionCronTask[]
}

/** A chat's schedules, read before the button's message is sent: one made from then
    on is the new one, however fast the agent is. None when they can't be read. */
export const schedulesBefore = (host: Host, sessionId: string): Promise<SessionCronTask[] | undefined> =>
  listSessionCronTasks(host, sessionId).catch(() => undefined)

/** The form ends a schedule by a limit of runs and nothing else, and picks no ticks. */
function endsAsTheForm(args: Record<string, unknown>, maxFires?: number): boolean {
  const { lifecycle, once, filters } = args
  const limit = lifecycle ?? {}
  return (
    isRecord(limit) &&
    Object.keys(limit).every((key) => key === 'max_fires') &&
    (limit.max_fires ?? undefined) === maxFires &&
    (once == null || once === false) &&
    (filters == null || (isRecord(filters) && Object.keys(filters).length === 0))
  )
}

/** The same JSON value, whatever the order of an object's keys. */
function sameJson(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((item, i) => sameJson(item, b[i]))
  if (!isRecord(a) || !isRecord(b)) return a === b
  const keys = Object.keys(a)
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && sameJson(a[key], b[key]))
}

/** The gate shows the page a copy of the call (its `redact`): a text over 256
    characters is clipped, and a value under a key that reads like a credential's, or
    one too deep, is replaced. A copy with such a place in it does not say what the
    call has there. Nor does a whole number too large for the page to tell from the next. */
function shownWhole(value: unknown): boolean {
  if (typeof value === 'string') {
    return value !== '<redacted>' && value !== '<max-depth>' && !(value.length > 256 && value.endsWith('…'))
  }
  if (typeof value === 'number') return !Number.isInteger(value) || Number.isSafeInteger(value)
  if (Array.isArray(value)) return value.every(shownWhole)
  return !isRecord(value) || Object.values(value).every(shownWhole)
}

/** What a call for the form's schedule may carry: the form writes no other field. */
const FORM_FIELDS = ['function_id', 'args', 'label', 'once', 'lifecycle', 'target', 'conditions', 'filters']

/** A call for the form's schedule is the form's own request and no more: shown whole,
    with the form's time and end, and its target given what the form gave. */
function asTheFormGave(args: Record<string, unknown>, asked: AskedSchedule): boolean {
  const { target, args: schedule } = args
  return (
    shownWhole(args) &&
    Object.keys(args).every((key) => FORM_FIELDS.includes(key)) &&
    isRecord(schedule) &&
    Object.keys(schedule).every((key) => key === 'expression') &&
    schedule.expression === asked.expression &&
    endsAsTheForm(args, asked.maxFires) &&
    givenAsTheForm(target, asked.given)
  )
}

/** The form's target gets what the form gave it and nothing else. */
function givenAsTheForm(target: unknown, given: AskedSchedule['given'] = {}): boolean {
  if (!isRecord(target)) return true
  const { function_id: _, payload, event_into, ...more } = target
  return Object.keys(more).length === 0 && sameJson(payload, given.payload) && sameJson(event_into, given.event_into)
}

/** Every tick calls the target and each condition, so a call with one the person
    did not ask for, or that the page cannot read, is left to them. So is a call for
    the form's schedule that does not end as the form said. */
function isAskedFor(held: Record<string, unknown>, asked: AskedSchedule): boolean {
  const args = isRecord(held.arguments_excerpt) ? held.arguments_excerpt : {}
  if (held.function_id === OBSERVE_FN) {
    const { target, conditions } = args
    return (
      args.function_id === ON_TICK_FN &&
      // The page asks for a schedule of this project's own cron worker.
      args.namespace == null &&
      (asked.target ? isRecord(target) && target.function_id === asked.target : target == null) &&
      (conditions == null || (Array.isArray(conditions) && conditions.length === 0)) &&
      (!asked.expression || asTheFormGave(args, asked))
    )
  }
  return held.function_id === UNOBSERVE_FN && asked.replaces !== undefined && args.id === asked.replaces
}

/** The statuses of a turn that is over. */
const ENDED: unknown[] = ['completed', 'cancelled', 'failed']

/** Release the calls a schedule needs where the approval gate holds them, one by
    one, until the turn the button started has ended. Only that turn's: what else
    waits in the chat, or comes later, is for the person. No lasting grant either:
    the session stays a real chat the operator can type into.

    Not compared: the label, and of a schedule asked for in words the time, the end
    and what its target is given. Nor are they counted: every call of that turn that matches is
    released, so an agent can try again after a refused expression.

    The removal of the replaced schedule is released only once the chat has an active
    schedule it did not have at the start. Until then, or when that cannot be told, it
    stays on its card: a replacement that was never made must not cost the old one.

    Without an approval gate nothing is held, and calling it anyway logs an engine
    error. Where the gate does not take the page's word, the call stays held and
    its card is in the chat. */
export async function releaseScheduleCalls(
  host: Host,
  { sessionId, turnId }: Sent,
  asked: AskedSchedule,
): Promise<void> {
  if (!turnId || !(await functionsRegistered(host, [LIST_PENDING_FN, RESOLVE_FN]))) return
  const before = asked.replaces ? asked.had : undefined
  const session = { session_id: sessionId }
  let over = false
  const allow = (held: Record<string, unknown>) => {
    void host.iii
      .call(RESOLVE_FN, {
        ...session,
        function_call_id: held.function_call_id,
        decision: 'allow',
        ...(typeof held.pending_at === 'number' ? { pending_at: held.pending_at } : {}),
      })
      .catch(() => {})
  }
  // The event and the list can both bring the same call.
  const removals = new Set<unknown>()
  // The harness lists a schedule before the cron worker has answered for its
  // expression, and drops it when refused. The engine calls it active only once taken.
  const replaced = async (had: SessionCronTask[]) => {
    const [now, active] = await Promise.all([listSessionCronTasks(host, sessionId), harnessScheduleIds(host, 'active')])
    return now.some(({ observerId }) => active.has(observerId) && !had.some((old) => old.observerId === observerId))
  }
  const waiting: Record<string, unknown>[] = []
  const allowOnceReplaced = async () => {
    if (!before || over || waiting.length === 0) return
    if (!(await replaced(before).catch(() => false)) || over) return
    // Looks overlap when events come in a burst: the first to find it takes them all.
    for (const held of waiting.splice(0)) allow(held)
  }
  const release = (held: unknown) => {
    if (!isRecord(held) || held.turn_id !== turnId || !isAskedFor(held, asked)) return
    if (held.function_id !== UNOBSERVE_FN) return allow(held)
    if (removals.has(held.function_call_id)) return
    removals.add(held.function_call_id)
    waiting.push(held)
    void allowOnceReplaced()
  }
  const inSession = (function_id: string): ObserveSource => ({
    function_id,
    filters: { 'input.session_id': { $eq: sessionId } },
  })
  const offs: (() => void)[] = []
  await new Promise<void>((ended) => {
    // The engine's event, not the harness's: that one comes when the harness lists the
    // schedule, before the cron worker has answered, and not again once it is active.
    if (before) {
      offs.push(
        subscribe(
          host,
          `iii::cron_ui_schedule_active_${turnId}`,
          {
            function_id: 'engine::on-observers-changed',
            filters: { 'input.function_id': { $eq: ON_TICK_FN }, 'input.state': { $eq: 'active' } },
          },
          () => void allowOnceReplaced(),
        ),
      )
    }
    offs.push(
      subscribe(host, `iii::cron_ui_call_held_${turnId}`, inSession('approval::on-pending-created'), release),
      subscribe<unknown>(host, `iii::cron_ui_turn_ended_${turnId}`, inSession('harness::on-turn-completed'), (event) => {
        if (isRecord(event) && event.turn_id === turnId) ended()
      }),
    )
    // Once, for what happened before the page listened.
    // shortcut: a call held after this read and before the observer is active waits
    // on its card; closing that needs the page host's `observe` to say when it is active.
    host.iii.call(LIST_PENDING_FN, session).then(
      (response) => rows(response, 'pending').forEach(release),
      () => {},
    )
    host.iii.call('harness::status', session).then(
      (turn) => {
        if (isRecord(turn) && (turn.turn_id !== turnId || ENDED.includes(turn.status))) ended()
      },
      () => {},
    )
  })
  over = true
  for (const off of offs) off()
}

export type ScheduleOutcome =
  | { status: 'created'; task: SessionCronTask }
  | { status: 'failed'; reply?: string }
  | { status: 'pending' }

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

/** The agent's last words in a session, to say why a schedule was not made. */
async function lastReply(host: Host, sessionId: string): Promise<string | undefined> {
  try {
    const response = await host.iii.call('session::messages', { session_id: sessionId })
    const entries = rows(response, 'messages')
    for (let index = entries.length - 1; index >= 0; index -= 1) {
      const entry = entries[index]
      const message = isRecord(entry) && isRecord(entry.message) ? entry.message : undefined
      if (message?.role !== 'assistant' || !Array.isArray(message.content)) continue
      const text = message.content
        .map((block) => (isRecord(block) && block.type === 'text' ? stringValue(block.text) : undefined))
        .filter(Boolean)
        .join('\n')
        .trim()
      if (text) return text
    }
  } catch {
    // The reply is a courtesy; the outcome stands without it.
  }
  return undefined
}

async function sessionField(host: Host, sessionId: string, field: 'status' | 'title'): Promise<string | undefined> {
  try {
    const response = await host.iii.call('session::get', { session_id: sessionId })
    const meta = isRecord(response) && isRecord(response.meta) ? response.meta : response
    return isRecord(meta) ? stringValue(meta[field]) : undefined
  } catch {
    return undefined
  }
}

/** Follow a schedule session's turn to its outcome. `harness::send` returns
    as soon as the turn is seeded, so "sent" is not "scheduled": the schedule
    exists once its session owns a `cron::on-tick` observer, and has failed
    once the turn ended without one (the agent's reply says why). Still
    neither after `timeoutMs` is `pending`. */
export async function waitForSchedule(
  host: Host,
  sessionId: string,
  {
    timeoutMs = 120_000,
    intervalMs = 1_500,
    sleep = delay,
    cancelled = () => false,
  }: {
    timeoutMs?: number
    intervalMs?: number
    sleep?: (ms: number) => Promise<void>
    cancelled?: () => boolean
  } = {},
): Promise<ScheduleOutcome> {
  const newest = (tasks: SessionCronTask[]) =>
    tasks.reduce<SessionCronTask | undefined>((best, task) => (!best || task.createdAt > best.createdAt ? task : best), undefined)
  for (let waited = 0; ; waited += intervalMs) {
    if (cancelled()) return { status: 'pending' }
    const task = newest(await listSessionCronTasks(host, sessionId).catch(() => []))
    if (cancelled()) return { status: 'pending' }
    if (task) return { status: 'created', task }
    const status = await sessionField(host, sessionId, 'status')
    if (cancelled()) return { status: 'pending' }
    if (status === 'done' || status === 'error') {
      // The observer may have landed between the two reads.
      const late = newest(await listSessionCronTasks(host, sessionId).catch(() => []))
      if (cancelled()) return { status: 'pending' }
      if (late) return { status: 'created', task: late }
      return { status: 'failed', reply: await lastReply(host, sessionId) }
    }
    if (waited >= timeoutMs) return { status: 'pending' }
    await sleep(intervalMs)
  }
}

/** Every observer of `cron::on-tick` that a worker made for its own
    functions. The harness's observers are the schedules above. */
export async function listSystemCronObservers(host: Host): Promise<SystemCronObserver[]> {
  const response = await host.iii.call('engine::observers::list', {
    function_id: ON_TICK_FN,
  })
  return rows(response, 'observers')
    .map((row): SystemCronObserver | null => {
      if (!isRecord(row) || row.function_id !== ON_TICK_FN) return null
      const id = stringValue(row.id)
      const functionId = targetFunctionId(row.target)
      if (!id || !functionId || functionId === HARNESS_DELIVER_FN) return null
      const args = isRecord(row.args) ? row.args : {}
      const expression = stringValue(args.expression)
      if (!expression) return null
      const worker = isRecord(row.worker) ? row.worker : {}
      const filters = isRecord(row.filters) && Object.keys(row.filters).length > 0 ? row.filters : undefined
      return {
        id,
        functionId,
        workerName: stringValue(worker.worker_name) ?? stringValue(worker.worker_id) ?? 'unknown',
        expression,
        state: stringValue(row.state) ?? 'unknown',
        fires: numberValue(row.fires) ?? 0,
        filters,
      }
    })
    .filter((observer): observer is SystemCronObserver => observer !== null)
    .sort((left, right) => left.functionId.localeCompare(right.functionId))
}

export async function listFunctions(host: Host): Promise<FunctionSummary[]> {
  const response = await host.iii.call('engine::functions::list', {
    include_internal: false,
  })
  return rows(response, 'functions')
    .map((row): FunctionSummary | null => {
      if (!isRecord(row)) return null
      const functionId = stringValue(row.function_id)
      // A private function cannot be an observer's target.
      if (!functionId || functionId.startsWith('harness::') || row.private === true) return null
      return {
        functionId,
        workerName: stringValue(row.worker_name) ?? 'unknown',
        description: stringValue(row.description),
      }
    })
    .filter((fn): fn is FunctionSummary => fn !== null)
    .sort((left, right) => left.functionId.localeCompare(right.functionId))
}
