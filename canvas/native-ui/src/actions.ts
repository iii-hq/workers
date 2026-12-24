/** What a person does to a canvas. Each says how it went; the worker's event brings the change to every view. */

import { type HostFile, iii, type JsonObject, type NodeRef } from '@iii-dev/native-ui'
import { type Choice, type Handed, readHanded } from './model/agents'
import {
  type Agent,
  type Canvas,
  type Drawing,
  type Exported,
  type Head,
  type Listing,
  type Note,
  type OpenRound,
  type Round,
  readDrawing,
  readExport,
  readNote,
  readRound,
  readRoundView,
  readSent,
  type Sent,
} from './model/api'
import { count, isGone, isLost, screens, tooMany, why } from './model/words'
import { aloud, FN, listing, onTop, read, toast } from './store'

interface Patience {
  timeoutMs?: number
  /** What the page says once it takes long. */
  slow?: string
}

/** Calls a write, and says nothing of how it went. */
async function attempt(
  fn: string,
  payload: JsonObject,
  { timeoutMs = 30_000, slow = 'The engine is slow to answer. Still waiting.' }: Patience = {},
): Promise<{ answer: JsonObject; failed?: undefined } | { answer: null; failed: unknown }> {
  if (!iii.env.online) return { answer: null, failed: { code: 'not_connected' } }
  try {
    return { answer: (await aloud(slow, iii.call<JsonObject>(fn, payload, { timeoutMs }))) ?? {} }
  } catch (failed) {
    return { answer: null, failed }
  }
}

/** What was asked and isn't known to be done, each with the key it was asked with. */
const asked = new Map<string, string>()

/**
 * A write that must not happen twice: the same thing asked again, after an answer that was lost, goes with the same
 * key, and the worker does it once. `of` tells it from the same call made for something else.
 */
async function once(fn: string, payload: JsonObject, of: string, patience?: Patience) {
  const what = JSON.stringify([fn, payload, of])
  const key = asked.get(what) ?? newKey()
  asked.set(what, key)
  const went = await attempt(fn, { ...payload, request_id: key }, patience)
  if (went.answer) asked.delete(what)
  return { ...went, found: () => asked.delete(what) }
}
/**
 * From a whole number: of a fraction the VM writes now and then a `:` for its last digit, and the worker takes no such
 * key. That comes by chance alone, about once in thousands: no test can be sure to fail without this.
 */
const letters = () => Math.floor(Math.random() * 36 ** 8).toString(36)
const newKey = (): string => `${Date.now().toString(36)}-${letters()}${letters()}`.slice(0, 64)

const cant = (what: string, e: unknown): null => {
  toast(`Couldn’t ${what}. ${why(e)}`, 'error')
  return null
}

/** Calls a write; a failure is a toast that begins with `what`. */
async function act(what: string, fn: string, payload: JsonObject, patience?: Patience): Promise<JsonObject | null> {
  const { answer, failed } = await attempt(fn, payload, patience)
  return answer ?? cant(what, failed)
}

/**
 * What became of a write whose answer was lost: `find` looks for it in the canvas as it is now. Only when it isn't
 * there is it said that it failed.
 */
async function orFound<T>(
  what: string,
  id: string,
  failed: unknown,
  find: (now: Drawing) => T | null | undefined | Promise<T | null | undefined>,
  /** Of a write with a key: what to do once it is found. Without one, asking again could do it twice. */
  found?: () => void,
): Promise<T | null> {
  if (!isLost(failed)) return cant(what, failed)
  const now = await read(FN.get, { canvas_id: id }).then(readDrawing, () => null)
  const made = now && (await find(now))
  if (made) {
    found?.()
    return made
  }
  if (now || found) return cant(what, failed)
  toast(`No answer came: look here again before you ${what} once more`, 'error')
  return null
}

// ── The library ─────────────────────────────────────────────────────────────

/** Opens a canvas's page. */
export const open = (id: string, more: JsonObject = {}): void => {
  void iii.nav.push('canvas', { id, ...more })
}

/** Plays a screen of a canvas that isn't open. */
export const play = (id: string, board: string): void => {
  void iii.nav.push('play', { id, board })
}

/** Runs what opens the Chat; when it stays closed and the person is still there, it says what to do. */
async function chat(opens: () => Promise<boolean>, instead: string): Promise<void> {
  const from = onTop()
  const opened = await opens().catch(() => false)
  if (!opened && onTop() === from) toast(`The chat didn’t open. ${instead}`, 'error')
}

/** Asks an agent for one, in words the person finishes. */
export const ask = (): Promise<void> =>
  chat(
    () => iii.chat.start('Draw this on a canvas, so that I can see every screen and write notes on them: '),
    'Open the Chat yourself, and ask an agent there for a canvas',
  )

/** Asks an agent to repair the canvases that can't be read: it is told where they are, and why. */
export const askRepair = (broken: Listing['unreadable']): Promise<void> => {
  const one = broken.length === 1
  const each = broken.slice(0, 20).map(({ folder, why }) => `- ${folder}${why ? `: ${why}` : ''}`)
  const rest = broken.length - each.length
  return chat(
    () =>
      iii.chat.start(
        [
          `${one ? 'This canvas' : 'These canvases'} can’t be read. Repair ${one ? 'it' : 'them'}, and lose nothing of what is there:`,
          ...each,
          ...(rest > 0 ? [`- and ${rest} more: the list of this engine’s canvases has them all`] : []),
        ].join('\n'),
      ),
    'Open the Chat yourself, and ask an agent there to repair it',
  )
}

/** Opens the conversation of who draws a canvas. */
export const openChat = (session: string): Promise<void> =>
  chat(() => iii.chat.open(session), 'Look for it in the Chat, or hand the canvas to another one')

export async function rename(head: Head): Promise<void> {
  const title = await iii.ui.prompt({ title: 'Rename', initial: head.title, confirm: 'Rename' })
  if (!title?.trim() || title.trim() === head.title) return
  await act('rename it', FN.update, { canvas_id: head.id, title: title.trim() })
}

async function move(head: Head): Promise<void> {
  const project = await iii.ui.prompt({
    title: 'Which project is it from?',
    initial: head.project ?? '',
    placeholder: listing()?.projects[0]?.name ?? 'acme/shop',
    confirm: 'Save',
  })
  if (project === null || project.trim() === (head.project ?? '')) return
  await act('move it', FN.update, { canvas_id: head.id, project: project.trim() })
}

async function retag(head: Head, initial = head.tags.join(', ')): Promise<void> {
  const said = await iii.ui.prompt({
    title: 'Tags, with a comma between them',
    initial,
    placeholder: 'checkout, web',
    confirm: 'Save',
  })
  if (said === null) return
  const tags = said
    .split(',')
    .map((tag) => tag.trim())
    .filter(Boolean)
  if (new Set(tags).size > 20 || tags.some((tag) => tag.length > 40)) {
    toast('A canvas has 20 tags at the most, with 40 letters each. Make them fewer, or shorter', 'error')
    return retag(head, said)
  }
  if (tags.join() !== head.tags.join()) await act('save the tags', FN.update, { canvas_id: head.id, tags })
}

/** Out of the library, or back in it; nothing of it is deleted. */
export async function putAway(head: Head, away: boolean): Promise<void> {
  const what = away ? 'put it away' : 'bring it back'
  if (!(await act(what, FN.update, { canvas_id: head.id, archived: away }))) return
  const said = away ? `${head.title} is put away` : `${head.title} is in the library again`
  if (!(await iii.ui.toast(said, { kind: 'success', action: 'Undo' }))) return
  await act('undo it', FN.update, { canvas_id: head.id, archived: !away })
}

/** Resolves true when it is gone. */
async function remove(head: Head, boards: number): Promise<boolean> {
  const sure = await iii.ui.confirm({
    title: `Delete ${head.title}?`,
    message: `Its ${boards ? `${screens(boards)}, its ` : ''}notes and all its rounds go with it, for good. To only take it out of the library, put it away.`,
    confirm: 'Delete',
    destructive: true,
  })
  if (!sure || !(await act('delete it', FN.remove, { canvas_id: head.id }))) return false
  toast(`Deleted ${head.title}`)
  return true
}

/** Every screen as one file each, in an archive the person keeps. */
async function saveAll(head: Head): Promise<void> {
  const make = async () => {
    toast('Putting the screens together', 'info')
    const answer = await act(
      'save the screens',
      FN.export,
      { canvas_id: head.id, as: 'zip' },
      { timeoutMs: 120_000, slow: 'Putting the screens together. Many of them can take two minutes.' },
    )
    return readExport(answer)[0]
  }
  await leaves(`${head.id} zip ${head.updatedAt}`, 'save the screens', 'Save it', make, async (zip) => {
    const { path } = await iii.saveFile({ file: zip.file, filename: zip.name })
    toast(path ? `Saved ${zip.name}` : 'Saved')
  })
}

/** What can be done with a whole canvas. `watch`: it can be seen drawn again. `gone` runs once it is deleted. */
export async function canvasMenu(
  head: Head,
  boards: number,
  anchor: NodeRef | null,
  { inside = false, watch, gone = () => {} }: { inside?: boolean; watch?: () => void; gone?: () => void } = {},
): Promise<void> {
  const items: [label: string, icon: string, act: () => unknown, destructive?: boolean][] = [
    ...(inside
      ? []
      : ([['Open', 'arrow-right', () => open(head.id)]] as const).map(
          (i) => [...i] as [string, string, () => unknown],
        )),
    ...(watch ? [['Watch it again', 'rotate-ccw', watch] as [string, string, () => unknown]] : []),
    ['Rename', 'pencil', () => rename(head)],
    ['Move to a project', 'folder', () => move(head)],
    ['Tags', 'tag', () => retag(head)],
    ...(boards ? [['Save all the screens', 'download', () => saveAll(head)] as [string, string, () => unknown]] : []),
    head.archived
      ? ['Back to the library', 'undo-2', () => putAway(head, false)]
      : ['Put away', 'archive', () => putAway(head, true)],
    ['Delete', 'trash-2', async () => (await remove(head, boards)) && gone(), true],
  ]
  const choice = await iii.ui.actionMenu(anchor, {
    title: head.title,
    subtitle: [head.project, boards ? screens(boards) : 'No screens yet'].filter(Boolean).join(' · '),
    actions: items.map(([label, icon, , destructive]) => ({ label, icon, destructive })),
  })
  await items[choice]?.[2]()
}

/** The person saw everything up to `round`. Said without a word, and again the next time when it fails. */
export function seen(id: string, round: number): void {
  void iii.call(FN.update, { canvas_id: id, seen_round: round }).catch(() => undefined)
}

// ── A screen that goes out ──────────────────────────────────────────────────

/** Files that took too long to make: one goes out only within a minute of a touch. They wait for the next one. */
const late = new Map<string, Exported>()

/** Makes a file, unless it waits already, and lets it out: `go` are the words to press for one that waits. Nothing is said when the person changed their mind. */
async function leaves(
  key: string,
  what: string,
  go: string,
  make: () => Promise<Exported | undefined>,
  out: (made: Exported) => Promise<unknown>,
): Promise<void> {
  const waited = late.get(key)
  const made = waited ?? (await make())
  late.delete(key)
  if (!made) return
  try {
    await out(made)
  } catch (e) {
    const code = (e as { code?: unknown }).code
    if (code === 'cancelled') return
    if (code === 'forbidden' && waited) return toast(`Couldn’t ${what}. This device didn’t allow it`, 'error')
    if (code !== 'forbidden') return void cant(what, e)
    late.set(key, made)
    if (await iii.ui.toast(`${made.name} is ready`, { action: go })) await leaves(key, what, go, make, out)
  }
}

/** A screen that can leave: `version` is what it looks like now. */
interface Leaving {
  id: string
  name: string
  version: string | null
}

/** A screen's file in one of the ways it can leave. */
const exported = (what: string, id: string, board: Leaving, as: 'png' | 'html') => async () =>
  readExport(
    await act(
      what,
      FN.export,
      { canvas_id: id, as, boards: [board.id] },
      { timeoutMs: 60_000, slow: `Making a file of ${board.name}. A large screen takes up to a minute.` },
    ),
  )[0]
const keyFor = (id: string, board: Leaving, as: 'png' | 'html') => `${id} ${board.id} ${as} ${board.version}`

/** To the clipboard: a picture, to paste where pictures go, or the page's HTML. */
export function copy(id: string, board: Leaving, as: 'png' | 'html'): Promise<void> {
  const what = `copy ${board.name}`
  return leaves(keyFor(id, board, as), what, 'Copy it', exported(what, id, board, as), async (made) => {
    await iii.clipboard.writeFile(made.file, as === 'png' ? 'image' : 'text')
    toast(`Copied ${board.name} as ${as.toUpperCase()}`)
  })
}

/** The answer comes when the system asks where to, not when somebody chose: nothing is said of it. */
export function share(id: string, board: Leaving): Promise<void> {
  const what = `share ${board.name}`
  return leaves(keyFor(id, board, 'png'), what, 'Share it', exported(what, id, board, 'png'), (made) => {
    const item: { file: HostFile; filename: string } = { file: made.file, filename: made.name }
    return iii.share(item)
  })
}

// ── Notes ───────────────────────────────────────────────────────────────────

/** Where a note points: a place of a screen, a whole screen, or the whole canvas. */
export interface Spot {
  board: string | null
  x: number | null
  y: number | null
}

const at = (spot: Spot): JsonObject =>
  spot.board === null
    ? {}
    : { board: spot.board, ...(spot.x === null || spot.y === null ? {} : { x: spot.x, y: spot.y }) }

const MOST_NOTES = 500

/** `known`: the notes that were there before, so that this one is told from them. */
export async function addNote(
  id: string,
  spot: Spot,
  words: string,
  replyTo?: string,
  known: readonly Note[] = [],
): Promise<Note | null> {
  const payload = { canvas_id: id, words, ...at(spot), ...(replyTo ? { reply_to: replyTo } : {}) }
  const { answer, failed: why, found } = await once(FN.noteAdd, payload, '')
  if (!answer) {
    const failed = known.length < MOST_NOTES ? why : tooMany(why, 'too_many_drafts')
    const isNew = (n: Note) => n.words === words && !known.some((old) => old.id === n.id)
    return orFound('keep the note', id, failed, (now) => now.drafts.find(isNew), found)
  }
  const note = answer.note
  return note && typeof note === 'object' && !Array.isArray(note) ? readNote(note) : null
}

/** `gone`: it was sent or taken off meanwhile, and nothing was changed. */
export async function editNote(id: string, note: string, words: string): Promise<'changed' | 'gone' | null> {
  const { answer, failed } = await attempt(FN.noteEdit, { canvas_id: id, note, words })
  if (answer) return 'changed'
  if (isGone(failed)) return 'gone'
  return orFound('change the note', id, failed, ({ drafts }) => {
    const now = drafts.find((n) => n.id === note)
    return !now ? 'gone' : now.words === words ? 'changed' : null
  })
}

/** True when it is off. */
export async function takeOff(id: string, note: Note): Promise<boolean> {
  const what = 'take the note off'
  const { answer, failed } = await attempt(FN.noteRemove, { canvas_id: id, note: note.id })
  if (answer) return true
  if (isGone(failed)) {
    toast(`Couldn’t ${what}. It was sent or taken off already`, 'error')
    return false
  }
  const isOff = (now: Drawing) => ![now, now.waiting, now.drawing].some((some) => notesOf(some).some(is(note)))
  return !!(await orFound(what, id, failed, isOff))
}
/** True when the person wants it back. */
export const putBack = (): Promise<boolean> => iii.ui.toast('Took the note off', { action: 'Undo' })

const is = (note: Note) => (other: Note) => other.id === note.id
const notesOf = (some: Drawing | OpenRound | null): readonly Note[] =>
  !some ? [] : 'drafts' in some ? some.drafts : some.notes

/** What goes out: these notes, or all of a canvas that isn't open, whose notes nobody read here. */
export type Batch = { notes: readonly Note[] } | { of: Canvas }

/** All the notes go together, as one round. */
export async function send(id: string, agent: string, batch: Batch): Promise<Sent | null> {
  const slow = 'Sending your notes. The engine is slow to answer.'
  // Tells these notes from the ones of another time.
  const key = 'notes' in batch ? batch.notes.map((n) => n.id).join(' ') : String(batch.of.updatedAt)
  const { answer, failed, found } = await once(FN.send, { canvas_id: id }, key, { slow })
  const find = (now: Drawing) => sentWith(batch, id, now)
  const sent = answer
    ? readSent(answer)
    : await orFound('send the notes', id, tooMany(failed, 'too_many_sent'), find, found)
  if (!sent) return null
  if (sent.nothingNew) toast(`${sent.count === 1 ? 'Your note was' : 'Your notes were'} sent a moment ago`, 'info')
  else if (!sent.reaches) toast('Sent, but no chat hears them. Hand the canvas to another chat', 'info')
  else if (sent.next) toast(`${count(sent.count, 'note')} sent. ${agent} reads them when this round is done`)
  return sent
}

/**
 * The round that has them. Notes that wait now say nothing of it: they may be of another device, written after. The
 * answer may be so late that the round is done.
 */
async function sentWith(batch: Batch, id: string, now: Drawing): Promise<Sent | null> {
  const has = (round: number, notes: readonly Note[]) =>
    'notes' in batch
      ? batch.notes.some((note) => notes.some(is(note)))
      : !now.drafts.length || round > Math.max(batch.of.last?.round ?? 0, batch.of.open?.round ?? 0)
  const sent = ({ round }: Round, count: number, next = false): Sent => ({
    round,
    count,
    next,
    nothingNew: false,
    reaches: !!now.head.agent,
  })
  for (const open of [now.waiting, now.drawing])
    if (open && has(open.round.round, open.notes))
      return sent(open.round, open.notes.length, open === now.waiting && !!now.drawing)
  const last = now.rounds[0]
  if (last?.kind !== 'notes' || last.status === 'sent' || last.status === 'drawing') return null
  const done = await read(FN.round, { canvas_id: id, round: last.round }).then(readRoundView, () => null)
  return done && has(last.round, done.notes) ? sent(last, done.notes.length) : null
}

/** Tells the agent once more of a round nobody read. */
export async function tellAgain(id: string, round: number, agent: string): Promise<void> {
  const answer = await act('tell the agent again', FN.send, { canvas_id: id, round })
  if (!answer) return
  if (readSent(answer).reaches) toast(`Told ${agent} again`)
  else toast('No chat hears them. Hand the canvas to another chat', 'error')
}

// ── Rounds ──────────────────────────────────────────────────────────────────

/** Makes a new round of the screens of an earlier one, the whole canvas or only `boards`. `now` is the last round there was. Nothing is lost. */
export async function bringBack(
  id: string,
  round: number,
  now: number,
  boards?: readonly string[],
): Promise<Round | null> {
  const payload = { canvas_id: id, round, ...(boards ? { boards: [...boards] } : {}) }
  const { answer, failed } = await attempt(FN.bringBack, payload)
  if (answer) return readRound(answer.round)
  return orFound('bring it back', id, failed, ({ rounds }) =>
    rounds.find((made) => made.round > now && made.kind === 'brought'),
  )
}

/** Brings one back and says so, with a way to the round that was there: `said` ends the toast. */
export async function bringBackWithUndo(
  id: string,
  given: { round: number; now: number; boards?: readonly string[]; said: (made: Round) => string },
): Promise<void> {
  const made = await bringBack(id, given.round, given.now, given.boards)
  if (!made) return
  if (!(await iii.ui.toast(given.said(made), { kind: 'success', action: 'Undo' }))) return
  const back = await bringBack(id, given.now, made.round, given.boards)
  if (back) toast(`It is as it was, as round ${back.round}`)
}

// ── Who draws ───────────────────────────────────────────────────────────────

/** Gives the canvas to somebody else, who isn't `before`. A new chat takes a while to begin. */
export async function hand(id: string, to: Choice['to'], name: string, before: Agent | null): Promise<Handed | null> {
  const slow =
    'session_id' in to
      ? `Telling ${name} what the canvas is about. It can take a minute.`
      : `Starting a new chat with ${name}, and telling it of the canvas. It can take a minute.`
  const patience = { timeoutMs: 120_000, slow }
  const { answer, failed, found } = await once(
    FN.hand,
    { canvas_id: id, to: { ...to } },
    before?.session ?? '',
    patience,
  )
  if (answer) return readHanded(answer)
  if ((failed as { code?: unknown }).code === 'not_found') {
    toast(`${name} isn’t there any more. Choose another one`, 'error')
    return null
  }
  const handed = ({ head: { agent } }: Drawing) =>
    agent && agent.session !== before?.session ? { agent, reaches: null, stopped: null } : null
  return orFound('hand it over', id, failed, handed, found)
}
