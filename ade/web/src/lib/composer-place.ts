/**
 * A place in a chat's draft that text will go to later: dictation marks the
 * caret when it starts and has its words a while after. Until then the place
 * moves with every edit, and outlives the editor it was marked in: when the
 * chat leaves the screen it is an offset in the saved draft, and the chat's
 * next editor takes it over.
 *
 * Which chat it is for is decided when the place is marked, never when the
 * text comes.
 */

import {
  composerTarget,
  composerUsedLast,
  forgetComposer,
} from './composer-insert'
import { isInCode, type StoredSpot, writeInto } from './stored-draft-lines'

export interface PlaceAround {
  before: string
  after: string
  /** In a code block. */
  code: boolean
}

/** What goes along with spoken text. */
export interface Dictation {
  /** What the recogniser wrote, before a clean-up. */
  heard?: string
  /**
   * The text was taken and still has nowhere to go: it waited for a queued
   * message to leave the box, and the chat was deleted.
   */
  lost?(): void
  /** Told where the words stand, once they are in a box on screen. */
  placed?(words: PlacedWords): void
}

/** Words that were put into a draft, for as long as nobody changes them. */
export interface PlacedWords {
  /** The box they are in. */
  element(): Element | null
  /**
   * The wording that stands there: the one put in, or one it was swapped for;
   * after an undo the one before. Null once it was changed, sent or left.
   */
  text(): string | null
  /** Another wording in its place, as one undo step. False when `text` is null. */
  replace(text: string): boolean
  release(): void
}

/** The same, as an editor keeps it. */
export type EditorWords = Omit<PlacedWords, 'element' | 'replace'> & {
  replace(text: string): void
}

/**
 * A letter to stand at a place while a draft is written out or read. A private
 * one, and none that `text` has: pasted text can hold any.
 */
export function markFor(text: string): string {
  let code = 0xe001
  while (text.includes(String.fromCharCode(code))) code += 1
  return String.fromCharCode(code)
}

/** What `host.chat.holdPlace` answers. */
export interface ComposerPlace {
  readonly sessionId?: string
  around(): PlaceAround
  /** As one undo step, once. False when the chat is gone: nothing was written. */
  insert(text: string, dictation?: Dictation): boolean
  release(): void
}

/**
 * A place in the saved draft, as what is written on either side of it once
 * something stands there. An offset would not do: an empty code block has no
 * line for one, and beside styled words one offset is two places.
 */
export interface SavedPlace {
  /** The whole draft it is in. */
  text: string
  /** Around the start of the selection. */
  start: { before: string; after: string }
  /** Around its end; the same for a caret. */
  end: { before: string; after: string }
  /** The files behind it: the text has no letter for a chip. */
  behind: ReadonlySet<string>
}

/** A place in an editor on screen. */
export interface EditorPlace {
  /** False once its editor was replaced by another one. */
  alive(): boolean
  around(): PlaceAround
  /** What was put there is followed until it is released. */
  insert(text: string, dictation?: Dictation): EditorWords
  saved(): SavedPlace
  release(): void
}

/** An editor that can keep places. */
export interface PlaceKeeper {
  chatId?: string
  element(): Element | null
  /** At the caret or selection. Null while there is no editor. */
  hold(): EditorPlace | null
  /** At a place in the text it holds now; null for its end. */
  holdAt(place: SavedPlace | null): EditorPlace | null
  /** The draft in it, as it is saved. */
  text(): string | null
  /** The queued message in the editor; null for the person's own draft. */
  subject(): string | null
  focus(): void
}

/** The drafts of chats that are not on screen. */
export interface StoredDrafts {
  /** Null when there is no such chat any more. */
  text(chatId: string): string | null
  /** Where its files stand in that text, for those that have a place in it. */
  places(chatId: string): ReadonlyMap<string, number> | undefined
  write(
    chatId: string,
    text: string,
    places?: ReadonlyMap<string, number>,
  ): void
}

interface Held {
  chatId?: string
  keeper: PlaceKeeper | null
  here: EditorPlace | null
  /** Null for the end of the draft. */
  saved: SavedPlace | null
  /** What was in the editor: the place is in that, not in the next thing. */
  subject: string | null
  /** Text that came while a queued message was in its editor. */
  waiting: { text: string; dictation?: Dictation } | null
}

const keepers = new Map<string, PlaceKeeper>()
const held = new Set<Held>()
let drafts: StoredDrafts | null = null

export function connectStoredDrafts(next: StoredDrafts): () => void {
  drafts = next
  return () => {
    if (drafts === next) drafts = null
  }
}

/**
 * The same place in what the draft is now, where that still holds the whole
 * draft it was in, on lines of its own: text was put before or behind it. In
 * any other the place is not known, and guessing would write into somebody's
 * sentence.
 */
function placeIn(text: string, saved: SavedPlace | null): SavedPlace | null {
  if (!saved || saved.text === text) return saved
  const said = saved.text.trim()
  if (said !== '' && said === text.trim()) {
    // A file at its edge brings a space that the stored draft doesn't have.
    const [lead, tail] = text.split(said)
    const cut = saved.text.indexOf(said)
    const over = saved.text.length - cut - said.length
    const within = ({ before, after }: { before: string; after: string }) => {
      const whole = before + after
      const at = Math.min(Math.max(before.length, cut), whole.length - over)
      return {
        before: lead + whole.slice(cut, at),
        after: whole.slice(at, whole.length - over) + tail,
      }
    }
    return {
      text,
      start: within(saved.start),
      end: within(saved.end),
      behind: saved.behind,
    }
  }
  const at = saved.text === '' ? -1 : `\n${text}\n`.indexOf(`\n${saved.text}\n`)
  if (at < 0 || text.indexOf(saved.text, at + 1) >= 0) return null
  const lead = text.slice(0, at)
  const tail = text.slice(at + saved.text.length)
  const within = ({ before, after }: { before: string; after: string }) => ({
    before: lead + before,
    after: after + tail,
  })
  return {
    text,
    start: within(saved.start),
    end: within(saved.end),
    behind: saved.behind,
  }
}

function takeOver(place: Held, keeper: PlaceKeeper): boolean {
  const text = keeper.text()
  if (text === null || place.chatId !== keeper.chatId) return false
  place.here = keeper.holdAt(placeIn(text, place.saved))
  if (!place.here) return false
  place.keeper = keeper
  place.saved = null
  return true
}

/** An editor is on screen; returns its removal. */
export function registerPlaceKeeper(
  composerId: string,
  keeper: PlaceKeeper,
): () => void {
  keepers.set(composerId, keeper)
  for (const place of held) {
    if (!place.here && keeper.chatId !== undefined) takeOver(place, keeper)
  }
  return () => {
    if (keepers.get(composerId) === keeper) {
      keepers.delete(composerId)
      forgetComposer(composerId)
    }
    for (const place of [...held]) {
      if (place.keeper !== keeper) continue
      // A queued message in the editor is not the draft: that one is stored.
      const own = place.subject === null && keeper.subject() === null
      place.saved = own ? (place.here?.saved() ?? null) : null
      place.subject = null
      place.here?.release()
      place.here = null
      place.keeper = null
      // Another box of the chat can be there, or be about to come.
      if (place.waiting) setTimeout(() => deliver(place))
    }
  }
}

/** The editor holds the person's own draft again: write what waited for it. */
export function flushPlaces(composerId: string): void {
  const keeper = keepers.get(composerId)
  if (!keeper || keeper.subject() !== null) return
  for (const place of [...held]) {
    if (place.keeper === keeper && place.waiting) putWaiting(place)
  }
}

/**
 * Words that waited were fitted to an empty draft. By now others that waited
 * can stand there, or a message that was put back.
 */
const gapBetween = (before: string, text: string) =>
  /\S$/.test(before) && /^\S/.test(text) ? ' ' : ''

/** Words that waited, into the editor that has their draft now. */
function putWaiting(place: Held): void {
  if (!place.waiting || !place.here) return
  const { text, dictation } = place.waiting
  held.delete(place)
  const gap = gapBetween(place.here.around().before, text)
  if (!putInEditor(place, text, dictation, gap)) dictation?.lost?.()
  place.here.release()
}

const EDITOR_COMES_MS = 100
const EDITOR_COMES_TRIES = 50

/**
 * Words that waited in a box that is gone. A box that shows the chat takes
 * them: written into the stored draft, its next letter would save over them.
 */
function deliver(place: Held, tries = EDITOR_COMES_TRIES): void {
  if (!place.waiting || !held.has(place)) return
  const boxes = boxesOf(place)
  const free = boxes.filter((each) => each.subject() === null)
  if (place.here || [...free, ...boxes].some((each) => takeOver(place, each))) {
    if (place.keeper?.subject() === null) putWaiting(place)
    return
  }
  if (boxes.length > 0 && tries > 0) {
    setTimeout(() => deliver(place, tries - 1), EDITOR_COMES_MS)
    return
  }
  held.delete(place)
  const { text } = place.waiting
  const gap = gapBetween(storedPlace(place)?.before ?? '', text)
  if (boxes.length > 0 || !writeStored(place, gap + text)) {
    place.waiting.dictation?.lost?.()
  }
}

/** The editors on screen that show the place's chat. */
const boxesOf = (place: Held): PlaceKeeper[] =>
  [...keepers.values()].filter(
    ({ chatId }) => chatId !== undefined && chatId === place.chatId,
  )

/** Put it into the editor. One that refuses must not take the words with it. */
function putInEditor(
  place: Held,
  text: string,
  dictation?: Dictation,
  gap = '',
): boolean {
  const { here, keeper } = place
  if (!here || !keeper) return false
  try {
    const words = behindGap(here.insert(gap + text, dictation), gap)
    if (dictation?.placed) dictation.placed(placedIn(keeper, here, words))
    else words.release()
    return true
  } catch (error) {
    console.error('the text did not go into the draft', error)
    return false
  }
}

/** The words without the gap in front of them, which stays when they change. */
const behindGap = (words: EditorWords, gap: string): EditorWords =>
  gap === ''
    ? words
    : {
        text: () => words.text()?.slice(gap.length) ?? null,
        replace: (next) => words.replace(gap + next),
        release: () => words.release(),
      }

function placedIn(
  keeper: PlaceKeeper,
  here: EditorPlace,
  words: EditorWords,
): PlacedWords {
  // A queued message taken into the box is another text.
  const subject = keeper.subject()
  const text = () =>
    here.alive() &&
    keeper.element()?.isConnected &&
    keeper.subject() === subject
      ? words.text()
      : null
  return {
    element: () => keeper.element(),
    text,
    replace(next) {
      if (text() === null) return false
      try {
        words.replace(next)
      } catch (error) {
        console.error('the other wording did not go into the draft', error)
        return false
      }
      if (!typesOutside(keeper.element())) keeper.focus()
      return true
    },
    release: () => words.release(),
  }
}

/** What is on either side of the place in the stored draft; null without one. */
function storedPlace(place: Held): StoredSpot | null {
  const text =
    place.chatId === undefined ? null : (drafts?.text(place.chatId) ?? null)
  if (text === null) return null
  const at = placeIn(text, place.saved)
  return at
    ? { text, before: at.start.before, after: at.end.after, found: true }
    : { text, before: text, after: '', found: false }
}

function writeStored(place: Held, words: string): boolean {
  const at = storedPlace(place)
  if (!at || place.chatId === undefined || !drafts) return false
  const files = drafts.places(place.chatId)
  const next = writeInto(at, words, files, place.saved?.behind)
  drafts.write(place.chatId, next.text, next.files)
  return true
}

/** The composer drawn with `near`, not another chat's beside it. */
function keeperBeside(near: Element): string | null {
  for (let at: Element | null = near; at; at = at.parentElement) {
    const within = [...keepers].filter(([, keeper]) => {
      const element = keeper.element()
      return element && at?.contains(element)
    })
    // With several in it, it is drawn with none of them.
    if (within.length > 0) return within.length === 1 ? within[0][0] : null
  }
  return null
}

function focused(): Element | null {
  let active = document.activeElement
  while (active?.shadowRoot?.activeElement)
    active = active.shadowRoot.activeElement
  return active
}

function keeperInFocus(): string | null {
  const active = focused()
  for (const [id, keeper] of keepers) {
    if (active && keeper.element()?.contains(active)) return id
  }
  return null
}

/** The person is in a text field that is not `box`, and stays there. */
export function typesOutside(box: Element | null): boolean {
  const field = focused()?.closest(
    'input, textarea, select, [contenteditable="true"], [role="textbox"]',
  )
  return field != null && !box?.contains(field)
}

/**
 * Mark the caret (or selection) of the composer `near` belongs to, else of
 * the one the person is in, else of the one used last. Null when none can.
 */
export function holdComposerPlace(near?: Element | null): ComposerPlace | null {
  const id =
    (near ? keeperBeside(near) : null) ??
    keeperInFocus() ??
    composerUsedLast(keepers.keys()) ??
    composerTarget()
  const keeper = id === null ? undefined : keepers.get(id)
  const here = keeper?.hold()
  if (!id || !keeper || !here) return null
  const place: Held = {
    chatId: keeper.chatId,
    keeper,
    here,
    saved: null,
    subject: keeper.subject(),
    waiting: null,
  }
  held.add(place)

  const release = () => {
    if (!held.delete(place)) return
    place.here?.release()
  }
  /** The chat's editor, if it is on screen and can be written to. */
  const onScreen = (): 'yes' | 'no' | 'not yet' => {
    if (place.here?.alive()) return 'yes'
    if (place.here) {
      place.saved = place.here.saved()
      place.here.release()
      place.here = null
    }
    const again = boxesOf(place)
    if (again.length === 0) return 'no'
    return again.some((each) => takeOver(place, each)) ? 'yes' : 'not yet'
  }

  /** Another thing is in the editor than the place was marked in. */
  const covered = (): boolean => {
    const now = place.keeper?.subject() ?? null
    // The queued message it was in is gone, so the draft gets the words.
    if (place.subject !== now) place.subject = null
    return place.subject !== now
  }

  return {
    ...(place.chatId === undefined ? {} : { sessionId: place.chatId }),
    around() {
      if (onScreen() === 'yes') {
        // Below a queued message there is an empty draft: it opens from no other.
        return covered() || !place.here
          ? { before: '', after: '', code: false }
          : place.here.around()
      }
      const { before = '', after = '' } = storedPlace(place) ?? {}
      return { before, after, code: isInCode(before) }
    },
    insert(text, dictation) {
      if (!held.has(place) || place.waiting) return false
      const there = onScreen()
      if (there === 'yes') {
        if (covered()) {
          place.waiting = { text, ...(dictation ? { dictation } : {}) }
          return true
        }
        const done = putInEditor(place, text, dictation)
        // Who writes in another field by now goes on writing there.
        const { keeper: box } = place
        if (done && box && !typesOutside(box.element())) box.focus()
        release()
        return done
      }
      const written = there === 'no' && writeStored(place, text)
      release()
      return written
    },
    // Text that waits for its editor is delivered, not given up.
    release: () => {
      if (!place.waiting) release()
    },
  }
}
