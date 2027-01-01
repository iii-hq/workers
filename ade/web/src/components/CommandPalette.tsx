/**
 * ⌘K — one keyboard surface over the whole console.
 *
 * The console's subject is the engine and whatever is attached to it, so that
 * is what this searches: connected workers, the functions they register, every
 * page the console can show, the open chats, and the console actions that have
 * no other home. Selecting a row navigates; nothing here mutates the engine.
 *
 * The inventory is read when the palette opens, not cached at boot: a worker
 * that just disconnected should stop being searchable, and one that just
 * arrived should appear without a reload.
 *
 * Two layouts, one component. On a pointer screen it is a centred card the
 * keyboard drives. On a phone it fills the visible viewport, opens from the
 * header's search affordance, and sizes itself around the software keyboard —
 * see `useKeyboardInset`.
 */

import {
  AppWindow,
  Box,
  Circle,
  File,
  MessageSquareText,
  Search,
  Settings,
  SquareChevronRight,
  SquareFunction,
  X,
  Zap,
} from '@iii-workers/icons'
import {
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogContent } from '@/components/shadcn/dialog'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
  InputGroupText,
} from '@/components/shadcn/input-group'
import {
  Item,
  ItemActions,
  ItemContent,
  ItemMedia,
} from '@/components/shadcn/item'
import { toggleVariants } from '@/components/shadcn/toggle'
import { Kbd } from '@/components/ui/Kbd'
import { KeyCombo } from '@/components/ui/KeyCombo'
import { KeyHint } from '@/components/ui/KeyHint'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useTypewriter } from '@/hooks/use-typewriter'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  bindingsFor,
  type KeybindingActionId,
  matchDigitIndex,
  matchesKeybinding,
} from '@/lib/keybindings/registry'
import { archiveRow, SHOW_ARCHIVE } from '@/lib/palette/chat-search'
import {
  type RegisteredPaletteSource,
  searchPaletteSources,
} from '@/lib/palette/providers'
import {
  loadRecents,
  type RecentEntry,
  recentOf,
  recordRecent,
} from '@/lib/palette/recents'
import {
  countKinds,
  type EngineSnapshot,
  filterEntries,
  groupEntries,
  KIND_LABEL,
  type MatchRange,
  matchRanges,
  type PaletteEntry,
  type PaletteKind,
  type PaletteLiveAnswer,
  type PaletteLiveSearch,
  parseQuery,
  readEngine,
} from '@/lib/palette/sources'
import { trackCommand } from '@/lib/telemetry'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

const FILTERS: Array<{ id: PaletteKind | 'all'; label: string }> = [
  { id: 'all', label: 'All' },
  { id: 'worker', label: 'Workers' },
  { id: 'function', label: 'Functions' },
  { id: 'page', label: 'Pages' },
  { id: 'chat', label: 'Chats' },
  { id: 'workspace', label: 'Workspaces' },
  { id: 'command', label: 'Commands' },
  { id: 'action', label: 'Actions' },
  { id: 'setting', label: 'Settings' },
  { id: 'file', label: 'Files' },
]

/** The footer's key hints, in the order they read. The chords come from the
 *  registry; only the wording is local. */
const HINTS: Array<{
  ids: KeybindingActionId[]
  label: string
  digitRange?: boolean
}> = [
  // Both arrows: one direction is not a hint about moving through a list.
  { ids: ['palette.previous', 'palette.next'], label: 'Navigate' },
  { ids: ['palette.cycleFilter'], label: 'Filter' },
  { ids: ['palette.pick'], label: 'Jump', digitRange: true },
]

/** What Enter does to the lit row, said in the footer the way Raycast names
 *  its primary action. */
const KIND_ACTION: Record<PaletteKind, string> = {
  worker: 'Open worker',
  function: 'Open function',
  page: 'Go to page',
  chat: 'Open chat',
  workspace: 'Switch workspace',
  command: 'Run command',
  action: 'Run action',
  setting: 'Open setting',
  file: 'Open file',
  item: 'Open',
}

/** Flat key caps: a hairline box, no fill and no shadow, so a row's
 *  shortcut reads as a label, not a button. */
const CAP =
  'h-5 min-w-5 rounded-sm border border-border bg-transparent px-1 font-inter text-meta font-medium text-muted-foreground shadow-none'

/** The filter row's chips: a quiet label that fills when chosen. Tab
 *  cycles them from the keyboard; the pointer picks one outright. */
const CHIP = cn(
  toggleVariants({ size: 'sm' }),
  'h-6 shrink-0 px-2 text-xs text-muted-foreground',
)

/** A row's title: 16px on a phone, 14px at a desk. */
const ROW_TITLE = 'truncate text-base text-foreground sm:text-sm'
/** The glyph's tile: a hairline square, so rows read as a column of
 *  objects rather than a ragged edge of bare icons. */
const TILE =
  'relative flex size-7 shrink-0 items-center justify-center rounded-md border transition-colors duration-[var(--motion-duration-control)]'
const TILE_IDLE = 'border-border bg-card text-muted-foreground'
/** The picked row's tile: the same neutral highlight a menu item takes
 *  (`bg-muted`, full ink), with the tile on the palette's own surface. */
const TILE_ON = 'border-border bg-popover text-foreground'

/** One glyph per kind, for rows that bring none of their own. They echo
 *  the rest of the app: a workspace is the tab strip's window, a command
 *  is the `>` that opens command mode. Category is carried by the glyph and
 *  the group header, not by colour: the only tint in the list is a worker's
 *  status dot, where colour means something. */
const KIND_ICON = {
  worker: Box,
  function: SquareFunction,
  page: AppWindow,
  chat: MessageSquareText,
  workspace: AppWindow,
  command: SquareChevronRight,
  action: Zap,
  setting: Settings,
  file: File,
  item: Circle,
} as const

/** A leading `>`, `/`, `#` or `@` becomes a chip in front of the caret, so
 *  the mode reads as a scope rather than as a stray character in the query. */
const MODE_LABEL: Record<string, string> = {
  '>': 'Commands',
  '/': 'Commands',
  '#': 'Files',
  '@': 'Chats',
}

/** The bare palette's placeholder types these in turn: what it searches,
 *  then each prefix, so the modes are learnt by watching. */
const PROMPTS = [
  'Search pages, chats and workers…',
  'Type > to run a command',
  'Type # to find a file',
  'Type @ to jump to a chat',
] as const

const SOURCE_DEBOUNCE_MS = 120
const SLOW_ANSWER_MS = 200
const EMPTY_SOURCES: readonly RegisteredPaletteSource[] = []

function placeholderFor(
  prefix: string | null,
  filter: PaletteKind | 'all',
): string {
  if (prefix === '#') return 'Search files…'
  if (prefix === '@') return 'Search chats…'
  if (prefix !== null) return 'Search commands…'
  const label = FILTERS.find((option) => option.id === filter)?.label
  return `Search ${label?.toLowerCase() ?? 'the ADE'}…`
}

function emptyText(
  searching: boolean,
  prefix: string | null,
  text: string,
  sourceCount: number,
): string {
  if (searching) return 'Searching…'
  if (prefix === '#' && sourceCount === 0)
    return 'No worker is providing files right now.'
  return text ? `No results for “${text}”` : 'Nothing here yet'
}

/** The key the quick-open digits ride on (⌃ on a Mac, Alt elsewhere, as
 *  `palette.pick` is bound). Holding it numbers the first nine rows. */
const PICK_MODIFIER = shortcutPlatform() === 'mac' ? 'Control' : 'Alt'

/**
 * The slice of the screen a phone keyboard leaves behind.
 *
 * iOS and Android pan the visual viewport rather than resizing the layout one,
 * so a `fixed` overlay measured in `vh` (or even `dvh`) keeps its full height
 * and puts its result rows under the keyboard. Reading `visualViewport` is the
 * only way to know what is actually on screen. Pointer layouts have no keyboard
 * to dodge, so above the `sm` breakpoint this stays null and the card keeps its
 * own sizing.
 */
function useKeyboardInset(active: boolean): CSSProperties | undefined {
  const [inset, setInset] = useState<{ top: number; height: number } | null>(
    null,
  )
  const pointer = useMediaQuery('(min-width: 640px)')

  useEffect(() => {
    if (!active || pointer || typeof window === 'undefined') {
      setInset(null)
      return
    }
    const viewport = window.visualViewport
    if (!viewport) return
    // `scroll` fires per frame while iOS pans a focused field; only a real
    // change should cost a render.
    const read = () =>
      setInset((previous) =>
        previous?.top === viewport.offsetTop &&
        previous?.height === viewport.height
          ? previous
          : { top: viewport.offsetTop, height: viewport.height },
      )
    read()
    // `resize` covers the keyboard opening and rotation; `scroll` covers the
    // pan that follows a focused field.
    viewport.addEventListener('resize', read)
    viewport.addEventListener('scroll', read)
    return () => {
      viewport.removeEventListener('resize', read)
      viewport.removeEventListener('scroll', read)
    }
  }, [active, pointer])

  if (!inset) return undefined
  return { top: inset.top, height: inset.height, bottom: 'auto' }
}

/** `worker::rest-of-id` reads better with the owner dimmed, the way the
 *  console's own function labels render it. */
function FunctionId({
  id,
  ranges,
}: {
  id: string
  ranges: readonly MatchRange[]
}) {
  const marker = id.indexOf('::')
  if (marker <= 0)
    return (
      <span className="max-w-[70%] shrink-0 truncate font-geist-mono text-body font-medium tracking-[-0.02em]">
        <Highlighted text={id} ranges={ranges} />
      </span>
    )
  const owner = id.slice(0, marker + 2)
  return (
    <span className="max-w-[70%] shrink-0 truncate font-geist-mono text-body font-medium tracking-[-0.02em]">
      <span className="text-ink-ghost">
        <Highlighted text={owner} ranges={ranges} />
      </span>
      <span className="text-foreground">
        <Highlighted
          text={id.slice(marker + 2)}
          ranges={ranges}
          offset={owner.length}
        />
      </span>
    </span>
  )
}

/** The query's letters in a label, in blue: you see why a row matched
 *  without reading it twice. `offset` places `text` inside a longer label
 *  the ranges were measured against. */
function Highlighted({
  text,
  ranges,
  offset = 0,
}: {
  text: string
  ranges: readonly MatchRange[]
  offset?: number
}) {
  if (ranges.length === 0) return text
  const parts: ReactNode[] = []
  let cursor = 0
  for (const [from, to] of ranges) {
    const start = Math.max(from - offset, cursor)
    const end = Math.min(to - offset, text.length)
    if (end <= start) continue
    if (start > cursor) parts.push(text.slice(cursor, start))
    parts.push(
      <mark key={start} className="bg-transparent font-medium text-foreground">
        {text.slice(start, end)}
      </mark>,
    )
    cursor = end
  }
  if (cursor < text.length) parts.push(text.slice(cursor))
  return parts
}

/** connected is the healthy state; `available` is a built-in that has no
 *  process to connect. Anything else is worth noticing. */
function statusTone(status: string): string {
  if (status.startsWith('connected')) return 'bg-ok'
  if (status.startsWith('available')) return 'bg-accent'
  return 'bg-warn'
}

export interface CommandPaletteProps {
  open: boolean
  onClose: () => void
  /** Rows the console can build without the engine: pages, chats, actions. */
  localEntries: PaletteEntry[]
  registryNotice?: ReactNode
  /** Where a worker row goes when chosen, by worker name. */
  onOpenWorker: (name: string) => void
  /** Where a function row goes when chosen (its worker's row). */
  onOpenFunction: (functionId: string, worker: string) => void
  /** Seam for the gallery, which has no engine to read. Must be a stable
   *  reference: the palette re-reads whenever it changes. */
  readInventory?: () => Promise<EngineSnapshot>
  /** Live sources (files and the like) answering the query as it is typed. */
  sources?: readonly RegisteredPaletteSource[]
  /** The active chat's working directory, handed to sources. */
  workingDir?: string | null
  /** The active chat session, handed to sources. */
  conversationId?: string | null
  /** Text to open with; `#` lands in file mode. Read once per opening. */
  initialQuery?: string
  /** First-party rows found on the server as you type (chats by what was
   *  said in them). Must be a stable reference. */
  liveSearch?: PaletteLiveSearch
}

/** Shortest query the live search is asked for: one letter matches half
 *  of every transcript. */
const LIVE_SEARCH_MIN = 2
const NO_LIVE_ANSWER: PaletteLiveAnswer & { text: string } = {
  text: '',
  entries: [],
  unread: 0,
}

/** How long nobody types before a screen reader hears what is missing: each
 *  letter is a query of its own, with an answer of its own. */
const QUIET_MS = 1_000

/** Matching chats that could not be loaded, and what could not be searched:
 *  "No results" alone would say that there are none. */
function UnreadChats({ count, missed }: { count: number; missed?: string }) {
  const unread =
    count === 1
      ? 'Couldn’t load a matching chat.'
      : `Couldn’t load ${count} matching chats.`
  const text = [count > 0 ? unread : '', missed ?? ''].filter(Boolean).join(' ')
  const [heard, setHeard] = useState('')
  useEffect(() => {
    // Emptied at once, or the same words for the next query are no news.
    if (!text) {
      setHeard('')
      return
    }
    const timer = window.setTimeout(() => setHeard(text), QUIET_MS)
    return () => window.clearTimeout(timer)
  }, [text])
  return (
    <>
      <span role="status" className="sr-only">
        {heard}
      </span>
      {text ? (
        <p
          aria-hidden
          data-unread-chats
          className="shrink-0 px-4 pt-2 text-xs text-muted-foreground"
        >
          {text}
        </p>
      ) : null}
    </>
  )
}

export function CommandPalette({
  open,
  onClose,
  localEntries,
  registryNotice,
  onOpenWorker,
  onOpenFunction,
  readInventory = readEngine,
  sources = EMPTY_SOURCES,
  workingDir = null,
  conversationId = null,
  initialQuery = '',
  liveSearch,
}: CommandPaletteProps) {
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<PaletteKind | 'all'>('all')
  const [active, setActive] = useState(0)
  // The lit row's id: see `select` and `restart` below.
  const activeIdRef = useRef<string | null>(null)
  const litIdRef = useRef<string | null>(null)
  const [engineEntries, setEngineEntries] = useState<PaletteEntry[]>([])
  const [engineError, setEngineError] = useState<string | null>(null)
  const [sourceEntries, setSourceEntries] = useState<PaletteEntry[]>([])
  // Live rows remember the query they answered: rows for "alpha" must not
  // stand in the list once the query reads "beta".
  const [liveAnswer, setLiveAnswer] = useState(NO_LIVE_ANSWER)
  /** How many archived chats the person just had shown; said to who can't see it. */
  const [archiveShown, setArchiveShown] = useState(0)
  const [searching, setSearching] = useState(false)
  const [recents, setRecents] = useState<RecentEntry[]>([])
  const [numbering, setNumbering] = useState(false)
  const inputRef = useRef<HTMLInputElement>(null)
  const noticeRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const viewportStyle = useKeyboardInset(open)
  const platform = shortcutPlatform()
  const mode = MODE_LABEL[query[0] ?? ''] ? query[0] : null
  const typed = mode ? query.slice(1) : query
  const prompt = useTypewriter(
    PROMPTS,
    open && query === '' && filter === 'all',
  )

  // The digits only show while their modifier is down; letting go anywhere
  // (or leaving the window with it held) puts the row tags back.
  useEffect(() => {
    if (!open) return
    const release = (event: globalThis.KeyboardEvent) => {
      if (event.key === PICK_MODIFIER) setNumbering(false)
    }
    const reset = () => setNumbering(false)
    window.addEventListener('keyup', release)
    window.addEventListener('blur', reset)
    return () => {
      window.removeEventListener('keyup', release)
      window.removeEventListener('blur', reset)
      setNumbering(false)
    }
  }, [open])

  // Reset per opening: a palette that reopens on the last query is a palette
  // you have to clear before you can use it. Closing returns focus to whatever
  // had it — the palette can be opened from anywhere, so it must not strand
  // the caret when it goes away.
  useEffect(() => {
    if (!open) return
    const opener = document.activeElement as HTMLElement | null
    setLiveAnswer(NO_LIVE_ANSWER)
    setArchiveShown(0)
    setQuery(initialQuery)
    setFilter('all')
    activeIdRef.current = null
    setActive(0)
    setRecents(loadRecents())
    inputRef.current?.focus()
    return () => {
      if (opener?.isConnected) opener.focus()
    }
  }, [open, initialQuery])

  const parsed = useMemo(() => parseQuery(query, filter), [query, filter])
  // Sources answer as you type, one query at a time: a new keystroke aborts
  // the last ask, and a slow answer to an old query is dropped.
  useEffect(() => {
    if (!open) return
    const controller = new AbortController()
    const timer = window.setTimeout(() => {
      // The live search runs whatever the mode, so the Chats chip can count
      // what the messages matched even while another filter is on.
      const askLive =
        liveSearch !== undefined && parsed.text.length >= LIVE_SEARCH_MIN
      if (sources.length === 0 && !askLive) {
        setSourceEntries([])
        setLiveAnswer(NO_LIVE_ANSWER)
        setSearching(false)
        return
      }
      // The indicator waits for a slow answer: a label that flashes for a
      // fast one makes the palette feel slower than it is.
      const slow = window.setTimeout(() => setSearching(true), SLOW_ANSWER_MS)
      controller.signal.addEventListener('abort', () =>
        window.clearTimeout(slow),
      )
      // Each search publishes the moment it answers: `#` file rows never
      // wait on a chat search the mode does not even show. The indicator
      // clears when the last one is in.
      let pending = 2
      const settle = () => {
        pending -= 1
        if (pending > 0 || controller.signal.aborted) return
        window.clearTimeout(slow)
        setSearching(false)
      }
      const text = parsed.text
      const fromSources =
        sources.length === 0
          ? Promise.resolve([])
          : searchPaletteSources(sources, {
              text,
              prefix: parsed.prefix,
              kinds: parsed.kinds,
              bare: parsed.bare,
              workingDir,
              conversationId,
              signal: controller.signal,
            })
      void fromSources
        .then((entries) => {
          if (!controller.signal.aborted) setSourceEntries(entries)
        })
        .catch(() => {})
        .finally(settle)
      // A live search that fails leaves the local rows standing.
      let some = false
      const show = (answer: PaletteLiveAnswer) => {
        if (controller.signal.aborted) return
        // Rows come in between: Enter still opens the one that was lit.
        if (some) activeIdRef.current ??= litIdRef.current
        some = answer.entries.length > 0
        setLiveAnswer({ text, ...answer })
      }
      const fromLive: ReturnType<PaletteLiveSearch> = askLive
        ? liveSearch({
            text,
            signal: controller.signal,
            onRows: (entries) => show({ entries, unread: 0 }),
          })
        : Promise.resolve(NO_LIVE_ANSWER)
      void fromLive
        .then(async ({ more, ...first }) => {
          show(first)
          // Without it the rows above stand as they are.
          const rest = await more?.catch(() => null)
          if (!rest) return
          const unread = first.unread + rest.unread
          const expand = () => {
            activeIdRef.current = rest.entries[0]?.id ?? null
            setArchiveShown(rest.entries.length)
            setLiveAnswer({
              text,
              entries: [...first.entries, ...rest.entries],
              unread,
            })
            inputRef.current?.focus()
          }
          show({
            entries: rest.entries.length
              ? [
                  ...first.entries,
                  archiveRow(rest.entries.length, expand, rest.capped),
                ]
              : first.entries,
            unread,
            missed: rest.missed,
          })
        })
        .catch(() => {
          if (!controller.signal.aborted) setLiveAnswer(NO_LIVE_ANSWER)
        })
        .finally(settle)
    }, SOURCE_DEBOUNCE_MS)
    return () => {
      window.clearTimeout(timer)
      controller.abort()
      setSearching(false)
    }
  }, [open, sources, liveSearch, parsed, workingDir, conversationId])

  useEffect(() => {
    if (!open) return
    let cancelled = false
    // Drop the previous opening's inventory first: a worker that disconnected
    // since must not stay searchable while the new read is in flight, and must
    // not survive a read that fails.
    setEngineEntries([])
    setEngineError(null)
    void readInventory().then((snapshot) => {
      if (cancelled) return
      setEngineError(snapshot.error)
      const workers: PaletteEntry[] = snapshot.workers.map((worker) => ({
        id: `worker:${worker.name}`,
        kind: 'worker',
        title: worker.name,
        detail: `${worker.functionCount} function${worker.functionCount === 1 ? '' : 's'}`,
        // The dot already says connected; words only for anything else.
        meta: [
          worker.status.startsWith('connected') ? '' : worker.status,
          worker.version ? `v${worker.version}` : '',
        ]
          .filter(Boolean)
          .join(' · '),
        metaMono: true,
        keywords: [worker.status],
        run: () => onOpenWorker(worker.name),
      }))
      const functions: PaletteEntry[] = snapshot.functions.map((fn) => ({
        id: `function:${fn.id}`,
        kind: 'function',
        title: fn.id,
        detail: fn.description,
        meta: fn.worker,
        metaMono: true,
        keywords: fn.worker ? [fn.worker] : undefined,
        run: () => onOpenFunction(fn.id, fn.worker),
      }))
      setEngineEntries([...workers, ...functions])
    })
    return () => {
      cancelled = true
    }
  }, [open, onOpenWorker, onOpenFunction, readInventory])

  // A live row replaces the local row with its id (a chat found by its
  // messages carries the snippet the title-only row lacks). Live rows only
  // stand for the query they answered: a cleared query drops them.
  // Only the answer to the query on screen counts; while the next one is
  // in flight, the local title matches stand alone.
  const answered =
    parsed.text.length >= LIVE_SEARCH_MIN && liveAnswer.text === parsed.text
      ? liveAnswer
      : NO_LIVE_ANSWER
  // A chat may get its name while its row is on screen: the console's own row
  // has it, and the ranges only fit the title they were measured on.
  const live = useMemo(() => {
    const titles = new Map(localEntries.map(({ id, title }) => [id, title]))
    return answered.entries.map((entry) => {
      const title = titles.get(entry.id) ?? entry.title
      return title === entry.title
        ? entry
        : { ...entry, title, titleRanges: undefined }
    })
  }, [answered, localEntries])
  const chatsAnswered =
    !parsed.kinds || parsed.kinds.has('chat') ? answered : NO_LIVE_ANSWER
  const liveIds = useMemo(() => new Set(live.map((entry) => entry.id)), [live])
  const searchable = useMemo(
    () =>
      [...localEntries, ...engineEntries].filter(
        (entry) => !liveIds.has(entry.id),
      ),
    [localEntries, engineEntries, liveIds],
  )
  const results = useMemo(
    () => [
      ...filterEntries(searchable, parsed.text, parsed.kinds),
      // Live and source rows are already their search's answer to the query.
      ...live.filter((entry) => !parsed.kinds || parsed.kinds.has(entry.kind)),
      ...sourceEntries,
    ],
    [searchable, live, sourceEntries, parsed],
  )
  // Recents recall whatever was last chosen — a command included — even
  // though the bare palette only searches navigation.
  const recentRows = useMemo(
    () =>
      parsed.text === '' && parsed.prefix === null && filter === 'all'
        ? recentOf([...localEntries, ...engineEntries], recents)
        : [],
    [localEntries, engineEntries, recents, parsed, filter],
  )
  // A typed query's top row leads on its own when the fixed group order
  // would put a weaker group above it.
  const best = parsed.text ? (results[0] ?? null) : null
  const groups = useMemo(
    () => groupEntries(results, recentRows, best),
    [results, recentRows, best],
  )
  // While typing, each chip says how many rows of its kind match — the
  // functions behind their chip included — so a match the current scope
  // hides is one Tab away, not invisible.
  const counts = useMemo(() => {
    if (!parsed.text || mode) return null
    const tally = countKinds(searchable, parsed.text)
    for (const entry of [...live, ...sourceEntries]) {
      // It stands for chats that aren't shown yet, and is none itself.
      if (entry.id === SHOW_ARCHIVE) continue
      tally.set(entry.kind, (tally.get(entry.kind) ?? 0) + 1)
    }
    return tally
  }, [searchable, live, sourceEntries, parsed, mode])
  // Kinds with matches the current scope does not show, in chip order.
  const hidden = FILTERS.flatMap(({ id }): Array<[PaletteKind, number]> => {
    if (id === 'all' || parsed.kinds?.has(id)) return []
    const count = counts?.get(id) ?? 0
    return count > 0 ? [[id, count]] : []
  })
  const flat = useMemo(() => groups.flatMap(([, entries]) => entries), [groups])

  // Rows arrive on their own schedule (sources answer late, the engine
  // inventory lands), so the highlight follows the row, not its position:
  // Enter always runs what was lit a moment ago.
  const select = (index: number) => {
    activeIdRef.current = flat[index]?.id ?? null
    setActive(index)
  }
  // A new query or scope starts over on its best match: without dropping the
  // remembered row, the effect below put the old pick back whenever it still
  // matched, so typing never moved the highlight to what you were typing.
  const restart = () => {
    setArchiveShown(0)
    activeIdRef.current = null
    setActive(0)
  }
  useEffect(() => {
    const at = flat.findIndex((entry) => entry.id === activeIdRef.current)
    setActive((current) =>
      at !== -1 ? at : current < flat.length ? current : 0,
    )
  }, [flat])

  useEffect(() => {
    litIdRef.current = flat[active]?.id ?? null
  }, [flat, active])

  if (!open) return null

  const choose = (entry: PaletteEntry | undefined) => {
    if (!entry) return
    if (entry.id === SHOW_ARCHIVE) return entry.run()
    // A source row is one answer to one query; it has no place in recents.
    if (!entry.id.startsWith('source:')) recordRecent(entry.id)
    onClose()
    trackCommand(entry)
    entry.run()
  }

  // Arrow keys walk past the visible window, so the row has to be dragged back
  // into view. Only a keyboard move scrolls: pointing at a row already means
  // you can see it, and scrolling under the cursor moves the target.
  const move = (step: number) => {
    if (!flat.length) return
    const next = (active + step + flat.length) % flat.length
    select(next)
    listRef.current
      ?.querySelector(`[data-palette-index="${next}"]`)
      ?.scrollIntoView({ block: 'nearest' })
  }

  // The palette's own keys live in the registry too, under the `palette`
  // scope: documented in the shortcut overlay, dispatched here, because only
  // one of us is listening at a time.
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // These keys are the input method's. Safari ends the composition before
    // the Enter that finishes it, and marks that one with keyCode 229 only.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return
    if (event.key === PICK_MODIFIER && !event.repeat) {
      setNumbering(true)
    }
    if (matchesKeybinding('palette.close', event, platform)) {
      event.preventDefault()
      onClose()
      return
    }
    if (noticeRef.current?.contains(event.target as Node)) {
      if (event.key === 'Tab') {
        event.preventDefault()
        setFilter(event.shiftKey ? FILTERS[FILTERS.length - 1].id : 'all')
        restart()
        inputRef.current?.focus()
      }
      return
    }
    const picked = matchDigitIndex('palette.pick', event, platform)
    if (picked !== null) {
      event.preventDefault()
      choose(flat[picked])
      return
    }
    if (matchesKeybinding('palette.next', event, platform)) {
      event.preventDefault()
      move(1)
      return
    }
    if (matchesKeybinding('palette.previous', event, platform)) {
      event.preventDefault()
      move(-1)
      return
    }
    if (matchesKeybinding('palette.cycleFilter', event, platform)) {
      event.preventDefault()
      const step = event.shiftKey ? -1 : 1
      const index = FILTERS.findIndex((option) => option.id === filter)
      const searchButton =
        noticeRef.current?.querySelector<HTMLButtonElement>('button:enabled')
      if (
        searchButton &&
        ((index === 0 && step < 0) ||
          (index === FILTERS.length - 1 && step > 0))
      ) {
        setFilter('all')
        restart()
        searchButton.focus()
        return
      }
      const next = (index + step + FILTERS.length) % FILTERS.length
      setFilter(FILTERS[next].id)
      restart()
      return
    }
    if (matchesKeybinding('palette.choose', event, platform)) {
      event.preventDefault()
      choose(flat[active])
      return
    }
    // Backspace in an empty field peels off one layer of scope: the mode
    // chip first, then the filter, so getting back to "everything" never
    // needs the mouse.
    if (
      event.key === 'Backspace' &&
      typed === '' &&
      event.target === inputRef.current
    ) {
      if (mode) {
        event.preventDefault()
        setQuery('')
        restart()
      } else if (filter !== 'all') {
        event.preventDefault()
        setFilter('all')
        restart()
      }
    }
  }

  let cursor = -1
  const lit = flat[active]
  // The chip in front of the caret is a typed prefix; a Tab filter shows in
  // the filter row instead, so the two never say the same thing twice.
  const scope = mode ? { glyph: mode, label: MODE_LABEL[mode] } : null
  const scoped = mode !== null || filter !== 'all'

  // Tab cycles the chips; the pointer picks one, then the caret goes back
  // to the field so the next keystroke still searches.
  const pickFilter = (id: PaletteKind | 'all') => {
    setFilter(id)
    restart()
    inputRef.current?.focus()
  }

  // The shared Dialog: its scrim (no blur over the page), focus trap,
  // Escape and scroll lock; the card keeps only the palette's own layout.
  // The palette already restores its opener. A second restore can focus the
  // pane's first button and cancel the page command before its first frame.
  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next) onClose()
      }}
    >
      <DialogContent
        finalFocus={false}
        showCloseButton={false}
        aria-label="Command palette"
        style={viewportStyle}
        variant="palette"
        onKeyDown={onKeyDown}
      >
        {/* The field: a magnifier, the mode chip when a prefix is typed, the
 query, and on a phone the close button. */}
        {/* The field's focus ring is off (the whole card is the field): left
            on, the 3px ring was clipped to a heavy grey bar under the input. */}
        <InputGroup className="h-14 shrink-0 rounded-none border-0 border-b border-border bg-transparent pr-1 pl-4 shadow-none! has-[[data-slot=input-group-control]:focus-visible]:border-border has-[[data-slot=input-group-control]:focus-visible]:ring-0 sm:pr-4 dark:bg-transparent">
          <InputGroupAddon className="pl-0">
            <Search aria-hidden className="text-ink-ghost" />
            {scope ? (
              <InputGroupText className="h-6 rounded-md bg-muted px-1.5 text-xs font-medium">
                {scope.glyph ? (
                  <span className="text-ink-ghost">{scope.glyph}</span>
                ) : null}
                {scope.label}
              </InputGroupText>
            ) : null}
          </InputGroupAddon>
          <div className="relative min-w-0 flex-1">
            <InputGroupInput
              ref={inputRef}
              value={typed}
              onChange={(event) => {
                const next = event.target.value
                // A prefix typed (or pasted) while a chip already shows
                // replaces the chip, as it would in an empty field: never
                // `>` + `>focus`, a query nothing matches.
                const swapsMode = mode !== null && next[0] in MODE_LABEL
                setLiveAnswer(NO_LIVE_ANSWER)
                setQuery(swapsMode ? next : (mode ?? '') + next)
                restart()
              }}
              aria-label="Search the ADE"
              aria-describedby="command-palette-prompt"
              // Under 16px iOS Safari zooms the page on focus, which strands a
              // fixed overlay off screen. Worker and function ids are not prose,
              // so autocorrect and the automatic leading capital both mangle them.
              className="h-14 pr-0 pl-2.5 text-base text-foreground caret-foreground md:text-base"
              inputMode="search"
              enterKeyHint="go"
              autoCapitalize="none"
              autoCorrect="off"
              autoComplete="off"
              spellCheck={false}
            />
            {/* The placeholder is drawn, not native, so it can type itself;
 screen readers get it once, through the description. */}
            {typed === '' ? (
              <span
                id="command-palette-prompt"
                className="pointer-events-none absolute inset-y-0 left-2.5 flex max-w-full items-center truncate text-base text-ink-ghost"
              >
                {scoped ? placeholderFor(mode, filter) : prompt || '\u00a0'}
              </span>
            ) : null}
          </div>
          {/* Escape, spelled where a pointer can see it; a phone has no Escape
 and gets a real close button instead. */}
          <InputGroupAddon align="inline-end" className="pr-0">
            <Kbd
              aria-hidden
              className={`${CAP} hidden shrink-0 pointer-fine:inline-flex`}
            >
              esc
            </Kbd>
            <InputGroupButton
              size="icon-sm"
              onClick={onClose}
              aria-label="Close search"
              className="size-12 text-muted-foreground hover:text-foreground sm:hidden"
            >
              <X className="size-5" aria-hidden />
            </InputGroupButton>
          </InputGroupAddon>
        </InputGroup>

        {/* The filter row: every kind the palette can narrow to, so the
 scopes are discoverable before Tab is pressed. A typed prefix is
 a scope of its own and takes the row away. */}
        {!mode ? (
          <div
            role="radiogroup"
            aria-label="Filter results"
            className="flex shrink-0 items-center gap-1 overflow-x-auto border-b border-border px-3 py-2 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
          >
            {FILTERS.map((option) => {
              const on = option.id === filter
              const count =
                counts && option.id !== 'all'
                  ? (counts.get(option.id) ?? 0)
                  : null
              return (
                <Pressable
                  key={option.id}
                  role="radio"
                  aria-checked={on}
                  tabIndex={-1}
                  onClick={() => pickFilter(option.id)}
                  data-state={on ? 'on' : 'off'}
                  className={cn(CHIP, count === 0 && !on && 'opacity-50')}
                >
                  {option.label}
                  {count ? (
                    <span
                      className={`ml-1.5 font-geist-mono text-meta tabular-nums ${
                        on ? 'text-foreground' : 'text-ink-ghost'
                      }`}
                    >
                      {count > 99 ? '99+' : count}
                    </span>
                  ) : null}
                </Pressable>
              )
            })}
          </div>
        ) : null}

        {registryNotice ? (
          <div ref={noticeRef} onClickCapture={() => inputRef.current?.focus()}>
            {registryNotice}
          </div>
        ) : null}
        <span role="status" className="sr-only" data-archive-shown="">
          {archiveShown === 0
            ? ''
            : archiveShown === 1
              ? '1 archived chat shown. Enter opens it.'
              : `${archiveShown} archived chats shown. Enter opens the first.`}
        </span>
        <UnreadChats
          count={chatsAnswered.unread}
          missed={chatsAnswered.missed}
        />
        <div
          ref={listRef}
          className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-1.5"
        >
          {engineError ? (
            <p className="px-2.5 py-1.5 text-xs text-warn-strong">
              Engine inventory unavailable: {engineError}
            </p>
          ) : null}
          {flat.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center px-4 pb-6 text-center">
              <p className="text-sm text-muted-foreground">
                {emptyText(
                  searching,
                  parsed.prefix,
                  parsed.text,
                  sources.length,
                )}
              </p>
              {!searching && hidden.length > 0 ? (
                // Matches the scope hides (functions sit behind their chip)
                // are offered outright rather than left for Tab to find.
                <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
                  {hidden.map(([kind, count]) => (
                    <Button
                      key={kind}
                      variant="hairline"
                      tabIndex={-1}
                      onClick={() => pickFilter(kind)}
                    >
                      Show {count}{' '}
                      {FILTERS.find(
                        (option) => option.id === kind,
                      )?.label.toLowerCase()}
                    </Button>
                  ))}
                </div>
              ) : !searching && !mode ? (
                <p className="mt-2 flex items-center justify-center gap-1.5 text-xs text-muted-foreground">
                  Try
                  <Kbd className={`${CAP} font-mono`}>&gt;</Kbd>
                  for commands or
                  <Kbd className={`${CAP} font-mono`}>#</Kbd>
                  for files
                </p>
              ) : null}
            </div>
          ) : (
            groups.map(([kind, entries]) => (
              <div key={kind} className="pb-1">
                <p className="px-2.5 pt-2.5 pb-1 text-xs font-medium text-muted-foreground">
                  {KIND_LABEL[kind]}
                </p>
                {entries.map((entry) => {
                  cursor += 1
                  const index = cursor
                  // A recent row keeps its own glyph; the group header
                  // already says it is recent.
                  const Icon = entry.icon ?? KIND_ICON[entry.kind]
                  const selected = index === active
                  const digit = numbering && index < 9 ? index + 1 : null
                  const titleRanges =
                    entry.titleRanges ??
                    matchRanges(entry.title, parsed.text, entry.kind)
                  return (
                    <Item
                      key={entry.id}
                      render={<Pressable />}
                      tabIndex={-1}
                      data-palette-index={index}
                      data-selected={selected || undefined}
                      onMouseMove={() => {
                        if (!selected) select(index)
                      }}
                      onClick={() => choose(entry)}
                      className={cn(
                        'min-h-12 scroll-my-1.5 gap-3 px-2.5 py-0 text-left transition-none sm:min-h-10',
                        // One highlight only: the pointer moves the pick
                        // (onMouseMove above), so a row never paints its own
                        // hover beside the keyboard's pick.
                        selected && 'bg-surface-hover',
                      )}
                    >
                      <ItemMedia
                        aria-hidden
                        className={`${TILE} ${selected ? TILE_ON : TILE_IDLE}`}
                      >
                        {entry.media ?? <Icon className="size-4" />}
                        {/* A worker's status rides its tile, so the name
 reads uninterrupted. */}
                        {entry.kind === 'worker' && entry.keywords?.[0] ? (
                          <span
                            className={`absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ${
                              selected ? 'ring-popover ' : 'ring-card '
                            } ${statusTone(entry.keywords[0])}`}
                          />
                        ) : null}
                      </ItemMedia>
                      {entry.snippet ? (
                        // Found by what it says: the title, and under it the
                        // line that matched, so the row explains itself. The
                        // margin keeps rows further apart than a row's own
                        // two lines, so a snippet never reads as the next
                        // row's.
                        <ItemContent className="my-2 min-w-0 flex-1">
                          <span className={ROW_TITLE}>
                            <Highlighted
                              text={entry.title}
                              ranges={titleRanges}
                            />
                          </span>
                          <span className="truncate text-sm text-ink-faint">
                            <Highlighted
                              text={entry.snippet.text}
                              ranges={entry.snippet.ranges}
                            />
                          </span>
                        </ItemContent>
                      ) : (
                        <ItemContent className="min-w-0 flex-1 flex-row items-baseline gap-2">
                          {entry.kind === 'function' ? (
                            <FunctionId id={entry.title} ranges={titleRanges} />
                          ) : (
                            <span
                              className={`max-w-[70%] shrink-0 ${entry.id === SHOW_ARCHIVE ? 'truncate text-sm text-muted-foreground' : ROW_TITLE} ${
                                entry.kind === 'worker'
                                  ? 'font-geist-mono font-medium tracking-[-0.02em] sm:text-body'
                                  : ''
                              }`}
                            >
                              <Highlighted
                                text={entry.title}
                                ranges={titleRanges}
                              />
                            </span>
                          )}
                          {entry.detail ? (
                            <span className="min-w-0 truncate text-sm text-ink-ghost">
                              <Highlighted
                                text={entry.detail}
                                ranges={matchRanges(entry.detail, parsed.text)}
                              />
                            </span>
                          ) : null}
                        </ItemContent>
                      )}
                      {/* The right-hand tag is the first thing to give up when
 the row has to fit a phone. Holding the pick key swaps it for
 the row's number. */}
                      {/* Capped at 40% of the row (a percentage of the row,
 not of this slot's own content width, which made the label's own
 40% cap circular and cut "Chat" to "C…"). A chord never shrinks;
 a long label truncates. */}
                      <ItemActions className="min-w-0 max-w-[40%] shrink-0">
                        {digit !== null ? (
                          <Kbd
                            className={`${CAP} hidden shrink-0 text-foreground sm:inline-flex `}
                          >
                            {digit}
                          </Kbd>
                        ) : entry.shortcut ? (
                          <KeyHint
                            binding={entry.shortcut}
                            platform={platform}
                            tone={selected ? 'pick' : 'outline'}
                            className="hidden shrink-0 sm:inline-flex"
                          />
                        ) : entry.meta ? (
                          <span
                            className={`hidden min-w-0 truncate text-ink-ghost tabular-nums sm:block ${
                              entry.metaMono
                                ? 'font-geist-mono text-xs tracking-[-0.01em]'
                                : 'text-xs'
                            }`}
                          >
                            {entry.meta}
                          </span>
                        ) : null}
                      </ItemActions>
                    </Item>
                  )
                })}
              </div>
            ))
          )}
        </div>
        {/* Key hints are noise on a surface with no keys to press. */}
        <div className="hidden h-10 shrink-0 items-center gap-4 border-t border-border bg-muted/80 px-4 text-xs text-muted-foreground sm:flex">
          {HINTS.map((hint) => (
            <span key={hint.label} className="flex items-center gap-1.5">
              <span className="flex items-center gap-0.5">
                {hint.ids.map((id) => (
                  <KeyCombo
                    key={id}
                    binding={bindingsFor(id, platform)[0]}
                    platform={platform}
                    digitRange={hint.digitRange}
                    capClassName={CAP}
                  />
                ))}
              </span>
              {hint.label}
            </span>
          ))}
          {/* Raycast's corner: what Enter does to the lit row, by name. */}
          <span className="ml-auto flex items-center gap-2 font-medium text-foreground">
            {searching ? (
              <span className="font-normal text-ink-ghost">Searching…</span>
            ) : null}
            {lit
              ? lit.id === SHOW_ARCHIVE
                ? 'Show'
                : KIND_ACTION[lit.kind]
              : null}
            {lit ? (
              <KeyCombo
                binding={bindingsFor('palette.choose', platform)[0]}
                platform={platform}
                capClassName={CAP}
              />
            ) : null}
          </span>
        </div>
      </DialogContent>
    </Dialog>
  )
}
