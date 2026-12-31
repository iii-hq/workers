import type { Editor } from '@tiptap/core'
import {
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
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  fullText,
  type MentionCandidate,
  mentionDetail,
  mentionKey,
  mentionName,
  paginateMentions,
  rankMentions,
} from '@/lib/mention-search'
import { useAtNames, type useAtTrigger } from '@/lib/mentions/at-trigger'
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
import { SKILL_PREFIX } from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import { menuSection, renderMentionRow } from '../../lexical/MentionsPlugin'
import { MenuRows } from '../../lexical/MenuRows'
import { useFileSearch } from '../../lexical/use-file-search'
import type { ComposerCommandsHost, ComposerFilesHost } from '../host'
import { MenuFrame } from './MenuFrame'
import type { MenuContent, MenuItem } from './menu-content'
import { useHighlight } from './menu-highlight'
import { insertDraftText } from './paste'
import { RowInFull, type RowText } from './RowInFull'
import type { ComposerTrigger } from './trigger'
import { useComposerTrigger } from './use-composer-trigger'
import { useHashItems } from './use-hash-items'
import { type SecretChoices, useSkillItems } from './use-skill-items'
import { useSkillText } from './use-skill-text'
import { useSlashItems } from './use-slash-items'

export interface ComposerMenuHandle {
  /** True when the open menu took the key. */
  onKey: (event: KeyboardEvent) => boolean
}

interface ComposerMenuProps {
  ref: Ref<ComposerMenuHandle>
  editor: Editor | null
  /** The card the menu hangs above, at its width. */
  frameRef: RefObject<HTMLElement | null>
  /** The chat's harness: one other than iii has commands of its own. */
  harness: string | undefined
  compact: boolean
  commands: ComposerCommandsHost
  files: ComposerFilesHost
  /** Absent where no agent could ask for one. */
  secrets?: SecretChoices
  /** Says above the draft what went wrong. */
  onNotice: (message: string) => void
}

/**
 * The composer's menus: `/`, `$`, `:`, `@` and `#`. It follows the caret by
 * itself, so typing outside a menu renders nothing here either.
 */
export function ComposerMenu({
  ref,
  editor,
  frameRef,
  harness,
  compact,
  commands,
  files,
  secrets,
  onNotice,
}: ComposerMenuProps) {
  const ownCommands = Boolean(harness && harness !== DEFAULT_HARNESS_ID)
  const hasFiles = files.search !== undefined
  const hasPulls = files.searchPullRequests !== undefined
  const { trigger, at, dismiss, now } = useComposerTrigger(editor, {
    ownCommands,
    hasFiles,
    hasPulls,
  })

  const replace = (text: string) => {
    // A skill's text can come while the person is in another window.
    const typed = trigger ?? now()
    if (!editor || !typed) return
    editor.view.dispatch(editor.state.tr.delete(typed.from, typed.to))
    // Behind `，` a sign can open a menu, but a skill's token needs a space.
    const before = editor.state.selection.$from.nodeBefore?.text ?? ' '
    const glued = text.startsWith(SKILL_PREFIX) && !/[\s(]$/.test(before)
    insertDraftText(editor, glued ? ` ${text}` : text)
    if (trigger) editor.view.focus()
  }
  const run = (act: () => void) => {
    replace('')
    // Once the editor has let go of its letters.
    queueMicrotask(act)
  }
  const slash = useSlashItems({
    trigger,
    harness,
    compact,
    page: commands.slash,
    run,
  })
  const mentions = useMentionItems(
    // Closed with Escape it isn't searched for either.
    trigger?.kind === 'mention'
      ? at
      : { ...at, trigger: null, searchQuery: null },
    commands,
    files.search,
    replace,
  )
  const hash = useHashItems(trigger, files)
  const place = placeOf(trigger)
  const skillText = useSkillText({
    // Without the caret the menu is hidden, but nothing about it has changed.
    place: editor?.isFocused === false ? placeOf(now()) : place,
    placeNow: () => placeOf(now()),
    // The line below is where the person goes on.
    insert: (text) => replace(`${text}\n`),
    onFail: onNotice,
  })
  const skills = useSkillItems({
    trigger,
    insertText: skillText.read,
    secrets,
    run,
  })
  const menu = skillText.reading
    ? READING
    : trigger?.kind === 'slash'
      ? slash
      : trigger?.kind === 'skill' || trigger?.kind === 'skill-text'
        ? skills
        : trigger?.kind === 'file'
          ? hash
          : mentions
  const { items, title, count, note } = menu

  const listId = useId()
  const listRef = useRef<HTMLDivElement>(null)
  const [active, moveTo] = useHighlight(menu, place, trigger?.query === '')
  const pick = (item: MenuItem) => {
    if (item.disabled) return
    if (item.grows) moveTo(items.indexOf(item))
    if (typeof item.pick === 'string') replace(item.pick)
    else item.pick()
  }

  const open = trigger !== null && (items.length > 0 || note !== undefined)
  useImperativeHandle(ref, () => ({
    onKey: (event) => {
      if (!open || !trigger) return false
      if (event.key === 'Escape') {
        dismiss()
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
        // With no row highlighted, down starts at the first, up at the last.
        const from = active < 0 && step < 0 ? 0 : active
        moveTo(items[(from + step + items.length) % items.length])
        return true
      }
      if (event.key !== 'Enter' && event.key !== 'Tab') return false
      // Enter can be the message's; Tab would only leave the box.
      const chosen = items[event.key === 'Tab' ? Math.max(active, 0) : active]
      if (chosen) pick(chosen)
      return chosen !== undefined
    },
  }))

  const listed = open && items.length > 0
  const activeId = listed && active >= 0 ? `${listId}-${active}` : null
  useLayoutEffect(() => {
    const dom = editor?.view.dom
    if (!dom || !listed) return
    dom.setAttribute('aria-controls', listId)
    return () => dom.removeAttribute('aria-controls')
  }, [editor, listed, listId])
  useLayoutEffect(() => {
    const dom = editor?.view.dom
    if (!dom || !activeId) return
    dom.setAttribute('aria-activedescendant', activeId)
    dom.ownerDocument
      .getElementById(activeId)
      ?.scrollIntoView?.({ block: 'nearest' })
    return () => dom.removeAttribute('aria-activedescendant')
  }, [editor, activeId])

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
        ref={listRef}
        role="listbox"
        id={listId}
        aria-label={title}
        className={cn('min-h-0 overflow-y-auto', items.length > 0 && 'py-1')}
      >
        <MenuRows
          scroller={listRef}
          count={items.length}
          rowHeight={32}
          active={active}
          keyOf={(index) => items[index].key}
        >
          {(index, of) => {
            const item = items[index]
            const header =
              item.section &&
              item.section.key !== items[index - 1]?.section?.key
                ? item.section
                : null
            return (
              <>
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
                  aria-disabled={item.disabled || undefined}
                  aria-posinset={of && index + 1}
                  aria-setsize={of}
                  // A menu that opens under a resting pointer keeps its row.
                  onMouseMove={({ movementX, movementY }) => {
                    if (index !== active && (movementX || movementY))
                      moveTo(item)
                  }}
                  onMouseDown={(event) => {
                    // The caret stays in the draft.
                    event.preventDefault()
                    pick(item)
                  }}
                  className={cn(
                    'mx-1 flex h-control-md cursor-pointer items-center gap-2 rounded-sm px-2',
                    index === active && 'bg-surface-hover',
                    item.disabled && 'cursor-default opacity-60',
                  )}
                >
                  {item.row}
                </div>
              </>
            )
          }}
        </MenuRows>
      </div>
      {note ? (
        <div
          role="status"
          className={cn(
            'shrink-0 px-3 py-1.5 text-xs text-ink-faint',
            items.length > 0 && 'border-t border-border',
          )}
        >
          {note}
        </div>
      ) : null}
      <RowInFull
        rowId={activeId}
        text={items[active]?.text}
        frameRef={frameRef}
      />
    </MenuFrame>
  )
}

function placeOf(trigger: ComposerTrigger | null): string {
  return trigger ? `${trigger.kind}:${trigger.from}:${trigger.query}` : ''
}

/** Enter waits with the text it asked for, or `:name` would go out instead. */
const READING: MenuContent = {
  items: [],
  scoped: true,
  note: "Reading the skill's text…",
}

function candidateText(candidate: MentionCandidate): RowText {
  return { name: mentionName(candidate), detail: mentionDetail(candidate) }
}

function mentionText(row: MentionMenuRow): RowText | undefined {
  if (row.kind === 'more') return undefined
  if (row.kind === 'candidate') return candidateText(row.candidate)
  if (row.kind !== 'entity') {
    const { name, label } = row.provider
    return { name: `@${name}`, detail: label }
  }
  const { hint, label, description } = row.item
  return {
    name: hint ? `${hint} ${label}` : label,
    detail: description ?? undefined,
  }
}

const NO_FUNCTIONS: NonNullable<ComposerCommandsHost['functions']> = []

function useMentionItems(
  at: ReturnType<typeof useAtTrigger>,
  { functions = NO_FUNCTIONS, mentionContext }: ComposerCommandsHost,
  search: ComposerFilesHost['search'],
  replace: (text: string) => void,
): MenuContent {
  const query = at.trigger?.matchingString ?? null
  const { searchQuery } = at
  const known = useMentionProviders()
  const { providers, byName } = known
  // A list that could not be read when the chat opened is asked for again.
  const reads = query !== null
  useEffect(() => {
    if (reads) void loadMentionProviders()
  }, [reads])
  const scoped = query === null ? null : parseScopedQuery(query, byName)
  const files = useFileSearch(search, scoped ? null : searchQuery)
  const results = useMentionSearch({
    providers: scoped ? [scoped.provider] : providers,
    query: scoped ? scoped.query : searchQuery,
    limit: scoped ? SCOPED_PROVIDER_ROWS : GLOBAL_PROVIDER_LIMIT,
    context: mentionContext,
    minQueryLength: scoped ? 0 : PROVIDER_MIN_QUERY,
  })
  const isScoped = scoped !== null
  const ranked = useMemo(
    () =>
      isScoped || searchQuery === null
        ? []
        : rankMentions(searchQuery, functions, files.files),
    [isScoped, searchQuery, functions, files.files],
  )
  const fits = useAtNames(at, {
    providers: known,
    catalog: ranked,
    results,
    loading: files.loading,
  })
  const [page, setPage] = useState({ query, count: 0 })
  const shown = page.query === query ? page.count : 0
  if (query === null) return { items: [] }

  const more = () => setPage({ query, count: shown + 1 })
  const { visible, remaining } = paginateMentions(
    ranked.filter((candidate) => fits(fullText(candidate))),
    shown,
  )
  const entries = scoped
    ? buildScopedMenu(scoped, results)
    : buildGlobalMenu({
        query,
        providers,
        catalog: visible,
        catalogRemaining: remaining,
        catalogKey: mentionKey,
        results,
        fits,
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
    text: mentionText(entry.row),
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
