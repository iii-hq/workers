import { settledSidebarRowLayout } from '@/components/sidebar/row-layout/offered-items'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  findSidebarRowToken,
  NOT_OFFERED,
  offeredSidebarRowLayout,
  resolveSidebarRowLayout,
  SIDEBAR_ROW_LINES,
  type SidebarRowItemId,
  type SidebarRowLayout,
  type SidebarRowLine,
  type SidebarRowToken,
  setSidebarRowTokenForm,
  storedSidebarRowLayout,
} from './sidebar-row-layout'

/** What an agent calls the items (`ade/src/functions/chat_rows.rs`). Those iii
 *  doesn't offer have no name here: an agent never moves or hears of them. */
const NAMES: Readonly<Partial<Record<SidebarRowItemId, string>>> = {
  title: 'title',
  projectIcon: 'project_icon',
  projectName: 'project_name',
  pullRequest: 'pull_request',
  issues: 'issues',
  agents: 'harness',
  subagents: 'sub_agents',
  time: 'time',
  spacer: 'spacer',
}
const IDS: ReadonlyMap<unknown, SidebarRowItemId> = new Map(
  (Object.keys(NAMES) as SidebarRowItemId[]).map((id) => [NAMES[id], id]),
)

const nameOf = (id: SidebarRowItemId) => NAMES[id] ?? id

/** Where one item goes. Without `at` and `before` it goes to the line's end, but
 *  in front of a time that stands there. */
export interface RowMove {
  id: SidebarRowItemId
  line: SidebarRowLine
  before?: SidebarRowItemId
  at?: number
}

export interface RowChange {
  items: RowMove[]
  sameHeight?: boolean
  titleWraps?: boolean
  reset: boolean
}

/** A change on its way to the windows that have the asking chat open. */
export interface AgentRowChange extends RowChange {
  id: string
  sessionId: string
}

/** A move whose `before` isn't on the line it goes to, in an agent's words. */
export interface UnplacedMove {
  item: string
  line: SidebarRowLine
  before: string
  /** What is on that line when the item would go there. */
  there: string[]
}

/** A layout as `ade::chat-rows::arrange` takes it. */
export interface WrittenRowLayout {
  items: { item: string; line: SidebarRowLine; at: number }[]
  same_height: boolean
  title_wraps: boolean
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null

const NEVER_HIDDEN: ReadonlySet<SidebarRowItemId> = new Set(['title', 'spacer'])

function parseMove(value: unknown): RowMove[] {
  if (!isRecord(value)) return []
  const { item, line: to, before, at } = value
  const id = IDS.get(item)
  const line = SIDEBAR_ROW_LINES.find((one) => one === to)
  if (!id || !line) return []
  if (line === 'hidden' && NEVER_HIDDEN.has(id)) return []
  if (at === undefined) return [{ id, line, before: IDS.get(before) }]
  return Number.isInteger(at) && Number(at) >= 0
    ? [{ id, line, at: Number(at) }]
    : []
}

const flag = (value: unknown) =>
  typeof value === 'boolean' ? value : undefined

/** A change as it came from the worker. What this browser can't read, such as
 *  an item of a newer worker, is left out; with nothing left there is none. */
export function parseAgentRowChange(value: unknown): AgentRowChange | null {
  if (!isRecord(value)) return null
  const { id, session_id: sessionId } = value
  if (typeof id !== 'string' || typeof sessionId !== 'string') return null
  const items = Array.isArray(value.items) ? value.items.flatMap(parseMove) : []
  const sameHeight = flag(value.same_height)
  const titleWraps = flag(value.title_wraps)
  const reset = value.reset === true
  if (
    items.length === 0 &&
    sameHeight === undefined &&
    titleWraps === undefined &&
    !reset
  )
    return null
  return { id, sessionId, items, sameHeight, titleWraps, reset }
}

/** Every item an agent can name, in its place. Sent back, it changes nothing. */
export function writtenSidebarRowLayout(
  layout: SidebarRowLayout,
): WrittenRowLayout {
  const shown = offeredSidebarRowLayout(layout)
  return {
    items: SIDEBAR_ROW_LINES.flatMap((line) =>
      shown[line].map(({ id }, at) => ({ item: nameOf(id), line, at })),
    ),
    same_height: layout.keepLines.length > 0,
    title_wraps: findSidebarRowToken(layout, 'title')?.token.form === 'wrap',
  }
}

/** Whether a person sees no difference between the two. */
export const looksLike = (a: SidebarRowLayout, b: SidebarRowLayout) =>
  JSON.stringify(writtenSidebarRowLayout(a)) ===
  JSON.stringify(writtenSidebarRowLayout(b))

/** `layout` with an agent's change; `layout` itself where that changes nothing
 *  a person could see. With an `unplaced` move the change can't be done as it
 *  was asked for; here the item goes to the line's end then. */
export function arrangeSidebarRows(
  layout: SidebarRowLayout,
  { items, sameHeight, titleWraps, reset }: RowChange,
): { layout: SidebarRowLayout; unplaced?: UnplacedMove } {
  const from = reset ? DEFAULT_SIDEBAR_ROW_LAYOUT : layout
  const shown = offeredSidebarRowLayout(from)
  const moved = new Set(items.map(({ id }) => id))
  const stays = (line: SidebarRowLine) => (token: SidebarRowToken) =>
    token.id === 'spacer'
      ? !items.some((move) => move.id === 'spacer' && move.line === line)
      : !moved.has(token.id)
  const lines = {
    top: shown.top.filter(stays('top')),
    middle: shown.middle.filter(stays('middle')),
    bottom: shown.bottom.filter(stays('bottom')),
    hidden: shown.hidden.filter(stays('hidden')),
  }
  let unplaced: UnplacedMove | undefined
  for (const { id, line, before, at } of items) {
    const tokens = lines[line]
    const named = tokens.findIndex((token) => token.id === before)
    if (before && named < 0)
      unplaced ??= {
        item: nameOf(id),
        line,
        before: nameOf(before),
        there: tokens.map((token) => nameOf(token.id)),
      }
    const end = tokens.length - (tokens.at(-1)?.id === 'time' ? 1 : 0)
    const token = findSidebarRowToken(from, id)?.token ?? {
      id,
      form: null,
      key: id,
    }
    tokens.splice(at ?? (named < 0 ? end : named), 0, token)
  }
  for (const line of SIDEBAR_ROW_LINES) {
    // What isn't offered is put back last, each at the place it had.
    from[line].forEach((token, index) => {
      if (NOT_OFFERED.has(token.id)) lines[line].splice(index, 0, token)
    })
  }
  let next: SidebarRowLayout = { ...lines, keepLines: from.keepLines }
  if (sameHeight !== undefined)
    next = { ...next, keepLines: sameHeight ? ['middle', 'bottom'] : [] }
  if (titleWraps !== undefined)
    next = setSidebarRowTokenForm(
      next,
      'title',
      titleWraps ? 'wrap' : 'truncate',
    )
  next = settledSidebarRowLayout(next)
  // Read again as if stored, which numbers the spacers.
  const settled = looksLike(next, layout)
    ? layout
    : resolveSidebarRowLayout(storedSidebarRowLayout(next))
  return { layout: settled, unplaced }
}
