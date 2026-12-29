/**
 * What a chat waits for (`harness::waiting::list`), and the words for it at the
 * end of the chat. The harness decides what is there and whether the agent
 * waits for it; here it only gets its sentence.
 */

/** `waiting`: the agent goes on by itself after it. `running`: it only runs
 *  along. */
export type WaitingState = 'waiting' | 'running' | 'needs_you' | 'stuck'

export interface WaitingEntry {
  id: string
  /** `subagent`, `command`, `server`, `monitor`, `observer`, `timer`,
   *  `approval`, `question`, `person`, `action`, or one a newer harness knows. */
  kind: string
  state: WaitingState
  /** Absent when nobody gave it words. Never a command line. */
  title?: string
  sinceMs?: number
  untilMs?: number
  /** The chat to open for it. */
  sessionId?: string
  canStop: boolean
  /** Something iii did not start ends with it, or can: ask before stopping it. */
  askFirst: boolean
  /** It goes on once the person has done what the `action` says. */
  needsPerson: boolean
  /** Why its last Stop failed, where its worker says so afterwards. */
  stopError?: string
}

export interface WaitingList {
  entries: WaitingEntry[]
  /** Parts of the answer nobody could give: `commands`, `subagents`, … */
  unknown: string[]
  /** The harness's clock minus this tab's. */
  skewMs: number
  /** When the turn that runs now began, on the harness's clock. */
  turnStartedMs?: number
}

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() !== '' ? value : undefined
const time = (value: unknown): number | undefined =>
  typeof value === 'number' && Number.isFinite(value) ? value : undefined
const STATES: readonly unknown[] = ['waiting', 'running', 'needs_you', 'stuck']

/** Rows of the list that say something this page doesn't know. */
const UNREADABLE = 'unreadable'

/** The harness's answer, asked for at `askedAtMs`: it looks at its clock first
 *  and may take seconds to ask the others. One without a list is a reading that
 *  failed; a row nobody can read here is in `unknown`. */
export function parseWaitingList(raw: unknown, askedAtMs: number): WaitingList {
  const answer = (raw ?? {}) as Record<string, unknown>
  const { items } = answer
  if (!Array.isArray(items)) throw new Error('the answer has no list')
  const entries = items.flatMap((item): WaitingEntry[] => {
    const row = (item ?? {}) as Record<string, unknown>
    const [id, kind] = [text(row.id), text(row.kind)]
    if (!id || !kind || !STATES.includes(row.state)) return []
    return [
      {
        id,
        kind,
        state: row.state as WaitingState,
        title: text(row.title),
        sinceMs: time(row.since_ms),
        untilMs: time(row.until_ms),
        sessionId: text(row.session_id),
        canStop: row.can_stop === true,
        askFirst: row.ask_first === true,
        needsPerson: row.needs_person === true,
        stopError: text(row.stop_error),
      },
    ]
  })
  const parts: unknown[] = Array.isArray(answer.unknown) ? answer.unknown : []
  const unknown = parts.filter((part) => typeof part === 'string')
  if (entries.length < items.length) unknown.push(UNREADABLE)
  const now = time(answer.now_ms)
  return {
    entries,
    unknown,
    skewMs: now === undefined ? 0 : now - askedAtMs,
    turnStartedMs: time(answer.turn_started_ms),
  }
}

/** What a shell or another harness's agent runs. */
export const isCommand = ({ kind }: WaitingEntry): boolean =>
  ['command', 'server', 'monitor'].includes(kind)

/** The harness calls it stuck this long after its time. */
const OVERDUE_MS = 60_000

/** Looking again without a ring: a few times, each after twice as long, until
 *  something has changed. Then the next ring, or opening the chat, reads it. */
const AGAIN_MS = 30_000
const AGAIN_AT_MOST = 5

/** When to read the list again although nothing rings, in ms from `now` (the
 *  harness's clock); null when a ring says all. `lostCommands` as in
 *  {@link uncheckedWords}. `tries`: how often in a row that brought nothing new. */
export function readAgainIn(
  list: WaitingList,
  now: number,
  lostCommands: boolean,
  tries = 0,
): number | null {
  const again = tries < AGAIN_AT_MOST ? AGAIN_MS * 2 ** tries : null
  const due: number[] = []
  for (const { untilMs, state } of list.entries) {
    if (!untilMs || state === 'stuck') continue
    const left = untilMs + OVERDUE_MS + 1_000 - now
    // What is overdue and not called stuck goes on for its own reasons: a
    // monitor that still prints. Its end rings.
    if (left > 0) due.push(left)
    else if (again) due.push(again)
  }
  // Whoever could not answer may be back. Without a shell at all nobody will be,
  // and a row this page can't read stays one.
  const mayBeBack = list.unknown.filter((part) => part !== UNREADABLE)
  if (again && uncheckedWords(mayBeBack, lostCommands)) due.push(again)
  return due.length > 0 ? Math.max(1_000, Math.min(...due)) : null
}

/** What stands beside a running turn: not what the turn started itself, which
 *  the turn shows, and no sub-agent, which has its chip above the composer
 *  while a turn runs. */
export function besideTurn(
  entries: readonly WaitingEntry[],
  turnStartedMs = Number.POSITIVE_INFINITY,
): WaitingEntry[] {
  return entries.filter(
    ({ state, kind, sinceMs }) =>
      state === 'needs_you' ||
      (kind !== 'subagent' && (sinceMs ?? 0) < turnStartedMs),
  )
}

const KINDS: Record<string, readonly [one: string, several: string]> = {
  subagent: ['sub-agent', 'sub-agents'],
  command: ['command', 'commands'],
  server: ['server', 'servers'],
  monitor: ['monitor', 'monitors'],
  observer: ['observer', 'observers'],
  timer: ['timer', 'timers'],
}
/** What an observer waits or listens for. */
const EVENT = ['event', 'events'] as const
const OTHER = ['task', 'tasks'] as const

export const kindWord = (kind: string): string => (KINDS[kind] ?? OTHER)[0]

/** "2 sub-agents and 1 command". `observer`: how an observer is called. */
export function counted(
  entries: readonly WaitingEntry[],
  observer = KINDS.observer,
): string {
  const counts = new Map<string, number>()
  for (const { kind } of entries) {
    const known = kind in KINDS ? kind : ''
    counts.set(known, (counts.get(known) ?? 0) + 1)
  }
  const parts = [...counts]
    .sort(([a], [b]) => order(a) - order(b))
    .map(([kind, n]) => {
      const words = kind === 'observer' ? observer : (KINDS[kind] ?? OTHER)
      return `${n} ${words[n === 1 ? 0 : 1]}`
    })
  const last = parts.pop() ?? ''
  return parts.length > 0 ? `${parts.join(', ')} and ${last}` : last
}
const order = (kind: string) => {
  const at = Object.keys(KINDS).indexOf(kind)
  return at < 0 ? Number.MAX_SAFE_INTEGER : at
}

const STATE_WORDS = {
  waiting: 'Waiting',
  running: 'Running',
  needs_you: 'Needs you',
  stuck: 'Stuck',
}
export const stateWord = ({ kind, state }: WaitingEntry): string =>
  kind === 'observer' && state === 'running' ? 'Listening' : STATE_WORDS[state]

const article = (word: string) => (/^[aeiou]/.test(word) ? 'an' : 'a')

export function clockTime(ms: number, now: number): string {
  const at = new Date(ms)
  const words = at.toLocaleTimeString([], {
    hour: '2-digit',
    minute: '2-digit',
  })
  if (at.toDateString() === new Date(now).toDateString()) return words
  const day = at.toLocaleDateString([], { day: 'numeric', month: 'short' })
  return `${words}, ${day}`
}

export interface WorkLine {
  title: string
  /** For a narrow chat, where the title would be cut off in the middle. */
  short?: string
  /** Quieter, after the title. */
  detail?: string
  /** The entries the title is about. */
  about: WaitingEntry[]
  state: 'waiting' | 'running' | 'stuck'
  /** Since when, for the clock. */
  sinceMs?: number
}

/**
 * One sentence for everything that goes on without the person. Only what is
 * waited for counts when something is; the rest stands in Details.
 */
export function workLine(
  entries: readonly WaitingEntry[],
  now: number,
): WorkLine | null {
  const of = (state: WaitingState) =>
    entries.filter((entry) => entry.state === state)
  const state = (['waiting', 'stuck', 'running'] as const).find(
    (each) => of(each).length > 0,
  )
  if (!state) return null
  const about = of(state)
  const [only] = about
  const since = about.flatMap((entry) => entry.sinceMs ?? [])
  const line = {
    about,
    state,
    sinceMs: since.length > 0 ? Math.min(...since) : undefined,
  }
  // An observer that nobody waits for doesn't run, it listens.
  const listens =
    state === 'running' && about.every(({ kind }) => kind === 'observer')
  if (about.length > 1) {
    const titles = about.flatMap((entry) => entry.title ?? [])
    const verb = {
      waiting: 'Waiting on',
      stuck: 'Stuck:',
      running: listens ? 'Listening for' : 'Running',
    }
    const beside = state === 'running' && !listens
    const kinds = new Set(about.map(({ kind }) => kindWord(kind)))
    return {
      ...line,
      short: kinds.size > 1 ? `${verb[state]} ${about.length}` : undefined,
      title: `${verb[state]} ${counted(about, beside ? undefined : EVENT)}`,
      detail: titles.join(', ') || undefined,
    }
  }
  if (state === 'waiting' && only.kind === 'timer' && only.untilMs) {
    // The time says it all: a clock beside it would count the wrong way.
    return {
      ...line,
      title: `Waiting until ${clockTime(only.untilMs, now)}`,
      detail: only.title,
      sinceMs: undefined,
    }
  }
  if (only.title)
    return { ...line, title: `${stateWord(only)} · ${only.title}` }
  const kind = only.kind === 'observer' ? EVENT[0] : kindWord(only.kind)
  const verb = {
    waiting: 'Waiting on',
    stuck: 'Stuck on',
    running: listens ? 'Listening for' : 'Running',
  }
  return { ...line, title: `${verb[state]} ${article(kind)} ${kind}` }
}

/** What nobody could check, in a sentence; never taken for "nothing".
 *  `lostCommands`: this chat's list had commands before, or a shell is there
 *  that can name them. Where it never had
 *  any, there may be no shell at all, and that is not news in every chat. */
export function uncheckedWords(
  unknown: readonly string[],
  lostCommands: boolean,
): string | null {
  // Also a part that only a newer harness knows. Which commands are servers is
  // no news: they are listed all the same.
  const isElse = (part: string) =>
    !['commands', 'subagents', 'observers', 'servers'].includes(part)
  const parts = [
    lostCommands && unknown.includes('commands') ? 'background commands' : null,
    unknown.includes('subagents') ? 'sub-agents' : null,
    unknown.includes('observers') ? 'what it observes' : null,
    unknown.some(isElse) ? 'part of the list' : null,
  ].filter((part) => part !== null)
  return parts.length > 0 ? `Couldn't check ${parts.join(' and ')}` : null
}

/** What only the person can do, as the chat's own agent says it. */
export const ownAction = (
  entries: readonly WaitingEntry[],
  conversationId: string,
): WaitingEntry | undefined =>
  entries.find(
    (entry) => entry.kind === 'action' && entry.sessionId === conversationId,
  )

/**
 * What the chat hears when the person answers its `ownAction` with a button. Never
 * the agent's own words: it is a message of the person's, and they would become an
 * order or a permission of theirs.
 */
export const ACTION_REPLY = {
  done: 'I did what you said only I can do. Look again and go on. This allows nothing new.',
  yours:
    "That isn't mine to do. If your task needs it and you may already do it, do it yourself, else find another way. This allows nothing new. If only I can do it, tell me why in one sentence before you ask again.",
} as const

/** Whether a message of the person's would answer something else the chat asks. */
export const asksItself = (
  entries: readonly WaitingEntry[],
  conversationId: string,
): boolean =>
  entries.some(
    ({ kind, sessionId, state }) =>
      state === 'needs_you' &&
      kind !== 'action' &&
      sessionId === conversationId,
  )

/** The sub-agents that need the person, each once, with what it asked first.
 *  The chat's own cards stand in it. `approvalsHere`: the sub-agents whose
 *  approval does too. */
export function needingYou(
  entries: readonly WaitingEntry[],
  conversationId: string,
  approvalsHere?: ReadonlySet<string>,
): WaitingEntry[] {
  // What the chat itself says the person has to do has a line of its own.
  const own = ownAction(entries, conversationId)
  const asks = entries.filter(
    (entry) => entry.state === 'needs_you' && entry !== own,
  )
  // The chat asks itself: that comes first, and the card is there.
  if (asks.some((entry) => entry.sessionId === conversationId)) return []
  // Something to do elsewhere waits behind what can be answered here.
  asks.sort((a, b) => Number(a.kind === 'action') - Number(b.kind === 'action'))
  const seen = new Set<string>()
  return asks.filter(({ kind, sessionId }) => {
    if (sessionId === undefined || seen.has(sessionId)) return false
    if (kind === 'approval' && approvalsHere?.has(sessionId)) return false
    seen.add(sessionId)
    return true
  })
}
