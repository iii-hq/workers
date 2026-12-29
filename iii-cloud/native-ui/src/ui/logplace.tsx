/** What the pages of a log share: the environment, the time they tell, what a person asked for, and the sentences. */

import { type Accessor, createEffect, createMemo, createSignal, type Hue, onCleanup } from '@iii-dev/native-ui'
import type { Problem } from '../actions'
import type { Deployment, Env, Group } from '../model/api'
import {
  ALL,
  bareText,
  chosen,
  type Filter,
  KEPT,
  nameOf,
  type Sentence,
  saidText,
  says,
  sections,
  type Voice,
  voices,
  wrong,
} from '../model/logs'
import type { LogLine } from '../model/logs-lines'
import { between, isLive, type Quiet, saidAsk, type Told, useQuiet, type Window } from '../model/logs-read'
import { sameList } from '../model/same'
import { wentLive } from '../model/versions'
import { isMissing, LEVEL } from '../model/words'
import { again, deploymentsAsk, groupsAsk, type Kept, now, shut, useRead, type World } from '../store'
import { room } from './parts'

export type View = 'said' | 'lines' | 'lanes' | 'both'
export interface LogPlace {
  env: Accessor<Env>
  hue: Accessor<Hue>
  world: World
  /** The one a person chose, where this page has room for it: it is still theirs when the page is turned back. */
  view: Accessor<View>
  setView: (view: View) => void
  can: (view: View) => boolean
  /** The time told: up to now, or between two moments. */
  window: Accessor<Window>
  setWindow: (w: Window) => void
  filter: Accessor<Filter>
  /** What a person asks for stays when the view changes. */
  ask: (part: Partial<Filter>) => void
  /** What is typed to be looked for: asked once the person stops, and it outlives the field it is typed in. */
  words: Accessor<string>
  type: (words: string) => void
  /** Asked now, and the field is done with. */
  send: () => void
  /** A person is at the words: on a phone the lines have the rest of the page meanwhile. */
  typing: Accessor<boolean>
  setTyping: (on: boolean) => void
  quiet: Quiet
  said: Accessor<Kept<Told>>
  /** The worker tells sentences: an older one only has the lines. */
  folds: Accessor<boolean>
  shown: Accessor<readonly Sentence[]>
  voices: Accessor<readonly Voice[]>
  hueOf: (who: string) => Hue
  /** The workers `hueOf` tells apart: rows drawn before they are known are drawn again. */
  names: Accessor<readonly string[]>
  deployments: Accessor<readonly Deployment[]>
  /** The sentence that is open, by its id: on a desk the first one, until another is chosen. */
  open: Accessor<string | null>
  setOpen: (id: string | null) => void
  sentence: Accessor<Sentence | undefined>
  /** The line that is open, over the sentence. */
  line: Accessor<LogLine | null>
  setLine: (line: LogLine | null) => void
  /** The sentence a line says, where the log was read for it. */
  sentenceOf: (line: LogLine) => Sentence | undefined
  /** A person stands where something went wrong: the sentences say how often it did. */
  stand: (on: boolean) => void
  /** Reads the sentences again now, as the person's own question. */
  afresh: () => void
}

/** Never the red of an error, and the yellow of a warning last. */
const VOICES: readonly Hue[] = ['blue', 'purple', 'teal', 'green', 'amber']

const workersOf = (groups: readonly Group[]): string[] => [...new Set(groups.flatMap((g) => g.workers))].sort()
/** The workers in turn; any other voice by its own name, so that it has one color in every view. */
const hueIn = (names: readonly string[], who: string): Hue => {
  const i = names.indexOf(who)
  return VOICES[(i >= 0 ? i : names.length + (who === 'iii' ? 0 : who.length)) % VOICES.length]
}
export const huesIn = (groups: readonly Group[]) => {
  const names = workersOf(groups)
  return (who: string): Hue => hueIn(names, who)
}

export function useLogPlace(
  world: World,
  env: Accessor<Env>,
  hue: Accessor<Hue>,
  first: { window: Window; view: View; version?: string | null },
  /** Whether one of the sentences is always open beside the others. */
  beside: Accessor<boolean> = () => false,
): LogPlace {
  const [wish, setView] = createSignal<View>(first.view)
  const [window, setWindow] = createSignal<Window>(first.window)
  const [filter, setFilter] = createSignal<Filter>({ ...ALL, version: first.version ?? null })
  const [picked, setOpen] = createSignal<string | null>(null)
  const [line, setLine] = createSignal<LogLine | null>(null)
  const [words, setWords] = createSignal('')
  const [typing, setTyping] = createSignal(false)
  let soon: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(soon))
  /** Once it said that it can't, it isn't asked again until the page opens anew. */
  const [folds, setFolds] = createSignal(true)
  const quiet = useQuiet(() => env().id)
  const groups = useRead<readonly Group[]>(() => groupsAsk(env()))
  const deployments = useRead<readonly Deployment[]>(() => deploymentsAsk(env()))
  const [stands, setStands] = createSignal(false)
  /** Since when a reading is owed to who opened this log: one that opens what a page's own left shut. */
  const [owed, setOwed] = createSignal<number | null>(null)
  const of = createMemo(() => env().id)
  // Before it is asked for: what was read a moment ago is no answer to that, nor are the lines.
  createEffect(() => {
    if (!shut.has(of())) return
    againLog(of())
    setOwed(Date.now())
  })
  // Another version serves: what is new is told from that one on.
  let served: readonly [string, string | undefined] | null = null
  createEffect(() => {
    const now = [of(), env().current?.id] as const
    if (served && served[0] === now[0] && served[1] !== now[1]) againLog(of())
    served = now
  })
  const wanted = createMemo(
    () =>
      folds() &&
      (owed() !== null ||
        wish() === 'said' ||
        wish() === 'both' ||
        stands() ||
        picked() !== null ||
        line() !== null ||
        quiet.ids().size > 0),
  )
  const search = () => filter().search
  const version = () => filter().version
  const asked = new Set<string>()
  // Everything first. Where not all of it fits in a reading, what a person asked for is read by itself: it reaches further back.
  const all = useRead<Told>(() =>
    wanted() ? saidAsk(env(), window(), { search: search(), version: version(), asked }) : null,
  )
  createEffect(() => {
    const since = owed()
    if (since !== null && (all().at ?? 0) >= since) setOwed(null)
  })
  const cut = createMemo(() => {
    const whole = all().value?.whole
    return !!whole && !(whole.problems && (whole.others || filter().problems))
  })
  const narrow = useRead<Told>(() => {
    const f = filter()
    const worker = f.worker === null || !names().includes(f.worker) ? null : f.worker
    if (!wanted() || !cut() || (!f.problems && worker === null)) return null
    return saidAsk(env(), window(), { search: f.search, problems: f.problems, worker, version: f.version, asked })
  })
  const said = () => (narrow().value ? narrow() : all())
  const names = createMemo<readonly string[]>(() => workersOf(groups().value ?? []), [], { equals: sameList })
  createEffect(() => {
    if (isMissing(all().error)) setFolds(false)
  })
  /** The person asks for all of it anew. */
  const afresh = () => {
    asked.clear()
    againLog(env().id)
  }
  const two = createMemo(() => wentLive(deployments().value ?? []).length > 1)
  /** An older worker tells no sentences. A book needs two pages and two versions, and columns a desk. */
  const can = (v: View) =>
    v === 'said' ? folds() : v === 'lanes' ? room() === 'desk' : v === 'both' ? room() === 'fold' && two() : true
  const view = createMemo<View>(() => (can(wish()) ? wish() : 'lines'))
  const spoke = createMemo(() => voices(all().value?.sentences ?? []))
  const shown = createMemo<readonly Sentence[]>(
    () => chosen(said().value?.sentences ?? [], filter(), quiet.ids()),
    [],
    {
      equals: sameList,
    },
  )
  const open = createMemo(
    () => picked() ?? (beside() && view() === 'said' ? (sections(shown())[0]?.sentences[0]?.id ?? null) : null),
  )
  return {
    env,
    hue,
    world,
    view,
    setView,
    can,
    window,
    setWindow: (w) => {
      setOpen(null)
      setLine(null)
      setWindow(w)
    },
    filter,
    ask: (part) => {
      if (part.search !== undefined) {
        clearTimeout(soon)
        setWords(part.search)
      }
      setFilter((f) => ({ ...f, ...part }))
    },
    words,
    type: (text) => {
      setWords(text)
      setTyping(true)
      clearTimeout(soon)
      soon = setTimeout(() => setFilter((f) => ({ ...f, search: text.trim() })), 500)
    },
    send: () => {
      clearTimeout(soon)
      setFilter((f) => ({ ...f, search: words().trim() }))
      setTyping(false)
    },
    typing,
    setTyping,
    quiet,
    said,
    folds,
    shown,
    voices: spoke,
    hueOf: (who) => hueIn(names(), who),
    names,
    deployments: () => deployments().value ?? [],
    open,
    setOpen,
    sentence: createMemo(() => said().value?.sentences.find((s) => s.id === open())),
    line,
    setLine,
    stand: setStands,
    afresh,
    sentenceOf: (l) => said().value?.sentences.find((s) => s.who === l.who && s.level === l.level && says(s, l.text)),
  }
}

/** How each log was last told: another tab and back is no new beginning. */
const lastTold = new Map<string, { view: View; window: Window }>()
export const toldBefore = (id: string) => lastTold.get(id)
export const keepTold = (id: string, view: View, window: Window): void => {
  // A fixed time was somebody's question, not how this log is told.
  if (isLive(window)) lastTold.set(id, { view, window })
}

const againLog = (id: string): void =>
  again((key) => key.startsWith(`said ${id} `) && !key.startsWith(`said ${id} alone `))

/**
 * What an agent gets of it: only the worker's own words and numbers. What a
 * visitor wrote in a line never goes into an agent's task as if a person of
 * the team had said it.
 */
export function problemFrom(p: LogPlace, sentences: readonly Sentence[]): Problem {
  const log = p.said().value
  const span = between(p.window(), now())
  const c = log?.compared ?? null
  const fresh = sentences.every((s) => s.state === 'new')
  const live = fresh && c?.live && c.live > span.from ? c.live : span.from
  const quoted = sentences.slice(0, 3).map((s) => `${s.who} (${LEVEL[s.level]}, ${saidText(log, s)}): “${bareText(s)}”`)
  const more = sentences.length - quoted.length
  const who = new Set(sentences.map((s) => s.worker))
  return {
    from: live,
    to: isLive(p.window()) ? now() : span.to,
    says: `${
      sentences.length === 1
        ? `The log says this${fresh ? ` since ${nameOf(c)}, and never before` : ''}`
        : `The log says ${sentences.length} things${fresh ? ` since ${nameOf(c)} that it never said before` : ''}`
    }. ${quoted.join('. ')}${more > 0 ? `. And ${more} more` : ''}`,
    deployment: c?.deployment ?? null,
    worker: who.size === 1 ? ([...who][0] ?? null) : null,
  }
}
/** `#57`, for the id of a version. */
export const numbered = (p: LogPlace, id: string): string => {
  const n = p.deployments().find((d) => d.id === id)?.number
  return n ? `#${n}` : 'this version'
}
/** All of the time told is older than what iii cloud keeps. */
export const isGone = (p: LogPlace): boolean => between(p.window(), now()).to < now() - KEPT
export const worst = (all: readonly Sentence[]): readonly Sentence[] => {
  const fresh = all.filter((s) => s.state === 'new')
  return fresh.length ? fresh : all.filter((s) => s.state !== 'gone' && wrong(s.level))
}
