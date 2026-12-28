import { Extension } from '@tiptap/core'
import { isHistoryTransaction, undoDepth } from '@tiptap/pm/history'
import type { Node as ProseMirrorNode, Schema } from '@tiptap/pm/model'
import {
  type EditorState,
  Plugin,
  PluginKey,
  type Transaction,
} from '@tiptap/pm/state'
import { Step, StepMap, StepResult } from '@tiptap/pm/transform'
import { Decoration, DecorationSet, type EditorView } from '@tiptap/pm/view'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { COMPOSER_TOKEN_NODE } from '@/lib/composer-editor/tokens'
import { isPasteTransaction } from '@/lib/composer-editor/undo-grouping'
import { type TextRange, WORD } from '@/lib/phrase-words'
import { sentencesOf } from '@/lib/skill-meaning'
import {
  onSkillPhrases,
  refreshSkillPhrases,
  type SkillPhrases,
  skillPhrases,
  withoutSkills,
} from '@/lib/skill-phrase-source'
import {
  type Dictated,
  findPhrases,
  type Heard,
  heardAs,
  type PhraseIndex,
  type PhraseMatch,
} from '@/lib/skill-phrases'
import { SKILL_PREFIX } from '@/lib/slash-commands'
import {
  type Change,
  dictate,
  dictatedIn,
  followSpoken,
  moveRanges,
  type Spoken,
  touchedBy,
} from './spoken-words'

/**
 * Lights up the phrases of skills in what the person writes. Nothing in the
 * draft changes by it: the highlight is a decoration, and what goes along with
 * the message is read from here (`skillsOfDraft`).
 *
 * Only the person's own words count, typed or dictated. What was pasted or put
 * in by something else stays dark, also after they wrote around it, and so does
 * a draft nobody remembers how it came about.
 */

export interface LitPhrase {
  from: number
  to: number
  skills: string[]
  /** Those of them that go along with the message. */
  going: string[]
  /** Lit for what the sentence means, without a phrase. */
  meant?: Meant
}

/** A sentence that means a skill without a phrase of it. */
interface Meant extends TextRange {
  /** Several only in a message that went with them. */
  skills: readonly string[]
  /** As it was asked about. Once the person took the offer, it may change. */
  text: string
  taken: boolean
}

/** Words that are not the person's, or may not be. */
interface Foreign extends TextRange {
  /** They stood in a message that waited, and nobody knows whose they were.
   *  Their phrases count, but no judge is asked about them. */
  waited?: boolean
}

/** What is known about the draft beside its text. */
interface Kept {
  /** By place in `text`. */
  foreign: Foreign[]
  /** Dictated words, by place too. */
  spoken: Spoken[]
  meant: Meant[]
  /** Skills taken back in this message. */
  off: ReadonlySet<string>
  /** Skills the person took where a phrase offered them. */
  picked: ReadonlySet<string>
}

/** A message that waited, as it was opened, and the skills it went with. */
interface Sent {
  doc: ProseMirrorNode
  skills: readonly string[]
}

/** The draft as it was left at each depth of the undo history. */
type Trail = (Kept & { text: string })[]

interface PhraseState extends Kept {
  text: string
  depth: number
  trail: Trail
  /** The choices the draft was opened with. */
  opened: Pick<Kept, 'off' | 'picked'>
  /** Until the list of skills is there. */
  sentWith: Sent | null
  lit: LitPhrase[]
  decorations: DecorationSet
}

const Key = new PluginKey<PhraseState>('composer-skill-phrases')
/** Stands for a chip or token: no letter, and nothing to look for. */
const ATOM = '\uFFFC'
/** A draft that starts with `/` can be a command. A skill picked from the menu
 *  is a chip, and a chip before the `/` is no text. */
const COMMAND = /^[\s\uFFFC]*\//
const NOTHING: Kept = {
  foreign: [],
  spoken: [],
  meant: [],
  off: new Set(),
  picked: new Set(),
}

/* ── commands ────────────────────────────────────────────────────── */

/** What a chat lets light up. */
interface PhraseChat {
  /** Whether the words of a draft that starts with `/` go to the agent. In one
   *  whose words don't, nothing lights up: no skill could go along. */
  goesToAgent: (text: string) => boolean
  /** A skill that is off there is as good as not installed. */
  isOff: (skill: SkillEntry) => boolean
}

/** By editor, which each has a schema of its own: a draft that is opened starts
 *  the plugin anew, and knows nothing else then. */
const chats = new WeakMap<
  Schema,
  PhraseChat & {
    all?: SkillPhrases
    here?: SkillPhrases
    /** `isOff` can say something else by now. */
    isTold: boolean
  }
>()

export function tellAboutChat(view: EditorView, chat: PhraseChat): void {
  const { schema } = view.state
  chats.set(schema, { ...chats.get(schema), ...chat, isTold: true })
  tell(view, null)
}

/** The skills this chat can use, and their phrases. */
function phrasesHere({ type }: ProseMirrorNode): SkillPhrases {
  const all = skillPhrases()
  const chat = chats.get(type.schema)
  if (!chat) return all
  if (chat.all === all && chat.here && !chat.isTold) return chat.here
  const next = withoutSkills(all, chat.isOff)
  const had = chat.all === all ? chat.here : undefined
  // The same list stays the same object: the judge's answers are kept by it.
  const isSame =
    had?.skills.size === next.skills.size &&
    [...next.skills.keys()].every((id) => had.skills.has(id))
  const here = isSame ? had : next
  Object.assign(chat, { all, here, isTold: false })
  return here
}

/** The skills a chat can use, by id. */
export function skillsHere({ doc }: EditorState): SkillPhrases['skills'] {
  return phrasesHere(doc).skills
}

function goesToAgent(doc: ProseMirrorNode, text: string): boolean {
  if (!COMMAND.test(text)) return true
  const chat = chats.get(doc.type.schema)
  return chat?.goesToAgent(text.replaceAll(ATOM, ' ')) ?? false
}

/* ── the draft's words ───────────────────────────────────────────── */

interface Line {
  node: ProseMirrorNode
  /** Where its content begins in the document. */
  pos: number
  /** Where it begins in the draft's text. */
  start: number
  text: string
  /** Code, or a quoted line. */
  silent: boolean
}

function linesOf(doc: ProseMirrorNode): { lines: Line[]; text: string } {
  const lines: Line[] = []
  let start = 0
  const walk = (parent: ProseMirrorNode, at: number, silent: boolean) => {
    parent.forEach((node, offset) => {
      const pos = at + offset + 1
      const quiet =
        silent ||
        node.type.name === 'blockquote' ||
        Boolean(node.type.spec.code)
      if (!node.isTextblock) {
        walk(node, pos, quiet)
        return
      }
      const text = node.textBetween(0, node.content.size, undefined, (leaf) =>
        leaf.type.name === 'hardBreak' ? '\n' : ATOM,
      )
      lines.push({ node, pos, start, text, silent: quiet })
      start += text.length + 1
    })
  }
  walk(doc, 0, false)
  return { lines, text: lines.map((line) => line.text).join('\n') }
}

/** The skills the draft has as `/skill:…` already. */
function skillsNamed(doc: ProseMirrorNode): Set<string> {
  const named = new Set<string>()
  doc.descendants((node) => {
    if (node.type.name !== COMPOSER_TOKEN_NODE) return
    const source = String(node.attrs.source)
    if (source.startsWith(SKILL_PREFIX)) {
      named.add(source.slice(SKILL_PREFIX.length))
    }
  })
  return named
}

function codeIn({ node }: Line): TextRange[] {
  const ranges: TextRange[] = []
  node.forEach((child, start) => {
    if (child.marks.some((mark) => mark.type.spec.code)) {
      ranges.push({ start, end: start + child.nodeSize })
    }
  })
  return ranges
}

/** What of `ranges` is in a line, by place in the line. */
function within<T extends TextRange>(line: Line, ranges: readonly T[]): T[] {
  return ranges.flatMap((range) => {
    const start = Math.max(range.start - line.start, 0)
    const end = Math.min(range.end - line.start, line.text.length)
    return end > start ? [{ ...range, start, end }] : []
  })
}

/** The whole sentences of the person's own, by place in the draft's text. */
const ownSentences = (lines: readonly Line[], foreign: readonly TextRange[]) =>
  lines
    .filter((line) => !line.silent)
    .flatMap((line) =>
      sentencesOf(line.text, [...within(line, foreign), ...codeIn(line)]).map(
        ({ start, end }) => ({
          start: line.start + start,
          end: line.start + end,
          text: line.text.slice(start, end),
          from: line.pos + start,
          to: line.pos + end,
        }),
      ),
    )

// Nodes never change, so typing looks only at the line it changed. `asked`:
// what else the answer hangs on.
const foundIn = new WeakMap<
  ProseMirrorNode,
  { index: PhraseIndex; asked: string; matches: PhraseMatch[] }
>()

function matchesIn(
  line: Line,
  index: PhraseIndex,
  { foreign, off }: Kept,
  present: ReadonlySet<string>,
  spoken: readonly Dictated[],
): PhraseMatch[] {
  const { length } = line.text
  const inserted = within(
    line,
    foreign.filter((range) => !range.waited),
  )
  const dictated = within(line, spoken)
  if (inserted.some(({ start, end }) => start === 0 && end === length))
    return []
  const asked = JSON.stringify([
    [...present].sort(),
    [...off].sort(),
    inserted,
    dictated.map(({ start, end, heard }) => [start, end, heard.id]),
  ])
  const known = foundIn.get(line.node)
  if (known?.index === index && known.asked === asked) return known.matches
  const matches = findPhrases(line.text, index, {
    leaveOut: [...inserted, ...codeIn(line)],
    present,
    takenBack: off,
    dictated,
  })
  foundIn.set(line.node, { index, asked, matches })
  return matches
}

/* ── whose words they are ────────────────────────────────────────── */

/** The one place where two texts differ. */
function difference(before: string, after: string): Change {
  const most = Math.min(before.length, after.length)
  let start = 0
  while (start < most && before[start] === after[start]) start += 1
  let same = 0
  while (
    same < most - start &&
    before[before.length - 1 - same] === after[after.length - 1 - same]
  ) {
    same += 1
  }
  return {
    start,
    oldEnd: before.length - same,
    newEnd: after.length - same,
  }
}

/** Where a place of the document is in the draft's text. */
function inText(lines: readonly Line[], pos: number): number {
  const line = lines.filter((each) => each.pos <= pos).at(-1)
  return line ? line.start + Math.min(pos - line.pos, line.text.length) : 0
}

/** What a step replaced, also where the new words begin or end like the old
 *  ones. Undefined for one that only changes what is around words, which can be
 *  told from its several places; `whole`: from the first of them to the last. */
function replacedBy(
  map: StepMap,
  lines: readonly Line[],
  longer: number,
  whole: boolean,
): Change | undefined {
  const places: number[] = []
  map.forEach((_from, _to, from, to) => {
    places.push(from, to)
  })
  if (places.length === 0 || (places.length > 2 && !whole)) return undefined
  const [start, end] = [places[0], places[places.length - 1]].map((pos) =>
    inText(lines, pos),
  )
  const newEnd = Math.max(end, start + longer)
  return { start, oldEnd: newEnd - longer, newEnd }
}

/** `ranges` after a change, without what it put in. */
function splitBy<T extends TextRange>(
  { start, oldEnd, newEnd }: Change,
  ranges: readonly T[],
): T[] {
  const shift = newEnd - oldEnd
  return ranges
    .flatMap((range) => [
      { ...range, end: Math.min(range.end, start) },
      {
        ...range,
        start: Math.max(range.start, oldEnd) + shift,
        end: range.end + shift,
      },
    ])
    .filter((range) => range.end > range.start)
}

/** `foreign` after a change, and with what it put in when that is, too. */
function follow(
  foreign: readonly Foreign[],
  change: Change,
  whose?: Pick<Foreign, 'waited'>,
): Foreign[] {
  const { start, newEnd: end } = change
  const kept = splitBy(change, foreign)
  return whose && end > start ? [...kept, { ...whose, start, end }] : kept
}

/** Whose the new words are when they stand for `touched`, which may be none. */
const whoseIs = (
  touched: readonly Foreign[],
): Pick<Foreign, 'waited'> | undefined =>
  touched.length > 0
    ? { waited: touched.every((range) => range.waited) }
    : undefined

const isBlank = (text: string) => !/[^\s\uFFFC]/.test(text)

/** What is known of the draft after an edit: whose words it has now, and the
 *  choices, unless none of the words they were made in is left. */
function carryOn(
  old: PhraseState,
  tr: Transaction,
  now: ReturnType<typeof linesOf>,
): Kept {
  let { text, foreign, spoken, meant, off, picked } = old
  // Words dragged within the draft leave it as long as it was.
  const isInsert =
    isPasteTransaction(tr) ||
    (tr.getMeta('uiEvent') === 'drop' && now.text.length > text.length)
  const isIme = tr.getMeta('composition') != null
  const touched: Foreign[] = []
  const moved: Spoken[] = []
  tr.mapping.maps.forEach((map, n) => {
    const before = text
    const after = n + 1 < tr.docs.length ? linesOf(tr.docs[n + 1]) : now
    text = after.text
    const replaced = replacedBy(
      map,
      after.lines,
      text.length - before.length,
      // With the same text it only wrote a list's numbers anew.
      isInsert && text !== before,
    )
    const isTyped =
      replaced !== undefined && replaced.newEnd - replaced.start <= 1
    if (replaced && (isInsert || isTyped || isIme)) {
      const { start, oldEnd } = replaced
      if (isBlank(before.slice(0, start) + before.slice(oldEnd))) {
        off = NOTHING.off
        picked = NOTHING.picked
      }
    }
    // What is neither typed nor put in only moves what was there, or writes it
    // anew around a small change. An IME writes whole words.
    const change =
      replaced && (isInsert || isTyped) ? replaced : difference(before, text)
    touched.push(...touchedBy(change, foreign))
    const whose = isTyped || isIme ? undefined : whoseIs(touched)
    foreign = follow(foreign, change, isInsert ? {} : whose)
    // Typed words belong to the sentence they are typed into, pasted ones don't.
    meant = isInsert ? splitBy(change, meant) : moveRanges(meant, change)
    moved.push(...touchedBy(change, spoken))
    const again = isInsert || isTyped ? [] : moved
    spoken = followSpoken(spoken, change, text, again)
  })
  return { foreign, spoken, meant, off, picked }
}

/** The draft as it was at this place of the undo history. What the history
 *  doesn't know can have changed since: Markdown shown at the caret, a file. */
function comeBack(back: Trail[number] | undefined, text: string): Kept {
  if (!back) return { ...NOTHING, foreign: [{ start: 0, end: text.length }] }
  const { foreign, spoken, meant, off, picked } = back
  if (back.text === text) return { foreign, spoken, meant, off, picked }
  const change = difference(back.text, text)
  return {
    foreign: follow(foreign, change, whoseIs(touchedBy(change, foreign))),
    spoken: followSpoken(spoken, change, text, touchedBy(change, spoken)),
    meant: moveRanges(meant, change),
    off,
    picked,
  }
}

/**
 * What was just put in at `from` to `to` is dictation: the person's words, as
 * far as they were heard. `was`: the draft before, when the words only replace
 * others of the same dictation, so the choices made in those still hold.
 */
export function ownAsDictated(
  view: EditorView,
  { from, to }: { from: number; to: number },
  heard: Heard,
  was: EditorState = view.state,
): void {
  const known = Key.getState(view.state)
  const chosen = Key.getState(was)
  if (!known || !chosen) return
  const { lines, text } = linesOf(view.state.doc)
  const start = inText(lines, from)
  const end = inText(lines, to)
  // A taken sentence that the old words were, or were in, has the new ones.
  const shift = text.length - chosen.text.length
  const oldEnd = end - shift
  const hasWords = (from: number, to: number) =>
    WORD.test(chosen.text.slice(from, to))
  const taken = touchedBy({ start, oldEnd, newEnd: end }, chosen.meant)
    .filter(
      (one) =>
        one.taken && !hasWords(start, one.start) && !hasWords(one.end, oldEnd),
    )
    .map((one) => ({
      ...one,
      start: Math.min(one.start, start),
      end: text.slice(0, Math.max(one.end, oldEnd) + shift).trimEnd().length,
    }))
  const others = known.meant.filter(
    (one) =>
      !taken.some((each) => one.start < each.end && one.end > each.start),
  )
  const kept = {
    foreign: follow(known.foreign, { start, oldEnd: end, newEnd: end }),
    spoken: dictate(known.spoken, text, { start, end }, heard),
    meant: [...others, ...taken],
    off: chosen.off,
    picked: chosen.picked,
  }
  tell(view, kept, known.opened)
}

/* ── drafts that come back ───────────────────────────────────────── */

/** By letter: the range it is in, if any. */
interface Remembered extends Pick<Kept, 'off' | 'picked'> {
  foreign: (Foreign | undefined)[]
  spoken: (Spoken | undefined)[]
  meant: (Meant | undefined)[]
  sentWith: Sent | null
}

/** Drafts left a moment ago (another chat, a message that was sent and
 *  refused), by chat and words. For this page only: nothing of it is stored. */
const remembered = new Map<string, Remembered>()
const REMEMBERED = 20

/** The blanks around a draft go when it is sent, and its files stand first when
 *  it opens again: only the letters are where they were. */
const keyOf = (chat: string, text: string) =>
  `${chat}\n${text.replaceAll(ATOM, '').trim().replace(/\s+/g, ' ')}`
const lettersIn = (text: string) =>
  [...text.matchAll(/[^\s\uFFFC]/g)].map(({ index }) => index)

/** Before the editor lets go of a draft. */
export function rememberDraft(
  chat: string | undefined,
  state: EditorState,
): void {
  const known = Key.getState(state)
  if (chat === undefined || !known || isBlank(known.text)) return
  const { text, foreign, spoken, meant, off, picked, sentWith } = known
  const key = keyOf(chat, text)
  const byLetter = <T extends TextRange>(ranges: readonly T[]) => {
    const at = new Array<T | undefined>(text.length)
    for (const range of ranges) at.fill(range, range.start, range.end)
    return lettersIn(text).map((n) => at[n])
  }
  remembered.delete(key)
  remembered.set(key, {
    foreign: byLetter(foreign),
    spoken: byLetter(spoken),
    meant: byLetter(meant),
    off,
    picked,
    sentWith,
  })
  for (const oldest of remembered.keys()) {
    if (remembered.size <= REMEMBERED) break
    remembered.delete(oldest)
  }
}

/** Once a draft is open: what the page still knows of it. Without anything it
 *  stays dark. */
export function recallDraft(chat: string | undefined, view: EditorView): void {
  if (chat === undefined) return
  const text = Key.getState(view.state)?.text ?? ''
  const kept = remembered.get(keyOf(chat, text))
  if (!kept) return
  const placed = <T extends TextRange>(
    byLetter: readonly (T | undefined)[],
  ): T[] => {
    const ranges: T[] = []
    lettersIn(text).forEach((at, n) => {
      const range = byLetter[n]
      if (!range) return
      // As it was, with the blanks between its letters.
      if (byLetter[n - 1] === range) ranges[ranges.length - 1].end = at + 1
      else ranges.push({ ...range, start: at, end: at + 1 })
    })
    return ranges
  }
  const { foreign, spoken, meant, off, picked, sentWith } = kept
  openWith(
    view,
    {
      foreign: placed(foreign),
      spoken: placed(spoken),
      meant: placed(meant),
      off,
      picked,
    },
    sentWith,
  )
}

/** The draft just opened is a message of the person's that waits, and went
 *  with `skills`: the choice they made holds. */
export function openAsOwn(view: EditorView, skills: readonly string[]): void {
  const { doc } = view.state
  openWith(view, asOpened(linesOf(doc).text, skills), { doc, skills })
}

function openWith(view: EditorView, kept: Kept, sentWith: Sent | null): void {
  tell(view, kept, kept, { sentWith })
  if (sentWith && skillPhrases().skills.size > 0) chooseAsSent(view, sentWith)
}

const asOpened = (text: string, skills: readonly string[]): Kept => ({
  ...NOTHING,
  foreign: [{ start: 0, end: text.length, waited: true }],
  picked: new Set(skills),
})

/** The choice the message went with, once the list of skills is there. It is
 *  told from the message as it was opened, and holds for the draft as it is by
 *  now and at each depth of the undo history. */
function chooseAsSent(view: EditorView, { doc, skills }: Sent): void {
  const known = Key.getState(view.state)
  if (!known) return
  const { lines, text } = linesOf(doc)
  const opened = asOpened(text, skills)
  const goingWith = (spoken: Spoken[]) => {
    const { lit } = lightUp(doc, lines, { ...known, ...opened, spoken, text })
    return new Set(lit.flatMap((phrase) => phrase.going))
  }
  let going = goingWith([])
  // It was dictated: "baby sit" had taken a skill along.
  const isDictated = skills.some((id) => !going.has(id))
  const heard = heardAs(text)
  if (isDictated) {
    going = goingWith(dictate([], text, { start: 0, end: text.length }, heard))
  }
  // They went along by a sentence's meaning.
  const meant = skills.filter((id) => !going.has(id))
  const off = [...going].filter((id) => !skills.includes(id))

  const chosen = <T extends Trail[number]>(draft: T): T => {
    const picked = new Set(
      [...draft.picked].filter((id) => !meant.includes(id)),
    )
    const left = draft.foreign.filter((range) => range.waited)
    if (left.length === 0) return { ...draft, picked }
    return {
      ...draft,
      spoken: isDictated
        ? left.reduce(
            (spoken, place) => dictate(spoken, draft.text, place, heard),
            draft.spoken,
          )
        : draft.spoken,
      // Which sentence it was, nobody remembers: all that is left stands for it.
      meant:
        meant.length > 0
          ? left.map(({ start, end }) => ({
              start,
              end,
              skills: meant,
              text: '',
              taken: true,
            }))
          : [],
      off: new Set([...draft.off, ...off]),
      picked,
    }
  }
  const now = chosen(known)
  tell(view, now, now, { sentWith: null, trail: known.trail.map(chosen) })
}

interface Told {
  kept: Kept | null
  opened: PhraseState['opened'] | null
  /** Absent: they stay. */
  sentWith?: PhraseState['sentWith']
  trail?: Trail
}

/** `opened`: the choices the draft counts as opened with from now on. */
function tell(
  view: EditorView,
  kept: Kept | null,
  opened: Told['opened'] = kept,
  more: Pick<Told, 'sentWith' | 'trail'> = {},
): void {
  const told: Told = { kept, opened, ...more }
  view.dispatch(view.state.tr.setMeta(Key, told).setMeta('addToHistory', false))
}

/* ── sentences that mean a skill ─────────────────────────────────── */

/** The sentences of the person's own that no skill is lit in, the nearest to
 *  the caret first. */
export function unlitSentences(state: EditorState): string[] {
  const known = Key.getState(state)
  // A command is asked about never, whoever gets its words.
  if (!known || COMMAND.test(known.text)) return []
  const { from: caret } = state.selection
  const away = ({ from, to }: { from: number; to: number }) =>
    Math.max(from - caret, caret - to, 0)
  return ownSentences(linesOf(state.doc).lines, known.foreign)
    .filter(({ from, to }) => !known.lit.some(overlaps(from, to)))
    .sort((a, b) => away(a) - away(b))
    .map(({ text }) => text)
}

/** Offers `skill` for `sentence`, wherever the draft still has it unlit. */
export function offerSkill(
  view: EditorView,
  sentence: string,
  skill: string,
): void {
  const known = Key.getState(view.state)
  if (!known) return
  const { foreign, meant, lit } = known
  const places = ownSentences(linesOf(view.state.doc).lines, foreign).filter(
    (at) =>
      at.text === sentence &&
      !lit.some(overlaps(at.from, at.to)) &&
      !meant.some(
        (each) =>
          each.start === at.start &&
          each.end === at.end &&
          each.skills.includes(skill),
      ),
  )
  if (places.length === 0) return
  const others = meant.filter(
    (each) => !places.some((at) => each.start < at.end && each.end > at.start),
  )
  const added = places.map(({ from, to, ...at }) => ({
    ...at,
    skills: [skill],
    taken: false,
  }))
  tell(view, { ...known, meant: [...others, ...added] }, known.opened)
}

const overlaps = (from: number, to: number) => (phrase: LitPhrase) =>
  phrase.from < to && phrase.to > from

/** The longest part of `from` to `to` without a phrase in it. */
function besides(from: number, to: number, phrases: readonly LitPhrase[]) {
  const inside = phrases.filter(overlaps(from, to))
  const ends = [...inside.map((phrase) => phrase.from), to]
  return [from, ...inside.map((phrase) => phrase.to)]
    .map((start, n) => ({ from: start, to: ends[n] }))
    .reduce((a, b) => (b.to - b.from > a.to - a.from ? b : a))
}

/** What is lit by its meaning, beside `phrases`. An offer is for the sentence
 *  as it was asked about; a phrase in it wins, and a skill that goes along
 *  already needs none. One that was taken stays with its words. `named`: the
 *  skills the draft has as chips. */
function litByMeaning(
  lines: readonly Line[],
  { meant, foreign, off }: Kept,
  phrases: readonly LitPhrase[],
  named: ReadonlySet<string>,
  listed: SkillPhrases['skills'],
): LitPhrase[] {
  if (meant.length === 0) return []
  const taken = meant.filter((one) => one.taken)
  const going = new Set([
    ...phrases.flatMap((phrase) => phrase.going),
    ...taken.flatMap((one) => one.skills),
  ])
  const sentences = ownSentences(lines, foreign)
  return meant.flatMap((one): LitPhrase[] => {
    const skills = one.skills.filter(
      (id) =>
        listed.has(id) &&
        !off.has(id) &&
        !named.has(id) &&
        (one.taken || !going.has(id)),
    )
    if (skills.length === 0) return []
    if (one.taken) {
      return lines
        .filter((line) => !line.silent)
        .flatMap((line) =>
          within(line, [one])
            .filter(({ start, end }) => WORD.test(line.text.slice(start, end)))
            .map((part) =>
              besides(line.pos + part.start, line.pos + part.end, phrases),
            ),
        )
        .filter(({ from, to }) => to > from)
        .map((place) => ({ ...place, skills, going: skills, meant: one }))
    }
    const same = sentences.find(
      ({ start, end, text }) =>
        start === one.start && end === one.end && text === one.text,
    )
    if (!same || phrases.some(overlaps(same.from, same.to))) return []
    return [{ from: same.from, to: same.to, skills, going: [], meant: one }]
  })
}

/* ── what the person says to a phrase ────────────────────────────── */

type Choice = 'off' | 'picked'

/**
 * "Not this time", or taking an offer. It changes nothing in the document, but
 * as a step it is in the history, so an undo takes it back.
 */
class SkillChoiceStep extends Step {
  readonly skills: readonly string[]
  readonly choice: Choice
  readonly on: boolean

  constructor(skills: readonly string[], choice: Choice, on: boolean) {
    super()
    this.skills = skills
    this.choice = choice
    this.on = on
  }

  apply(doc: ProseMirrorNode) {
    return StepResult.ok(doc)
  }

  getMap() {
    return StepMap.empty
  }

  invert() {
    return new SkillChoiceStep(this.skills, this.choice, !this.on)
  }

  map() {
    return this
  }

  toJSON() {
    const { skills, choice, on } = this
    return { stepType: 'composerSkillChoice', skills, choice, on }
  }

  static fromJSON(_schema: Schema, json: SkillChoiceStep) {
    return new SkillChoiceStep(json.skills, json.choice, json.on)
  }
}
Step.jsonID('composerSkillChoice', SkillChoiceStep)

function withChoices(kept: Kept, tr: Transaction): Kept {
  let next = kept
  for (const step of tr.steps) {
    if (!(step instanceof SkillChoiceStep)) continue
    const changed = new Set(next[step.choice])
    for (const id of step.skills) {
      if (step.on) changed.add(id)
      else changed.delete(id)
    }
    next = { ...next, [step.choice]: changed }
  }
  return next
}

/** "Not this time": none of the phrase's skills goes along with this message. */
export function takeBack(view: EditorView, { skills }: LitPhrase): void {
  view.dispatch(view.state.tr.step(new SkillChoiceStep(skills, 'off', true)))
}

/** Takes an offer, or one of several skills with the same phrase. */
export function pickSkill(
  view: EditorView,
  { going, meant }: LitPhrase,
  id: string,
): void {
  const { tr } = view.state
  const known = Key.getState(view.state)
  if (meant && known) {
    // For this sentence alone. The step only gives the undo its place.
    const taken = known.meant.map((one) =>
      one === meant ? { ...one, taken: true } : one,
    )
    const told: Told = { kept: { ...known, meant: taken }, opened: null }
    tr.step(new SkillChoiceStep([], 'picked', true)).setMeta(Key, told)
  } else {
    tr.step(new SkillChoiceStep([id], 'picked', true))
    const others = going.filter((other) => other !== id)
    if (others.length > 0) tr.step(new SkillChoiceStep(others, 'picked', false))
  }
  view.dispatch(tr)
}

/** The lit words the caret is in, or right behind. */
function atCaret(state: EditorState): LitPhrase | undefined {
  const { empty, from } = state.selection
  if (!empty) return undefined
  return Key.getState(state)?.lit.find(
    (phrase) => phrase.from <= from && from <= phrase.to,
  )
}

/** Escape in words that take a skill along takes them back. True: nothing else
 *  gets the key. An offer nobody took is nothing to take back. */
export function takeBackAtCaret(view: EditorView): boolean {
  const phrase = atCaret(view.state)
  if (!phrase || phrase.going.length === 0) return false
  takeBack(view, phrase)
  return true
}

/** Tab in an offer takes it, and of several skills the next at each press.
 *  After the last, and in words that are sure, Tab is what it always is. */
export function pickAtCaret(view: EditorView): boolean {
  const phrase = atCaret(view.state)
  if (!phrase || phrase.meant?.taken) return false
  const { skills, going } = phrase
  const next = skills[going.length > 0 ? skills.indexOf(going[0]) + 1 : 0]
  if (!next) return false
  pickSkill(view, phrase, next)
  return true
}

/* ── the plugin ──────────────────────────────────────────────────── */

function lightUp(
  doc: ProseMirrorNode,
  lines: readonly Line[],
  state: Omit<PhraseState, 'lit' | 'decorations'>,
): PhraseState {
  const { picked, text } = state
  const { index, skills: listed } = phrasesHere(doc)
  if (!goesToAgent(doc, text))
    return { ...state, lit: [], decorations: DecorationSet.empty }
  const present = skillsNamed(doc)
  const dictated = dictatedIn(text, state.spoken)
  const phrases = lines.flatMap((line) =>
    line.silent || !index
      ? []
      : matchesIn(line, index, state, present, dictated).map(
          ({ start, end, skills, sure }): LitPhrase => ({
            from: line.pos + start,
            to: line.pos + end,
            skills,
            going: sure ? skills : skills.filter((id) => picked.has(id)),
          }),
        ),
  )
  const meant = litByMeaning(lines, state, phrases, present, listed)
  const lit = [...phrases, ...meant].sort((a, b) => a.from - b.from)
  const decorations = DecorationSet.create(
    doc,
    lit.map(({ from, to, going }) =>
      Decoration.inline(from, to, {
        class: going.length > 0 ? 'composer-phrase' : 'composer-phrase-offer',
        'data-skill-phrase': String(from),
      }),
    ),
  )
  return { ...state, lit, decorations }
}

export const ComposerSkillPhrases = Extension.create({
  name: 'composer-skill-phrases',
  // Behind the undo history, whose depth it reads.
  priority: 50,
  addProseMirrorPlugins() {
    return [
      new Plugin<PhraseState>({
        key: Key,
        state: {
          init: (_, { doc }) => {
            const { lines, text } = linesOf(doc)
            return lightUp(doc, lines, {
              ...NOTHING,
              // Nobody saw how it was written.
              foreign: text ? [{ start: 0, end: text.length }] : [],
              opened: NOTHING,
              sentWith: null,
              text,
              depth: 0,
              trail: [],
            })
          },
          apply: (tr, old, _, state) => {
            const told = tr.getMeta(Key) as Told | undefined
            if (!tr.docChanged && !told) return old
            const { doc } = state
            const { lines, text } = linesOf(doc)
            const depth = undoDepth(state)
            const { foreign, spoken, meant, off, picked } = old
            const trail = [...(told?.trail ?? old.trail)]
            trail[old.depth] = {
              text: old.text,
              foreign,
              spoken,
              meant,
              off,
              picked,
            }
            const isUndo = isHistoryTransaction(tr)
            // The history forgets its oldest edits, several at once.
            if (!isUndo && depth < old.depth) {
              trail.splice(0, old.depth + 1 - depth)
            }
            const kept = isUndo
              ? comeBack(trail[depth], text)
              : withChoices(carryOn(old, tr, { lines, text }), tr)
            return lightUp(doc, lines, {
              ...(told?.kept ?? kept),
              opened: told?.opened ?? old.opened,
              sentWith:
                told?.sentWith === undefined ? old.sentWith : told.sentWith,
              text,
              depth,
              trail,
            })
          },
        },
        props: {
          decorations: (state) => Key.getState(state)?.decorations,
          handleDOMEvents: {
            focus: () => {
              void refreshSkillPhrases()
              return false
            },
          },
        },
        view: (view) => {
          void refreshSkillPhrases()
          const arrived = () => {
            const sentWith = Key.getState(view.state)?.sentWith
            const isKnown = skillPhrases().skills.size > 0
            if (sentWith && isKnown) chooseAsSent(view, sentWith)
            else tell(view, null)
          }
          return { destroy: onSkillPhrases(arrived) }
        },
      }),
    ]
  },
})

const NO_PHRASES: LitPhrase[] = []
export function litPhrases(state: EditorState): LitPhrase[] {
  return Key.getState(state)?.lit ?? NO_PHRASES
}

const same = (a: ReadonlySet<string>, b: ReadonlySet<string>) =>
  a.size === b.size && [...a].every((id) => b.has(id))

/** Whether the person took a skill back, or picked one, since it was opened. */
export function choicesChanged(state: EditorState): boolean {
  const known = Key.getState(state)
  if (!known) return false
  const { off, picked, opened } = known
  return !same(off, opened.off) || !same(picked, opened.picked)
}

function isAllLeft({ foreign, text }: PhraseState, { doc }: Sent): boolean {
  const letters = (words: string) => words.replace(/[\s\uFFFC]/g, '')
  const left = foreign
    .filter((range) => range.waited)
    .sort((a, b) => a.start - b.start)
    .map(({ start, end }) => text.slice(start, end))
  return letters(left.join('')) === letters(linesOf(doc).text)
}

const NO_SKILLS: ReadonlySet<string> = new Set()
export function skillsTakenBack(state: EditorState): ReadonlySet<string> {
  return Key.getState(state)?.off ?? NO_SKILLS
}

/**
 * The skills that go along with the draft as it stands, each once. Only of
 * words that are lit on the page: while an IME still writes a word, ProseMirror
 * draws nothing in it. A message that waited keeps its own until the list of
 * skills is there to light them, while all of its old text is left.
 */
export function skillsOfDraft({ state, dom }: EditorView): string[] {
  const known = Key.getState(state)
  const unseen =
    known?.sentWith && isAllLeft(known, known.sentWith)
      ? known.sentWith.skills
      : []
  const drawn = litPhrases(state).filter(({ from }) =>
    dom.querySelector(`[data-skill-phrase="${from}"]`),
  )
  return [...new Set([...unseen, ...drawn.flatMap((phrase) => phrase.going)])]
}
