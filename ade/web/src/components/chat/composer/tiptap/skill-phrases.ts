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
import { COMPOSER_TOKEN_NODE } from '@/lib/composer-editor/tokens'
import { isPasteTransaction } from '@/lib/composer-editor/undo-grouping'
import type { TextRange } from '@/lib/phrase-words'
import {
  onSkillPhrases,
  refreshSkillPhrases,
  skillPhrases,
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
  type Spoken,
  spokenIn,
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
}

/** What is known about the draft beside its text. */
interface Kept {
  /** Not the person's words, by place in `text`. */
  foreign: TextRange[]
  /** Dictated words, by place too. */
  spoken: Spoken[]
  /** Skills taken back in this message. */
  off: ReadonlySet<string>
  /** Offers the person took. */
  picked: ReadonlySet<string>
}

/** The draft as it was left at each depth of the undo history. */
type Trail = (Kept & { text: string })[]

interface PhraseState extends Kept {
  text: string
  depth: number
  trail: Trail
  /** The choices the draft was opened with. */
  opened: Pick<Kept, 'off' | 'picked'>
  /** What a message that waited went with, until the phrases are known. */
  sentWith: readonly string[] | null
  index: PhraseIndex | null
  lit: LitPhrase[]
  decorations: DecorationSet
}

const Key = new PluginKey<PhraseState>('composer-skill-phrases')
/** Stands for a chip or token: no letter, and nothing to look for. */
const ATOM = '\uFFFC'
/** A draft that starts with `/` can be a command, whose words are no message. A
 *  skill picked from the menu is a chip, and a chip before the `/` is no text. */
const COMMAND = /^[\s\uFFFC]*\//
const NOTHING: Kept = {
  foreign: [],
  spoken: [],
  off: new Set(),
  picked: new Set(),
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
  const here = <T extends TextRange>(ranges: readonly T[]) =>
    ranges.flatMap((range) => {
      const start = Math.max(range.start - line.start, 0)
      const end = Math.min(range.end - line.start, length)
      return end > start ? [{ ...range, start, end }] : []
    })
  const inserted = here(foreign)
  const dictated = here(spoken)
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

const touches = (foreign: readonly TextRange[], { start, oldEnd }: Change) =>
  foreign.some((range) => range.start < oldEnd && range.end > start)

/** `foreign` after a change, and with what it put in when `isForeign`. */
function follow(
  foreign: readonly TextRange[],
  { start, oldEnd, newEnd }: Change,
  isForeign: boolean,
): TextRange[] {
  const shift = newEnd - oldEnd
  return [
    ...foreign.flatMap((range) => [
      { start: range.start, end: Math.min(range.end, start) },
      { start: Math.max(range.start, oldEnd) + shift, end: range.end + shift },
    ]),
    ...(isForeign ? [{ start, end: newEnd }] : []),
  ].filter((range) => range.end > range.start)
}

const isBlank = (text: string) => !/[^\s\uFFFC]/.test(text)

/** What is known of the draft after an edit: whose words it has now, and the
 *  choices, unless none of the words they were made in is left. */
function carryOn(
  old: PhraseState,
  tr: Transaction,
  now: ReturnType<typeof linesOf>,
): Kept {
  let { text, foreign, spoken, off, picked } = old
  // Words dragged within the draft leave it as long as it was.
  const isInsert =
    isPasteTransaction(tr) ||
    (tr.getMeta('uiEvent') === 'drop' && now.text.length > text.length)
  const isIme = tr.getMeta('composition') != null
  let touched = false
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
    touched ||= touches(foreign, change)
    const isForeign = isInsert || (touched && !isTyped && !isIme)
    foreign = follow(foreign, change, isForeign)
    moved.push(...spokenIn(spoken, change))
    const again = isInsert || isTyped ? [] : moved
    spoken = followSpoken(spoken, change, text, again)
  })
  return { foreign, spoken, off, picked }
}

/** The draft as it was at this place of the undo history. What the history
 *  doesn't know can have changed since: Markdown shown at the caret, a file. */
function comeBack(back: Trail[number] | undefined, text: string): Kept {
  if (!back) return { ...NOTHING, foreign: [{ start: 0, end: text.length }] }
  const { foreign, spoken, off, picked } = back
  if (back.text === text) return { foreign, spoken, off, picked }
  const change = difference(back.text, text)
  return {
    foreign: follow(foreign, change, touches(foreign, change)),
    spoken: followSpoken(spoken, change, text, spokenIn(spoken, change)),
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
  const kept = {
    foreign: follow(known.foreign, { start, oldEnd: end, newEnd: end }, false),
    spoken: dictate(known.spoken, text, { start, end }, heard),
    off: chosen.off,
    picked: chosen.picked,
  }
  tell(view, kept, known.opened)
}

/* ── drafts that come back ───────────────────────────────────────── */

/** By letter: the range it is in, if any. */
interface Remembered extends Pick<Kept, 'off' | 'picked'> {
  foreign: (TextRange | undefined)[]
  spoken: (Spoken | undefined)[]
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
  const { text, foreign, spoken, off, picked } = known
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
    off,
    picked,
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
  const { foreign, spoken, off, picked } = kept
  tell(view, {
    foreign: placed(foreign),
    spoken: placed(spoken),
    off,
    picked,
  })
}

/** The draft just opened is a message of the person's that waits, and went
 *  with `skills`. All of its words are theirs, and the choice they made holds. */
export function openAsOwn(view: EditorView, skills: readonly string[]): void {
  const kept = { ...NOTHING, picked: new Set(skills) }
  tell(view, kept, kept, skills)
  if (skillPhrases().index) chooseAsSent(view, skills)
}

/** The choice that went with `skills`, once the phrases are known. */
function chooseAsSent(view: EditorView, skills: readonly string[]): void {
  const known = Key.getState(view.state)
  if (!known) return
  const { foreign, picked, off: before } = known
  let kept: Kept = { foreign, spoken: known.spoken, picked, off: before }
  const going = () => litPhrases(view.state).flatMap((phrase) => phrase.going)
  tell(view, kept, kept, null)
  const found = new Set(going())
  if (skills.some((id) => !found.has(id))) {
    // It was dictated: "baby sit" had taken a skill along.
    const text = Key.getState(view.state)?.text ?? ''
    const all = { start: 0, end: text.length }
    kept = { ...kept, spoken: dictate([], text, all, heardAs(text)) }
    tell(view, kept)
  }
  const off = new Set(going().filter((id) => !skills.includes(id)))
  if (off.size > 0) tell(view, { ...kept, off })
}

interface Told {
  kept: Kept | null
  opened: PhraseState['opened'] | null
  sentWith?: PhraseState['sentWith']
}

/** `opened`: the choices the draft counts as opened with from now on.
 *  `sentWith`: absent, it stays. */
function tell(
  view: EditorView,
  kept: Kept | null,
  opened: Told['opened'] = kept,
  sentWith?: Told['sentWith'],
): void {
  const told: Told = { kept, opened, sentWith }
  view.dispatch(view.state.tr.setMeta(Key, told).setMeta('addToHistory', false))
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
  { going }: LitPhrase,
  id: string,
): void {
  const tr = view.state.tr.step(new SkillChoiceStep([id], 'picked', true))
  const others = going.filter((other) => other !== id)
  if (others.length > 0) tr.step(new SkillChoiceStep(others, 'picked', false))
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
  if (!phrase) return false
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
  const { index, picked, text } = state
  if (!index || COMMAND.test(text))
    return { ...state, lit: [], decorations: DecorationSet.empty }
  const present = skillsNamed(doc)
  const dictated = dictatedIn(text, state.spoken)
  const lit = lines.flatMap((line) =>
    line.silent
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
              index: skillPhrases().index,
            })
          },
          apply: (tr, old, _, state) => {
            const told = tr.getMeta(Key) as Told | undefined
            if (!tr.docChanged && !told) return old
            const { doc } = state
            const { lines, text } = linesOf(doc)
            const depth = undoDepth(state)
            const { foreign, spoken, off, picked } = old
            const trail = [...old.trail]
            trail[old.depth] = { text: old.text, foreign, spoken, off, picked }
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
              index: skillPhrases().index,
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
            if (sentWith && skillPhrases().index) chooseAsSent(view, sentWith)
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

const NO_SKILLS: ReadonlySet<string> = new Set()
export function skillsTakenBack(state: EditorState): ReadonlySet<string> {
  return Key.getState(state)?.off ?? NO_SKILLS
}

/**
 * The skills that go along with the draft as it stands, each once. Only of
 * words that are lit on the page: while an IME still writes a word, ProseMirror
 * draws nothing in it.
 */
export function skillsOfDraft({ state, dom }: EditorView): string[] {
  const drawn = litPhrases(state).filter(({ from }) =>
    dom.querySelector(`[data-skill-phrase="${from}"]`),
  )
  return [...new Set(drawn.flatMap((phrase) => phrase.going))]
}
