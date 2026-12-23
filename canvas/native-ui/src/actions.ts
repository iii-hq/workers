/** What a person does to a canvas. Each says how it went; the worker's event brings the change to every view. */

import { type HostFile, iii, type JsonObject, type NodeRef } from '@iii-dev/native-ui'
import { type Choice, type Handed, readHanded } from './model/agents'
import { type Head, type Note, type Round, readExport, readNote, readRound, readSent, type Sent } from './model/api'
import { count, screens, why } from './model/words'
import { FN, listing, toast } from './store'

/** Calls a write; a failure is a toast that begins with `what`. */
async function act(what: string, fn: string, payload: JsonObject, timeoutMs = 30_000): Promise<JsonObject | null> {
  if (!iii.env.online) {
    toast('The engine is not connected', 'error')
    return null
  }
  try {
    return (await iii.call<JsonObject>(fn, payload, { timeoutMs })) ?? {}
  } catch (e) {
    toast(`Couldn’t ${what}: ${why(e)}`, 'error')
    return null
  }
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

/** Asks an agent for one, in words the person finishes. */
export const ask = (): Promise<boolean> =>
  iii.chat.start('Draw this on a canvas, so that I can see every screen and write notes on them: ')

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

async function retag(head: Head): Promise<void> {
  const said = await iii.ui.prompt({
    title: 'Tags, with a comma between them',
    initial: head.tags.join(', '),
    placeholder: 'checkout, web',
    confirm: 'Save',
  })
  if (said === null) return
  const tags = said
    .split(',')
    .map((tag) => tag.trim())
    .filter(Boolean)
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
  toast('Putting the screens together', 'info')
  const [zip] = readExport(await act('save the screens', FN.export, { canvas_id: head.id, as: 'zip' }, 120_000))
  if (!zip) return
  try {
    const { path } = await iii.saveFile({ file: zip.file, filename: zip.name })
    toast(path ? `Saved ${zip.name}` : 'Saved')
  } catch (e) {
    if ((e as { code?: unknown }).code !== 'cancelled') toast(`Couldn’t save it: ${why(e)}`, 'error')
  }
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

/** A screen's file in one of the ways it can leave. */
async function exported(what: string, id: string, board: string, as: 'png' | 'html') {
  const [made] = readExport(await act(what, FN.export, { canvas_id: id, as, boards: [board] }, 60_000))
  return made ?? null
}

/** To the clipboard: a picture, to paste where pictures go, or the page's HTML. */
export async function copy(id: string, board: { id: string; title: string }, as: 'png' | 'html'): Promise<void> {
  const made = await exported(`copy ${board.title}`, id, board.id, as)
  if (!made) return
  try {
    await iii.clipboard.writeFile(made.file, as === 'png' ? 'image' : 'text')
    toast(`Copied ${board.title} as ${as.toUpperCase()}`)
  } catch (e) {
    toast(`Couldn’t copy ${board.title}: ${why(e)}`, 'error')
  }
}

export async function share(id: string, board: { id: string; title: string }): Promise<void> {
  const made = await exported(`share ${board.title}`, id, board.id, 'png')
  if (!made) return
  const item: { file: HostFile; filename: string } = { file: made.file, filename: made.name }
  await iii.share(item).catch((e) => {
    if ((e as { code?: unknown }).code !== 'cancelled') toast(`Couldn’t share it: ${why(e)}`, 'error')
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

export async function addNote(id: string, spot: Spot, words: string, replyTo?: string): Promise<Note | null> {
  const payload = { canvas_id: id, words, ...at(spot), ...(replyTo ? { reply_to: replyTo } : {}) }
  const answer = await act('keep the note', FN.noteAdd, payload)
  const note = answer?.note
  return note && typeof note === 'object' && !Array.isArray(note) ? readNote(note) : null
}

/** True when it was changed. */
export const editNote = async (id: string, note: string, words: string): Promise<boolean> =>
  !!(await act('change the note', FN.noteEdit, { canvas_id: id, note, words }))

/** Takes a note off, with a way back for as long as the toast stays. */
export async function removeNote(id: string, note: Note): Promise<void> {
  if (!(await act('take the note off', FN.noteRemove, { canvas_id: id, note: note.id }))) return
  if (!(await iii.ui.toast('Took the note off', { action: 'Undo' }))) return
  await addNote(id, note, note.words, note.replyTo ?? undefined)
}

/** All the notes go together, as one round. */
export async function send(id: string, agent: string): Promise<Sent | null> {
  const answer = await act('send the notes', FN.send, { canvas_id: id })
  const sent = answer && readSent(answer)
  if (!sent) return null
  if (!sent.reaches) toast(`Sent, but nobody hears them yet${sent.whyNot ? `: ${sent.whyNot}` : ''}`, 'info')
  else if (sent.next) toast(`${count(sent.count, 'note')} sent. ${agent} reads them when this round is done`)
  return sent
}

/** Tells the agent once more of a round nobody read. */
export async function tellAgain(id: string, round: number, agent: string): Promise<void> {
  const answer = await act('tell the agent again', FN.send, { canvas_id: id, round })
  if (!answer) return
  const sent = readSent(answer)
  if (sent.reaches) toast(`Told ${agent} again`)
  else toast(sent.whyNot ? `Nobody hears them: ${sent.whyNot}` : 'Nobody hears them', 'error')
}

// ── Rounds ──────────────────────────────────────────────────────────────────

/** Makes a new round of the screens of an earlier one, the whole canvas or only `boards`. Nothing is lost. */
export async function bringBack(id: string, round: number, boards?: readonly string[]): Promise<Round | null> {
  const payload = { canvas_id: id, round, ...(boards ? { boards: [...boards] } : {}) }
  const answer = await act('bring it back', FN.bringBack, payload)
  return answer && readRound(answer.round)
}

/** Brings one back and says so, with a way to the round that was there: `said` ends the toast. */
export async function bringBackWithUndo(
  id: string,
  given: { round: number; now: number; boards?: readonly string[]; said: (made: Round) => string },
): Promise<void> {
  const made = await bringBack(id, given.round, given.boards)
  if (!made) return
  if (!(await iii.ui.toast(given.said(made), { kind: 'success', action: 'Undo' }))) return
  const back = await bringBack(id, given.now, given.boards)
  if (back) toast(`It is as it was, as round ${back.round}`)
}

// ── Who draws ───────────────────────────────────────────────────────────────

/** Gives the canvas to somebody else. A new chat takes a while to begin. */
export async function hand(id: string, to: Choice['to']): Promise<Handed | null> {
  const answer = await act('hand it over', FN.hand, { canvas_id: id, to: { ...to } }, 120_000)
  return answer && readHanded(answer)
}
