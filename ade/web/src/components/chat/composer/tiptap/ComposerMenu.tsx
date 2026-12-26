import type { Editor } from '@tiptap/core'
import type { EditorState, Transaction } from '@tiptap/pm/state'
import {
  Fragment,
  type ReactNode,
  type Ref,
  type RefObject,
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import {
  mentionDetail,
  mentionKey,
  mentionName,
  paginateMentions,
  rankMentions,
} from '@/lib/mention-search'
import {
  buildGlobalMenu,
  buildScopedMenu,
  GLOBAL_PROVIDER_LIMIT,
  type MentionMenuRow,
  PROVIDER_MIN_QUERY,
  parseScopedQuery,
  SCOPED_PROVIDER_ROWS,
  scopedText,
  showsSectionHeaders,
} from '@/lib/mentions/menu'
import {
  loadMentionProviders,
  useMentionProviders,
} from '@/lib/mentions/providers'
import { useMentionSearch } from '@/lib/mentions/search'
import { formatMention } from '@/lib/mentions/token'
import { primeMentionView } from '@/lib/mentions/views'
import {
  fuzzyFilterSlash,
  type SlashCommand,
  slashCommandLabel,
} from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import { type MenuSection, stackTop } from '../../lexical/FlipMenu'
import {
  FileGlyph,
  MentionRow,
  MoreRow,
  SlashRow,
} from '../../lexical/MentionRow'
import { menuSection, renderMentionRow } from '../../lexical/MentionsPlugin'
import { useFileSearch } from '../../lexical/use-file-search'
import type { ComposerCommandsHost, ComposerFilesHost } from '../host'
import { isDraftLoad } from './draft'
import { insertDraftText } from './paste'
import { type ComposerTrigger, findTrigger } from './trigger'
import { useSlashCommands } from './use-slash-commands'

interface MenuItem {
  key: string
  section?: MenuSection
  row: ReactNode
  /** What replaces the trigger; a function acts instead. */
  pick: string | (() => void)
  /** It makes the list longer, and the highlight goes to the first new row. */
  grows?: boolean
}

export interface ComposerMenuHandle {
  /** True when the open menu took the key. */
  onKey: (event: KeyboardEvent) => boolean
}

interface ComposerMenuProps {
  ref: Ref<ComposerMenuHandle>
  editor: Editor | null
  /** The card the menu hangs above, at its width. */
  frameRef: RefObject<HTMLElement | null>
  /** The harness whose own commands `/` lists; `null` = iii's skills. */
  harness: string | null
  compact: boolean
  commands: ComposerCommandsHost
  search: ComposerFilesHost['search']
}

/**
 * The composer's `/`, `@` and `#` menus. It follows the caret by itself, so
 * typing outside a menu renders nothing here either.
 */
export function ComposerMenu({
  ref,
  editor,
  frameRef,
  harness,
  compact,
  commands,
  search,
}: ComposerMenuProps) {
  const [trigger, setTrigger] = useState<ComposerTrigger | null>(null)
  // Escape closes the menu until another trigger is typed.
  const dismissed = useRef<number | null>(null)
  const ownCommands = harness !== null
  const files = search !== undefined
  // A draft that was put in whole asks for nothing until it is edited.
  const untouched = useRef<EditorState['doc'] | null>(null)
  useEffect(() => {
    if (!editor) return
    const follow = ({ transaction }: { transaction?: Transaction }) => {
      const { doc } = editor.state
      if (transaction && isDraftLoad(transaction)) untouched.current = doc
      const next =
        editor.isFocused && doc !== untouched.current
          ? findTrigger(editor.state, { ownCommands, files })
          : null
      if (next?.from !== dismissed.current) dismissed.current = null
      const shown = dismissed.current === null ? next : null
      setTrigger((current) =>
        current?.kind === shown?.kind &&
        current?.query === shown?.query &&
        current?.from === shown?.from
          ? current
          : shown,
      )
    }
    editor.on('transaction', follow)
    editor.on('blur', follow)
    return () => {
      editor.off('transaction', follow)
      editor.off('blur', follow)
    }
  }, [editor, ownCommands, files])

  const replace = (text: string) => {
    if (!editor || !trigger) return
    editor.view.dispatch(editor.state.tr.delete(trigger.from, trigger.to))
    insertDraftText(editor, text)
    editor.view.focus()
  }
  const slash = useSlashItems(trigger, harness, compact)
  const mentions = useMentionItems(trigger, commands, search, replace)
  const menu = trigger?.kind === 'slash' ? slash : mentions
  const { items, title, count, note } = menu

  const listId = useId()
  // The highlighted row, by its key, or by its number where the row that
  // stands there comes with the next render.
  const [activeRow, setActiveRow] = useState<string | number>(0)
  const active =
    typeof activeRow === 'number'
      ? Math.min(activeRow, Math.max(items.length - 1, 0))
      : Math.max(
          0,
          items.findIndex((item) => item.key === activeRow),
        )
  const place = trigger
    ? `${trigger.kind}:${trigger.from}:${trigger.query}`
    : ''
  // A new query starts at the best match again.
  const [placed, setPlaced] = useState(place)
  if (placed !== place) {
    setPlaced(place)
    setActiveRow(0)
  }
  const pick = (item: MenuItem) => {
    if (item.grows) setActiveRow(items.indexOf(item))
    if (typeof item.pick === 'string') replace(item.pick)
    else item.pick()
  }

  const open = trigger !== null && (items.length > 0 || note !== undefined)
  useImperativeHandle(ref, () => ({
    onKey: (event) => {
      if (!open || !trigger) return false
      if (event.key === 'Escape') {
        dismissed.current = trigger.from
        setTrigger(null)
        return true
      }
      // Any Enter picks, also the one that sends: the text is half typed.
      const chord =
        event.shiftKey || event.altKey || event.metaKey || event.ctrlKey
      if (chord && event.key !== 'Enter') return false
      // In a worker's own list Enter means "pick", also before it has rows.
      if (items.length === 0)
        return event.key === 'Enter' && menu.scoped === true
      const step =
        event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
      if (step !== 0) {
        const next = (active + step + items.length) % items.length
        setActiveRow(items[next].key)
        return true
      }
      if (event.key !== 'Enter' && event.key !== 'Tab') return false
      pick(items[active])
      return true
    },
  }))

  const activeId = open && items.length > 0 ? `${listId}-${active}` : null
  useLayoutEffect(() => {
    const dom = editor?.view.dom
    if (!dom || !activeId) return
    dom.setAttribute('aria-controls', listId)
    dom.setAttribute('aria-activedescendant', activeId)
    dom.ownerDocument
      .getElementById(activeId)
      ?.scrollIntoView?.({ block: 'nearest' })
    return () => {
      dom.removeAttribute('aria-controls')
      dom.removeAttribute('aria-activedescendant')
    }
  }, [editor, activeId, listId])

  if (!open) return null
  return (
    <MenuFrame frameRef={frameRef}>
      {title ? (
        <div className="flex shrink-0 items-baseline justify-between gap-3 px-3 pt-2.5 pb-1">
          <span className="truncate text-sm font-medium text-foreground">
            {title}
          </span>
          {count === undefined ? null : (
            <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
              {count}
            </span>
          )}
        </div>
      ) : null}
      <div
        role="listbox"
        id={listId}
        aria-label={title}
        className="min-h-0 overflow-y-auto py-1"
      >
        {items.map((item, index) => {
          const header =
            item.section && item.section.key !== items[index - 1]?.section?.key
              ? item.section
              : null
          return (
            <Fragment key={item.key}>
              {header ? (
                <div
                  role="presentation"
                  className={cn(
                    'mx-1 flex items-center gap-1.5 px-2 py-1 text-xs font-medium text-ink-faint',
                    index > 0 && 'mt-1 border-t border-border',
                  )}
                >
                  {header.icon}
                  <span className="truncate">{header.label}</span>
                </div>
              ) : null}
              <div
                role="option"
                id={`${listId}-${index}`}
                tabIndex={-1}
                aria-selected={index === active}
                onMouseMove={() => setActiveRow(item.key)}
                onMouseDown={(event) => {
                  // The caret stays in the draft.
                  event.preventDefault()
                  pick(item)
                }}
                className={cn(
                  'mx-1 flex h-control-md cursor-pointer items-center gap-2 rounded-sm px-2',
                  index === active && 'bg-surface-hover',
                )}
              >
                {item.row}
              </div>
            </Fragment>
          )
        })}
      </div>
      {note ? (
        <div className="shrink-0 border-t border-border px-3 py-1.5 text-xs text-ink-faint">
          {note}
        </div>
      ) : null}
    </MenuFrame>
  )
}

const GAP = 8
const SAFE = 12

/**
 * At the card's width, above it and what belongs to it (the folder, queued
 * messages), or below it when the list would not fit there. On the page and
 * not in the pane, which would cut it off.
 */
function MenuFrame({
  frameRef,
  children,
}: {
  frameRef: RefObject<HTMLElement | null>
  children: ReactNode
}) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const place = () => {
      const [menu, frame] = [ref.current, frameRef.current]
      if (!menu || !frame) return
      const { left, width, bottom } = frame.getBoundingClientRect()
      menu.style.left = `${left}px`
      menu.style.width = `${width}px`
      const above = stackTop(frame) - GAP - menu.offsetHeight
      menu.style.top = `${above >= SAFE ? above : bottom + GAP}px`
    }
    place()
    const sizes = new ResizeObserver(place)
    if (ref.current) sizes.observe(ref.current)
    if (frameRef.current) sizes.observe(frameRef.current)
    window.addEventListener('resize', place)
    document.addEventListener('scroll', place, true)
    return () => {
      sizes.disconnect()
      window.removeEventListener('resize', place)
      document.removeEventListener('scroll', place, true)
    }
  }, [frameRef])
  return createPortal(
    <div
      ref={ref}
      data-composer-menu=""
      className="fixed z-50 flex max-h-[min(50vh,22rem)] flex-col overflow-hidden rounded-xl bg-popover font-inter text-sm shadow-floating ring-1 ring-popover-edge"
    >
      {children}
    </div>,
    document.body,
  )
}

interface MenuContent {
  items: MenuItem[]
  title?: string
  /** How many rows there are, beside the title. */
  count?: number
  /** What the menu says when it has nothing, or not yet. */
  note?: string
  scoped?: boolean
}

function useSlashItems(
  trigger: ComposerTrigger | null,
  harness: string | null,
  compact: boolean,
): MenuContent {
  const query = trigger?.kind === 'slash' ? trigger.query : null
  const entries = useSlashCommands(query !== null, harness, compact)
  return useMemo(() => {
    const items =
      query === null
        ? []
        : fuzzyFilterSlash(query, entries).map((entry: SlashCommand) => ({
            key: entry.command,
            row: (
              <SlashRow
                name={slashCommandLabel(entry.command)}
                detail={entry.description}
              />
            ),
            pick: `${entry.command} `,
          }))
    return {
      title: harness ? 'Commands' : 'Skills',
      items,
      count: items.length,
    }
  }, [query, entries, harness])
}

function useMentionItems(
  trigger: ComposerTrigger | null,
  { functions = [], mentionContext }: ComposerCommandsHost,
  search: ComposerFilesHost['search'],
  replace: (text: string) => void,
): MenuContent {
  const query = trigger && trigger.kind !== 'slash' ? trigger.query : null
  const filesOnly = trigger?.kind === 'file'
  const { providers, byName } = useMentionProviders()
  // A list that could not be read when the chat opened is asked for again.
  const reads = query !== null && !filesOnly
  useEffect(() => {
    if (reads) void loadMentionProviders()
  }, [reads])
  const scoped =
    query === null || filesOnly ? null : parseScopedQuery(query, byName)
  const files = useFileSearch(search, scoped ? null : query)
  const results = useMentionSearch({
    providers: scoped ? [scoped.provider] : providers,
    query: filesOnly ? null : scoped ? scoped.query : query,
    limit: scoped ? SCOPED_PROVIDER_ROWS : GLOBAL_PROVIDER_LIMIT,
    context: mentionContext,
    minQueryLength: scoped ? 0 : PROVIDER_MIN_QUERY,
  })
  const [page, setPage] = useState({ query, count: 0 })
  const shown = page.query === query ? page.count : 0
  if (query === null) return { items: [] }

  const more = () => setPage({ query, count: shown + 1 })
  const ranked = rankMentions(query, filesOnly ? [] : functions, files.files)
  const { visible, remaining } = paginateMentions(ranked, shown)
  if (filesOnly) {
    const items: MenuItem[] = visible.map((candidate) => ({
      key: mentionKey(candidate),
      row: (
        <MentionRow
          icon={
            <FileGlyph path={candidate.kind === 'file' ? candidate.path : ''} />
          }
          name={`${mentionName(candidate)}${candidate.kind === 'file' && candidate.isDir ? '/' : ''}`}
          detail={mentionDetail(candidate)}
        />
      ),
      pick: candidate.kind === 'file' ? `#file(${candidate.path}) ` : '',
    }))
    if (remaining > 0) {
      items.push({
        key: 'more',
        row: <MoreRow remaining={remaining} />,
        pick: more,
        grows: true,
      })
    }
    return { items, title: 'Files and folders' }
  }

  const entries = scoped
    ? buildScopedMenu(scoped, results)
    : buildGlobalMenu({
        query,
        providers,
        catalog: visible,
        catalogRemaining: remaining,
        catalogKey: mentionKey,
        results,
      })
  const sectioned = !scoped && showsSectionHeaders(entries)
  const pickOf = (row: MentionMenuRow): MenuItem['pick'] => {
    switch (row.kind) {
      case 'more':
        return more
      case 'provider':
        return scopedText(row.provider)
      case 'provider-more':
        return scopedText(row.provider, row.query)
      case 'entity':
        return () => {
          primeMentionView(row.provider.name, row.item)
          replace(`${formatMention(row.provider.name, row.item.id)} `)
        }
      case 'candidate':
        return row.candidate.kind === 'function'
          ? `@fn(${row.candidate.id}) `
          : `#file(${row.candidate.path}) `
    }
  }
  const items = entries.map((entry) => ({
    key: entry.key,
    section: sectioned ? menuSection(entry) : undefined,
    grows: entry.row.kind === 'more',
    row: renderMentionRow(entry.row),
    pick: pickOf(entry.row),
  }))
  if (!scoped) return { items }
  const answer = results.get(scoped.provider.name)
  const label = scoped.provider.label.toLowerCase()
  return {
    items,
    scoped: true,
    title: scoped.provider.label,
    note:
      items.length > 0
        ? undefined
        : answer?.failed
          ? `${scoped.provider.name} did not answer`
          : answer && !answer.loading
            ? `No ${label} match`
            : `Searching ${label}…`,
  }
}
