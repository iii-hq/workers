import { useMemo, useSyncExternalStore } from 'react'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  CONTEXT_PANEL_GROUPS,
  isExtContextSectionOffAtFirst,
  useExtContextSections,
} from '@/lib/ui-slots'

/** The Context panel's own groups, in their default order. */
export const CONTEXT_GROUPS = CONTEXT_PANEL_GROUPS
export type ContextGroup = (typeof CONTEXT_GROUPS)[number]

const GROUP_LABELS: Record<ContextGroup, string> = {
  checklists: 'Checklists',
  sidechats: 'Sidechats',
  // Every session this conversation opened, of its own harness or another
  // (chat harnesses D8); the id stays `subagents` for the saved layout.
  subagents: 'Agents',
  prs: 'Pull requests and issues',
  links: 'Links',
  attachments: 'Attachments',
  images: 'Images',
  tracking: 'Tracking',
  project: 'Project',
  changes: 'Changes',
  tickets: 'Tickets',
  observers: 'Observers',
  limits: 'Limits',
  context: 'Context window',
}

/** Shown only once somebody asks for them. */
const OFF_AT_FIRST: readonly string[] = [
  'limits',
  'context',
] satisfies ContextGroup[]

/** The place of a group that isn't its index: right after the last one. */
const RANKS: Partial<Record<ContextGroup, number>> = {
  limits: 1110,
  context: 1120,
}

/** The rows of the Project section: each shows or hides by itself. */
export const PROJECT_ITEMS = [
  { id: 'project:folder', label: 'Folder' },
  { id: 'project:branch', label: 'Branch' },
  { id: 'project:changes', label: 'Changed files' },
  { id: 'project:create-pr', label: 'Create pull request' },
] as const
export type ProjectItemId = (typeof PROJECT_ITEMS)[number]['id']

/** The worker named beside a section's title, unless it reads the same. */
export function sectionSource(section: {
  scope: string
  title: string
}): string | undefined {
  return section.scope.toLowerCase() === section.title.toLowerCase()
    ? undefined
    : section.scope
}

/** Where a worker's section lands when it asks for no place. */
const WORKER_DEFAULT_ORDER = 1000

/** A section of the panel: one of its own groups or a worker's. */
export interface ContextSectionInfo {
  id: string
  label: string
  /** The worker that adds it; none for the panel's own groups. */
  source?: string
  /** Its rows that can be hidden one by one. */
  items?: readonly { id: string; label: string }[]
}

/** The ids this browser kept for a group before it was renamed or split. */
const RENAMED_GROUPS: Readonly<Record<string, readonly ContextGroup[]>> = {
  triggers: ['observers'],
  // Assets became Attachments and Images (chat-projects D11).
  assets: ['attachments', 'images'],
}

/** A list of ids kept in this browser, for every chat. */
function idListStore(key: string) {
  let value: readonly string[] | null = null
  const listeners = new Set<() => void>()
  const read = (): readonly string[] => {
    if (value) return value
    try {
      const stored: unknown = JSON.parse(localStorage.getItem(key) ?? '[]')
      value = Array.isArray(stored)
        ? stored
            .filter((id): id is string => typeof id === 'string')
            .flatMap((id) => RENAMED_GROUPS[id] ?? [id])
        : []
    } catch {
      value = []
    }
    return value
  }
  const emit = () => {
    for (const listener of listeners) listener()
  }
  // Another tab of this browser wrote it (`key` is null when it cleared all).
  const onStorage = (event: StorageEvent) => {
    if (event.key !== key && event.key !== null) return
    value = null
    emit()
  }
  let following = false
  return {
    read,
    write(next: readonly string[]) {
      value = next
      try {
        localStorage.setItem(key, JSON.stringify(next))
      } catch {
        // Kept for this page only.
      }
      emit()
    },
    subscribe(listener: () => void) {
      if (!following) window.addEventListener('storage', onStorage)
      following = true
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    reset() {
      value = null
    },
  }
}

const folded = idListStore('iii-context-collapsed')
const order = idListStore('iii-context-order')
const hidden = idListStore('iii-context-hidden')
/** Those off at first that the person turned on. */
const turnedOn = idListStore('iii-context-shown')

function useIds(store: ReturnType<typeof idListStore>): ReadonlySet<string> {
  const list = useSyncExternalStore(store.subscribe, store.read, store.read)
  return useMemo(() => new Set(list), [list])
}

export function useFoldedGroups(): ReadonlySet<string> {
  return useIds(folded)
}

export function useHiddenSections(): ReadonlySet<string> {
  const off = useIds(hidden)
  const on = useIds(turnedOn)
  const workers = useExtContextSections()
  return useMemo(() => {
    const asked = [
      ...OFF_AT_FIRST,
      ...workers.flatMap(({ id, offAtFirst }) => (offAtFirst ? [id] : [])),
    ]
    return new Set([...off, ...asked.filter((id) => !on.has(id))])
  }, [off, on, workers])
}

export function toggleGroup(id: string) {
  const next = folded.read().filter((x) => x !== id)
  folded.write(next.length < folded.read().length ? next : [...next, id])
}

/** Bring a section into view: unhidden and unfolded. */
export function revealGroup(id: string) {
  folded.write(folded.read().filter((x) => x !== id))
  setSectionHidden(id, false)
}

/** Fold every section in `ids`, or unfold them all; others keep their state. */
export function foldAllGroups(fold: boolean, ids: readonly string[]) {
  const others = folded.read().filter((id) => !ids.includes(id))
  folded.write(fold ? [...others, ...ids] : others)
}

export function allGroupsFolded(
  set: ReadonlySet<string>,
  ids: readonly string[],
): boolean {
  return ids.every((id) => set.has(id))
}

export function setSectionHidden(id: string, hide: boolean) {
  const store =
    OFF_AT_FIRST.includes(id) || isExtContextSectionOffAtFirst(id)
      ? turnedOn
      : hidden
  const next = store.read().filter((x) => x !== id)
  store.write(hide === (store === hidden) ? [...next, id] : next)
  // Hidden before it was off at first (an older console, an older worker).
  if (store === turnedOn && hidden.read().includes(id))
    hidden.write(hidden.read().filter((x) => x !== id))
}

/**
 * `list`, with each id of `all` it lacks put back right after the id it
 * followed in `all` (or first). A worker's section that left keeps its
 * place this way, and a new one lands beside its default neighbour.
 */
export function mergeOrder(
  list: readonly string[],
  all: readonly string[],
): string[] {
  const out = [...list]
  all.forEach((id, index) => {
    if (out.includes(id)) return
    const before = all
      .slice(0, index)
      .reverse()
      .find((other) => out.includes(other))
    out.splice(before === undefined ? 0 : out.indexOf(before) + 1, 0, id)
  })
  return out
}

/**
 * Move `id` before or after another section of `current` (the order on
 * screen) and keep it, with the places of sections not here today.
 */
export function moveSection(
  current: readonly string[],
  id: string,
  target: { before: string } | { after: string },
) {
  const next = current.filter((other) => other !== id)
  const at =
    'before' in target
      ? next.indexOf(target.before)
      : next.indexOf(target.after) + 1
  if (at < 0) return
  next.splice(at, 0, id)
  order.write(mergeOrder(next, order.read()))
}

/** Whether every section shows, in the usual order. */
export function useDefaultSections(): boolean {
  const moved = useSyncExternalStore(order.subscribe, order.read, order.read)
  const off = useIds(hidden)
  const on = useIds(turnedOn)
  return off.size + on.size + moved.length === 0
}

/** The usual order again, and everything that was hidden. */
export function resetSections() {
  order.write([])
  hidden.write([])
  turnedOn.write([])
}

/** Nothing is left to show: every section is hidden, or every row of it. */
export function allSectionsHidden(
  sections: readonly ContextSectionInfo[],
  hiddenIds: ReadonlySet<string>,
): boolean {
  return sections.every(
    ({ id, items }) =>
      hiddenIds.has(id) || items?.every((item) => hiddenIds.has(item.id)),
  )
}

/**
 * Every section the panel can show, the panel's own and the workers', in
 * the order this browser keeps. Hidden ones are listed too: the panel
 * leaves them out, the Sections menu shows them unticked.
 */
export function useContextSections(): ContextSectionInfo[] {
  const workers = useExtContextSections()
  const stored = useSyncExternalStore(order.subscribe, order.read, order.read)
  // Sidechats is a section only where the engine has side chats.
  const { sideChats, accountUsage } = useKnownChatCapabilities()
  return useMemo(() => {
    const known: (ContextSectionInfo & { rank: number })[] = [
      ...CONTEXT_GROUPS.flatMap((id, index) =>
        (id === 'sidechats' && !sideChats) || (id === 'limits' && !accountUsage)
          ? []
          : [{ id, index }],
      ).map(({ id, index }) => ({
        id,
        label: GROUP_LABELS[id],
        items: id === 'project' ? PROJECT_ITEMS : undefined,
        // Checklists came later and takes 0: the sections after it keep
        // the ranks a worker's `order` is placed against.
        rank: RANKS[id] ?? index * 100,
      })),
      ...workers.map((section) => ({
        id: section.id,
        label: section.title,
        source: sectionSource(section),
        rank: section.order ?? WORKER_DEFAULT_ORDER,
      })),
    ]
    const byRank = [...known].sort((a, b) => a.rank - b.rank)
    const byId = new Map(known.map((section) => [section.id, section]))
    return mergeOrder(
      stored.filter((id) => byId.has(id)),
      byRank.map((section) => section.id),
    ).flatMap((id) => {
      const section = byId.get(id)
      if (!section) return []
      const { rank: _rank, ...info } = section
      return [info]
    })
  }, [workers, stored, sideChats, accountUsage])
}

/** Tests start from a clean slate. */
export function resetFoldedGroups() {
  folded.reset()
  order.reset()
  hidden.reset()
  turnedOn.reset()
}
