import { parseMarkdownFileLink } from '@/lib/markdown-file-link'
import { isTroubleOver, turnFailedOn } from '@/lib/model-trouble'
import {
  formatTurnDuration,
  harnessTurnOf,
  turnDurationMs,
} from '@/lib/turn-summary'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
} from '@/types/chat'
import { earlierAnswers, isProgressNote } from './earlier-answer'
import { type FlatTimelineRow, rowEntryIds } from './transcript-window'

/**
 * Which rows of a chat stand behind one line. `createTurnFolds` says it for
 * finished turns: the way to an answer is "Worked for 9s". The rule is T3
 * Code's (`deriveTurnFolds`, see ade/NOTICE), read from iii's rows. Any other
 * rule can make folds of its own: `foldRows` only asks what a fold hides, and
 * where its line stands.
 */
export interface Fold {
  /** Stays the same while the fold grows and older pages load. */
  key: string
  label: string
  /** Key of the row the line stands above. */
  anchor: string
  /** The transcript entries behind the line. */
  hidden: ReadonlySet<string>
  /** Every entry of its part of the turn, also what stays in sight. */
  members?: ReadonlySet<string>
}

/** Calls that put something in front of the person to answer. */
export const QUESTION_IDS: ReadonlySet<string> = new Set([
  'harness::ask',
  'ade::working-directory::propose',
])

/** `![…]` anywhere. Not a pattern: that one reads the rest again at every `![`. */
const hasImage = (text: string) => {
  const at = text.indexOf('![')
  return at !== -1 && text.includes(']', at + 2)
}
const LINK_RE = /\]\(\s*<?([^)\s>]+)/g
/** As `parseStorageLink` reads it. */
const STORAGE_RE = /^iii:\/\/storage\//i
/** It may still wait for an answer. */
const QUESTION_RE = /[?？؟]["'”’)*_]*$/

/** What one message or event set off, down to the next one. */
interface Stretch {
  opener: Message | null
  /** The entries of the row it stands in. */
  opening: readonly string[]
  rows: FlatTimelineRow[]
  /** The harness's name for the turn, where a row tells it. */
  turn: string | null
}

type Turn = [Stretch, ...Stretch[]]

const messagesOf = (row: FlatTimelineRow): Message[] => {
  if (row.kind === 'fold') return []
  return row.kind === 'activity-group'
    ? row.row.items.map((item) => item.message)
    : [row.message]
}

/**
 * A notice that was sent to the agent, and not only written down: what woke
 * Claude Code (`e_idem_cc_wake_…`), a click on an A2UI surface. `harness::send`
 * names its message by the sender's key, the queue, or not at all, and so does a
 * fork every copy. One too few hides an answer. One too many, as in a fork,
 * gives the work above it a line of its own.
 */
export const isSentNotice = (message: Message) =>
  message.role === 'system' &&
  message.kind === 'notice' &&
  /^e_(?:idem_|q_|[0-9a-f]{32}$)/.test(message.id)

/** The message a row starts a turn with, if it does. */
function openerOf(row: FlatTimelineRow): Message | null {
  if (row.kind === 'activity-group') {
    // An event that only called a function, or was not due yet, wakes nobody.
    for (const item of row.row.items) {
      if (item.kind !== 'observer-activity') return null
      if (item.notification) return item.notification
    }
    return null
  }
  if (row.kind !== 'message') return null
  if (isSentNotice(row.message)) return row.message
  if (row.message.role !== 'user') return null
  // The harness sent the reply back for its form, or somebody typed
  // `/compact`: the turn goes on.
  return row.message.validation || row.message.command ? null : row.message
}

const turnNames = new WeakMap<Message, string | null>()
function turnNameOf(message: Message): string | null {
  let name = turnNames.get(message)
  if (name === undefined) {
    name = harnessTurnOf(message.id)
    turnNames.set(message, name)
  }
  return name
}

function turnOf(row: FlatTimelineRow): string | null {
  if (row.kind === 'fold') return null
  if (row.kind !== 'activity-group') return turnNameOf(row.message)
  for (const { message } of row.row.items) {
    const turn = turnNameOf(message)
    if (turn) return turn
  }
  return null
}

/** The rows by turn. A message the person sent while it ran splits it in
 *  parts, each with a line of its own. */
function turnsOf(rows: readonly FlatTimelineRow[]): Turn[] {
  const stretches: { opening: FlatTimelineRow | null; stretch: Stretch }[] = []
  const start = (opening: FlatTimelineRow | null, opener: Message | null) => {
    const stretch: Stretch = {
      opener,
      opening: opening ? rowEntryIds(opening) : [],
      rows: [],
      turn: null,
    }
    stretches.push({ opening, stretch })
    return stretch
  }
  let current: Stretch | undefined
  for (const row of rows) {
    const opener = openerOf(row)
    if (opener) {
      current = start(row, opener)
      continue
    }
    const turn = turnOf(row)
    // A turn that is run again has no message of its own.
    if (!current || (turn && current.turn && turn !== current.turn)) {
      current = start(null, null)
    }
    current.turn ??= turn
    current.rows.push(row)
  }

  const turns: Turn[] = []
  for (const { opening, stretch } of stretches) {
    const turn = turns.at(-1)
    const part = turn?.at(-1)
    if (!turn || !part || !stretch.turn || stretch.turn !== part.turn) {
      turns.push([stretch])
      continue
    }
    const { opener } = stretch
    if (opener?.role === 'user' && !opener.notification) {
      turn.push(stretch)
      continue
    }
    // An event or a notice in the middle of a turn begins nothing new.
    if (opening) part.rows.push(opening)
    part.rows.push(...stretch.rows)
  }
  return turns
}

/** Of the agent itself, and not about it. */
const isAgents = (message: Message) =>
  message.role !== 'system' && message.role !== 'user'

const isStopNotice = (message: Message) =>
  message.role === 'system' && message.id.endsWith('_stopped')

const isCompaction = (message: Message) =>
  message.role === 'system' && message.kind === 'compaction'

const isCommand = (message: Message) =>
  message.role === 'user' && message.command === true

/** A reply that says something: one that is only calls has empty words. */
const isWords = (message: Message): message is AssistantMessage =>
  message.role === 'assistant' &&
  (message.content.trim() !== '' || Boolean(message.pictures?.length))

/** The agent goes on after this: with a call, or with a reply in the form the
 *  harness asked for. */
const goesOn = (message: Message) =>
  message.role === 'function-call' ||
  (message.role === 'user' && message.validation === true)

/** Up to here a step with a link names the file it is at: "Updated a.ts". */
const SHORT_NOTE = 180

/** A reply with something in it that the person may want to have. */
export function holdsMore({
  content,
  pictures,
  stopReason,
}: AssistantMessage): boolean {
  if (pictures?.length || hasImage(content)) return true
  if (QUESTION_RE.test(content.trim())) return true
  const links = Array.from(content.matchAll(LINK_RE), ([, href]) => href)
  if (links.some((href) => STORAGE_RE.test(href))) return true
  const isNote = stopReason !== 'end' && content.trim().length < SHORT_NOTE
  if (isNote || isProgressNote(content.trim())) return false
  for (const href of links) {
    // One to a line shows where something is.
    const file = parseMarkdownFileLink(href)
    if (file && !file.range) return true
  }
  return false
}

/** The entry a message is a block of: `<entry>:<index>`. */
const entryOf = (message: Message) => message.id.replace(/:\d+$/, '')

/** Replies whose steps can say `end` too: the claude-code worker's, and those
 *  written without an id (the pi worker), imported from another app or copied
 *  into a fork (`harness/contracts/entry-ids.json`). Any other one is believed. */
const SAYS_END_ALWAYS = /^(?:cc-|e_[0-9a-f]{32}(?::|$))/

/**
 * The replies the agent had come to an end on, though the turn goes on below:
 * something waited for it, or its harness went on by itself. With whatever there
 * is between, also nothing: not every harness writes down what woke it.
 *
 * A step ends on its calls, and they are blocks of the same entry. Where every
 * entry says `end` (`SAYS_END_ALWAYS`), a call that comes next is taken for the
 * step's own; `tellsSteps` rules that out. A reply that the harness sent back for
 * its form was no answer.
 */
function answersOnTheWay(
  messages: readonly Message[],
  tellsSteps: boolean,
): Set<Message> {
  const found = new Set<Message>()
  let next: Message | undefined
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index]
    if (message.role === 'thought') continue
    if (message.role === 'assistant' && !isWords(message)) continue
    if (isWords(message) && next) {
      const ended =
        message.stopReason === 'end' || message.stopReason === 'length'
      const sameEntry = entryOf(next) === entryOf(message)
      const tellsItsEnd = tellsSteps || !SAYS_END_ALWAYS.test(message.id)
      const isAnswer =
        sameEntry || (next.role === 'function-call' && !tellsItsEnd)
          ? found.has(next)
          : ended && !(next.role === 'user' && next.validation)
      if (isAnswer) found.add(message)
      // Two that ended, one after the other: the second is no step either.
      if (
        ended &&
        next.role === 'assistant' &&
        next.stopReason === 'end' &&
        !sameEntry
      ) {
        found.add(next)
      }
    }
    next = message
  }
  return found
}

interface TurnFacts {
  messages: Message[]
  /** Nothing from here on folds: the answer, and what comes after it. */
  end: number
  /** The last of the words that `end` begins. */
  answer: AssistantMessage | null
  /** The agent is done: it said so, and called nothing after its last words. */
  closed: boolean
  /** The same for a turn with another one below it, where a chat that was
   *  written long ago may not say how a reply ended. */
  wasClosed: boolean
  /** Done as well, if the chat rests: it said so, tidied up, and had no more
   *  to say. */
  tidiedUp: boolean
  stopped: boolean
  /** It ended on an error, which stands under it. */
  failed: boolean
  /** The row that says so, where there is one. */
  failure: Message | undefined
  /** Still being written. */
  stays: boolean
  /** Replies above `end` that don't fold. */
  kept: ReadonlySet<Message>
}

/** A call that needs nobody and is over, or no call and nothing to go on for. */
const isSettledStep = (message: Message) =>
  message.role === 'function-call'
    ? !message.running &&
      !message.pendingApproval &&
      !QUESTION_IDS.has(message.functionId)
    : !goesOn(message)

/** Whether a reply in this chat says of itself that a call follows it. */
const tellsSteps = (rows: readonly FlatTimelineRow[]) =>
  rows.some(
    (row) =>
      (row.kind === 'message' || row.kind === 'summary') &&
      isWords(row.message) &&
      row.message.stopReason === 'function_call',
  )

function readTurn(turn: Turn, chatTellsSteps: boolean): TurnFacts {
  const messages = turn.flatMap((part) => part.rows.flatMap(messagesOf))
  const lastStep = messages.reduce(
    (last, message, index) => (goesOn(message) ? index : last),
    -1,
  )
  const words = messages.flatMap((m, index) => (isWords(m) ? [index] : []))
  const closing = words.filter((index) => index > lastStep)
  const last = words.at(-1)
  const answer =
    last === undefined ? null : (messages[last] as AssistantMessage)
  const stopped =
    messages.some(isStopNotice) || answer?.stopReason === 'aborted'
  // What it ended on. One with work of the agent below it was tried again, or
  // is the turn's before: a message that waited is written ahead of it.
  const lastWork = messages.reduce(
    (found, message, index) => (isAgents(message) ? index : found),
    -1,
  )
  const failure = messages.slice(lastWork + 1).find(turnFailedOn)
  const ended = answer?.stopReason === 'end' || answer?.stopReason === 'length'
  const closed = closing.length > 0 && ended
  const tidiedUp =
    closing.length === 0 &&
    ended &&
    last !== undefined &&
    !SAYS_END_ALWAYS.test(messages[last].id) &&
    messages.slice(last + 1).every(isSettledStep)

  const kept = new Set<Message>()
  const end = closing[0] ?? messages.length
  // It came to no answer: its last words stand in for one.
  if (closing.length === 0 && answer) kept.add(answer)
  for (const reply of earlierAnswers(messages, end)) kept.add(reply)
  let next: Message | undefined
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index]
    if (isWords(message)) {
      const asks =
        next?.role === 'function-call' && QUESTION_IDS.has(next.functionId)
      if (asks || holdsMore(message)) kept.add(message)
      next = undefined
    } else if (message.role === 'function-call') next = message
  }
  const withOpeners = turn.flatMap(({ opener, rows }) => [
    ...(opener ? [opener] : []),
    ...rows.flatMap(messagesOf),
  ])
  for (const reply of answersOnTheWay(withOpeners, chatTellsSteps))
    kept.add(reply)
  for (const part of turn.slice(0, -1)) {
    // The message under it may answer it: "I'll rename it unless you object".
    const read = part.rows.flatMap(messagesOf).filter(isWords).at(-1)
    if (read) kept.add(read)
  }
  return {
    messages,
    end,
    answer,
    closed,
    wasClosed:
      closed || (closing.length > 0 && answer?.stopReason === undefined),
    tidiedUp,
    stopped,
    failed: answer?.stopReason === 'error' || failure !== undefined,
    failure,
    stays: messages.some(
      (m) => (m.role === 'assistant' || m.role === 'thought') && m.streaming,
    ),
    kept,
  }
}

/** Whether a message is a step on the way. Calls are asked one by one. */
function isStep(message: Message): boolean {
  switch (message.role) {
    case 'thought':
    case 'assistant':
      return true
    case 'user':
      return message.validation === true
    case 'system':
      // What the model was told, and what the line itself says. Anything
      // else is news for the person.
      return (
        message.kind === 'skills' ||
        message.kind === 'model-note' ||
        (message.kind === 'working-dir' && message.scope?.cause === 'moved') ||
        message.id.endsWith(':checklist') ||
        // The provider was away for a moment, and the turn went on.
        isTroubleOver(message) ||
        isStopNotice(message)
      )
    default:
      return false
  }
}

function foldsOf(
  turn: Turn,
  {
    messages,
    end,
    answer,
    wasClosed,
    tidiedUp,
    stopped,
    failed,
    failure,
    kept,
  }: TurnFacts,
  keepsInSight: (call: FunctionCallMessage) => boolean,
): Fold[] {
  const lastCompaction = messages.filter(isCompaction).at(-1)
  const hides = (message: Message, index: number) => {
    if (index >= end || kept.has(message)) return false
    // Also once a later turn got through: this one came to nothing.
    if (message === failure) return false
    if (isCompaction(message)) return message !== lastCompaction
    if (message.role !== 'function-call') return isStep(message)
    return (
      !message.pendingApproval &&
      !message.running &&
      !QUESTION_IDS.has(message.functionId) &&
      !keepsInSight(message)
    )
  }

  const [first] = turn
  const id =
    first.turn ?? first.opener?.id ?? answer?.id ?? messages[0]?.id ?? ''
  const over =
    stopped || !(wasClosed || tidiedUp)
      ? (failure ?? messages.filter(isAgents).at(-1))
      : answer
  const folds: Fold[] = []
  let index = 0
  turn.forEach((part, partIndex) => {
    const hidden = new Set<string>()
    let steps = 0
    for (const row of part.rows) {
      const behind = messagesOf(row).filter((m) => hides(m, index++))
      steps += behind.filter((message) => !isCompaction(message)).length
      // A thought that stands for a run of them takes the others along.
      const ids =
        row.kind === 'activity-group'
          ? behind.map((message) => message.id)
          : behind.length > 0
            ? rowEntryIds(row)
            : []
      for (const entry of ids) hidden.add(entry)
    }
    if (steps === 0) return
    const partEnd =
      partIndex === 0 || partIndex === turn.length - 1
        ? over
        : part.rows.flatMap(messagesOf).filter(isAgents).at(-1)
    const time = timeBetween(part.opener, partEnd, partIndex > 0)
    // Not "You stopped": another chat or a limit can do it as well.
    const did = partIndex > 0 ? 'Continued' : stopped ? 'Stopped' : 'Worked'
    const soFar =
      did === 'Worked' && !wasClosed && !tidiedUp && !failed ? ' so far' : ''
    folds.push({
      key: partIndex === 0 ? `turn:${id}` : `turn:${id}:${part.opener?.id}`,
      label: !time
        ? did + soFar
        : `${did} ${did === 'Stopped' ? 'after' : 'for'} ${time}${soFar}`,
      anchor: part.rows[0].key,
      hidden,
      members: new Set([...part.opening, ...part.rows.flatMap(rowEntryIds)]),
    })
  })
  return folds
}

function timeBetween(
  opener: Message | null,
  end: Message | null | undefined,
  /** After a message sent into the turn: when the turn itself began, maybe for
   *  a second time, says nothing about it. */
  isLater: boolean,
): string | null {
  if (!end) return null
  if (isLater && opener) {
    const took = end.createdAt - opener.createdAt
    return took > 0 ? formatTurnDuration(took) : null
  }
  // It measures from a message of the person: a notice began this one as well.
  const start: Message[] = opener
    ? [
        {
          id: opener.id,
          role: 'user',
          content: '',
          createdAt: opener.createdAt,
        },
      ]
    : []
  const ms = turnDurationMs([...start, end], end.id)
  return ms === null ? null : formatTurnDuration(ms)
}

/** The rows are made anew on every word, and a run of thoughts is too. */
function sameRow(a: FlatTimelineRow, b: FlatTimelineRow): boolean {
  if (a.kind !== b.kind || a.key !== b.key) return false
  if (a.kind === 'activity-group' && b.kind === 'activity-group') {
    const other = b.row.items
    return (
      a.row.items.length === other.length &&
      a.row.items.every((item, index) => item.message === other[index].message)
    )
  }
  if (a.kind === 'message' && b.kind === 'message') {
    return (
      a.message === b.message ||
      (a.message.role === 'thought' &&
        b.message.role === 'thought' &&
        a.message.streaming === b.message.streaming &&
        a.absorbedIds?.length === b.absorbedIds?.length)
    )
  }
  return a.kind === 'summary' && b.kind === 'summary' && a.message === b.message
}

const sameTurn = (a: Turn, b: Turn) =>
  a.length === b.length &&
  a.every((part, index) => {
    const { opener, opening, rows } = b[index]
    return (
      part.opener === opener &&
      part.opening.length === opening.length &&
      part.rows.length === rows.length &&
      part.rows.every((row, at) => sameRow(row, rows[at]))
    )
  })

interface KnownTurn {
  turn: Turn
  facts: TurnFacts
  /** As of the last time. */
  over: boolean
  folds?: readonly Fold[]
}

const NO_FOLDS: readonly Fold[] = []

/**
 * The folds of every turn that is over. The last one is when the agent closed
 * it: the chat rests a moment before the last rows arrive, and also while a
 * turn waits for an approval or a sub-agent. The last one has none when it
 * failed or was stopped: there is something to look at.
 * What a message cut off in the middle of its work folds with the next answer.
 *
 * A list asks on every word of a reply, so it has its own of these: a turn whose
 * messages are the same is not read again, and the folds are the same array
 * until one of them is another one.
 *
 * `keepsInSight` is the list's word on a call: it still runs in the background,
 * or shows a card. One that failed is a step like any other: the agent saw it
 * and went on. What ended the turn stands under it.
 */
export function createTurnFolds() {
  let known = new Map<string, KnownTurn>()
  let askedWith: ((call: FunctionCallMessage) => boolean) | undefined
  let readWith = false
  let previous = NO_FOLDS
  return (
    rows: readonly FlatTimelineRow[],
    {
      idle,
      keepsInSight,
    }: { idle: boolean; keepsInSight: (call: FunctionCallMessage) => boolean },
  ): readonly Fold[] => {
    const turns = turnsOf(rows)
    const tells = tellsSteps(rows)
    const next = new Map<string, KnownTurn>()
    const found: (readonly Fold[])[] = []
    // Right after a message is sent nothing says yet whether it starts a turn
    // or lands in the running one: until then the one above may be at work.
    let atWork = !idle
    let answeredBelow = false
    for (let index = turns.length - 1; index >= 0; index--) {
      const turn = turns[index]
      const [{ turn: name, opener, rows: own }] = turn
      const id = name ?? opener?.id ?? own[0]?.key ?? ''
      const before = known.get(id)
      const same =
        before !== undefined &&
        readWith === tells &&
        sameTurn(before.turn, turn)
      const facts = same ? before.facts : readTurn(turn, tells)
      const isLast = index === turns.length - 1
      const over = isLast
        ? !facts.stopped &&
          !facts.failed &&
          // `/compact` keeps the chat busy and the turn above it as it was.
          ((facts.closed &&
            (idle || facts.messages.slice(facts.end).some(isCommand))) ||
            (facts.tidiedUp && idle))
        : facts.stopped ||
          facts.failed ||
          // With closing words it may go on under the message, unless it had
          // come to rest before, or was over when the list first saw it.
          // Without them a message came into the middle of its work: it folds
          // when a newer answer is below. Folded once, it stays so.
          (facts.wasClosed
            ? !atWork || before?.over !== false
            : answeredBelow ||
              (before?.over === true && !before.facts.wasClosed))
      if (facts.messages.some(isAgents)) atWork = false
      const entry: KnownTurn = {
        turn,
        facts,
        over,
        folds: same && askedWith === keepsInSight ? before.folds : undefined,
      }
      next.set(id, entry)
      if (!over || facts.stays) continue
      if (!facts.stopped && !facts.messages.some(isAgents)) continue
      if (facts.wasClosed || facts.tidiedUp) answeredBelow = true
      entry.folds ??= foldsOf(turn, facts, keepsInSight)
      found.push(entry.folds)
    }
    const folds = found.reverse().flat()
    known = next
    askedWith = keepsInSight
    readWith = tells
    if (
      folds.length !== previous.length ||
      folds.some((fold, index) => fold !== previous[index])
    ) {
      previous = folds
    }
    return previous
  }
}

/** The entries that are behind a closed line. */
export function closedEntries(
  folds: readonly Fold[],
  isOpen: (key: string) => boolean,
): ReadonlySet<string> {
  const closed = new Set<string>()
  for (const fold of folds) {
    if (isOpen(fold.key)) continue
    for (const id of fold.hidden) closed.add(id)
  }
  return closed
}

/** What `foldRows` has to know, apart from the rows. `gone` is closed and no
 *  longer on its way out. */
export interface FoldView {
  /** By the key of the row they stand above. */
  lines: ReadonlyMap<
    string,
    readonly Extract<FlatTimelineRow, { kind: 'fold' }>[]
  >
  closed: ReadonlySet<string>
  gone: ReadonlySet<string>
}

export function foldView(
  folds: readonly Fold[],
  isOpen: (key: string) => boolean,
  /** By entry: it was on screen until its fold closed over it. */
  isLeaving: (entryId: string) => boolean = () => false,
): FoldView {
  const behind = new Map<string, number>()
  for (const fold of folds) {
    if (isOpen(fold.key)) continue
    for (const id of fold.hidden) behind.set(id, (behind.get(id) ?? 0) + 1)
  }
  const covered = new Map(behind)
  const lines = new Map<string, Extract<FlatTimelineRow, { kind: 'fold' }>[]>()
  for (const { key, label, anchor, hidden } of folds) {
    const open = isOpen(key)
    // Another closed fold hides all of it: the line would open nothing.
    const others = open ? 0 : 1
    if ([...hidden].every((id) => (covered.get(id) ?? 0) > others)) {
      // Of two that hide the same, one keeps its line.
      if (!open) {
        for (const id of hidden) covered.set(id, (covered.get(id) ?? 0) - 1)
      }
      continue
    }
    const line = { kind: 'fold' as const, key, label, open, staggerIndex: 0 }
    const there = lines.get(anchor)
    if (there) there.push(line)
    else lines.set(anchor, [line])
  }
  return {
    lines,
    closed: new Set(behind.keys()),
    gone: new Set([...behind.keys()].filter((id) => !isLeaving(id))),
  }
}

/**
 * The rows with each fold's line in its place, and without what a closed one
 * hides. A batch that keeps some of its calls in sight stays, and names them.
 * Rows that leave are still there, marked as going.
 */
export function foldRows(
  rows: readonly FlatTimelineRow[],
  { lines, closed, gone }: FoldView,
): FlatTimelineRow[] {
  const output: FlatTimelineRow[] = []
  for (const row of rows) {
    const above = lines.get(row.key)
    if (above) output.push(...above)
    if (row.kind === 'fold') continue
    if (row.kind !== 'activity-group') {
      if (!closed.has(row.message.id)) output.push(row)
      else if (!gone.has(row.message.id)) {
        output.push({ ...row, leaving: true })
      }
      continue
    }
    const { items } = row.row
    const hidden = items.filter((item) => closed.has(item.message.id))
    if (hidden.length === 0) output.push(row)
    else if (hidden.length < items.length) {
      const kept = new Set(items.map((item) => item.message.id))
      for (const item of hidden) kept.delete(item.message.id)
      output.push({ ...row, kept })
    } else if (!items.some((item) => gone.has(item.message.id))) {
      output.push({ ...row, leaving: true })
    }
  }
  return output
}
