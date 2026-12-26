import {
  CodeEditor,
  type Host,
  IconButton,
  type ModelOption,
  ModelPicker,
  Popover,
  PopoverContent,
  PopoverTrigger,
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogHeader,
  ShadcnDialogTitle,
  ShadcnDropdownMenu,
  ShadcnDropdownMenuContent,
  ShadcnDropdownMenuGroup,
  ShadcnDropdownMenuItem,
  ShadcnDropdownMenuTrigger,
  ShadcnInput,
  ShadcnKbd,
  ShadcnKbdGroup,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  ShadcnTextarea,
  Skeleton,
  Switch,
} from '@iii-dev/console-ui'
import { AGENT_SYMBOL_OPTIONS, AgentSymbol } from '@iii-dev/console-ui/agent-symbol'
import { copyText } from '@iii-dev/console-ui/format'
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  CopyPlus,
  Ellipsis,
  Layers,
  Pencil,
  Search,
  Trash2,
  X,
} from '@iii-workers/icons'
import type { KeyboardEvent, ReactNode } from 'react'
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { AGENT_STARTERS, type AgentStarter, applyStarter, matchedStarter } from './agent-starters'
import { type FormContext, slugify } from './browser'
import {
  frontmatterBody,
  readFrontmatterField,
  readFrontmatterStringList,
  setFrontmatterBody,
  setFrontmatterField,
  setFrontmatterStringList,
  withoutFrontmatterFields,
} from './frontmatter'
import { countLabel } from './library-model'

/** The mark for an avatar token (`agent`, `code`, …): the shared agent
 * symbol the composer, the chat and the sidebar render for the same token.
 * An unknown or empty token shows the spark. */
export function TokenIcon({ token, className }: { token: string; className?: string }) {
  return <AgentSymbol icon={token} className={className} />
}

interface PickItem {
  id: string
  label: string
  desc?: string
}

interface CatalogState<T> {
  items: T[] | null
  error: boolean
}

/** Last catalog per host + fetcher: reopening an agent paints at once from
 * it (no skeleton, no reveal) while a fresh copy loads behind. */
const catalogCache = new WeakMap<Host, Map<unknown, unknown[]>>()

/** Load a catalog (skills, functions, models, agents) for the form, seeded from the per-host cache. */
function useCatalog<T>(host: Host, fetch: (host: Host) => Promise<T[]>): CatalogState<T> {
  const [items, setItems] = useState<T[] | null>(() => (catalogCache.get(host)?.get(fetch) as T[] | undefined) ?? null)
  const [error, setError] = useState(false)

  useEffect(() => {
    let cancelled = false
    setError(false)
    fetch(host)
      .then((next) => {
        let byFetch = catalogCache.get(host)
        if (!byFetch) {
          byFetch = new Map()
          catalogCache.set(host, byFetch)
        }
        byFetch.set(fetch, next)
        if (!cancelled) setItems(next)
      })
      .catch(() => {
        if (!cancelled) setError(true)
      })
    return () => {
      cancelled = true
    }
  }, [host, fetch])

  return { items, error }
}

/** The skill catalog for the skills picker. */
const fetchSkills = (host: Host) =>
  host.iii
    .call<{
      skills: { id: string; title: string; description: string }[]
    }>('directory::skills::list', { include_description: true })
    .then((out) =>
      (out.skills ?? []).map((skill) => ({
        id: skill.id,
        label: skill.title && skill.title !== skill.id ? skill.title : skill.id,
        desc: skill.description || undefined,
      })),
    )

/** One row of `engine::functions::list` — a first-party engine contract, so
 * the fields are trusted like `directory::skills::list`'s are in `fetchSkills`. */
interface EngineFunctionRow {
  function_id: string
  description?: string | null
}

/** The live function registry — what a profile's preloaded functions are
 * picked from. Ids are the labels: they ARE the contract the model calls. */
const fetchFunctions = (host: Host): Promise<PickItem[]> =>
  host.iii.call<{ functions?: EngineFunctionRow[] }>('engine::functions::list', {}).then((out) =>
    (out.functions ?? [])
      .flatMap((row) => {
        const id = row.function_id.trim()
        return id ? [{ id, label: id, desc: row.description?.trim() || undefined }] : []
      })
      .sort((a, b) => a.id.localeCompare(b.id)),
  )

interface AgentCatalogRow {
  id: string
  name: string
  description?: string
  icon?: string | null
  builtin?: boolean
  inheritance_error?: string | null
}

/** The agent catalog for "Based on". */
const fetchAgents = (host: Host): Promise<AgentCatalogRow[]> =>
  host.iii.call<{ agents?: AgentCatalogRow[] }>('directory::agents::list').then((out) => out.agents ?? [])

interface CatalogModelRow {
  id?: unknown
  provider?: unknown
  display_name?: unknown
  context_window?: unknown
  supports_thinking?: unknown
  supports_vision?: unknown
  reasoning_efforts?: unknown
}

/**
 * Reasoning-effort options from a model row; undefined when the model lists none.
 * Without the row's `default` mark: an agent with no effort of its own gets its
 * base's or its parent's first, so the form can't say which one Default stands for.
 */
export function parseReasoningEfforts(value: unknown) {
  if (!Array.isArray(value)) return undefined
  const efforts = value.flatMap((raw) => {
    if (!raw || typeof raw !== 'object') return []
    const row = raw as Record<string, unknown>
    if (typeof row.effort !== 'string' || !row.effort.trim()) return []
    return [
      {
        effort: row.effort.trim(),
        description: typeof row.description === 'string' && row.description.trim() ? row.description.trim() : undefined,
      },
    ]
  })
  return efforts.length > 0 ? efforts : undefined
}

/** The router's model catalog as ModelPicker options (provider-qualified ids). */
const fetchModels = (host: Host): Promise<ModelOption[]> =>
  host.iii.call<{ models?: CatalogModelRow[] }>('router::models::list', {}).then((out) =>
    (out.models ?? []).flatMap((row) => {
      const id = typeof row.id === 'string' ? row.id.trim() : ''
      const provider = typeof row.provider === 'string' ? row.provider.trim() : ''
      if (!id) return []
      const catalogId = provider && !id.includes('::') ? `${provider}::${id}` : id
      return [
        {
          id: catalogId,
          label: typeof row.display_name === 'string' && row.display_name.trim() ? row.display_name.trim() : id,
          contextWindow: typeof row.context_window === 'number' ? row.context_window : undefined,
          supportsThinking: typeof row.supports_thinking === 'boolean' ? row.supports_thinking : undefined,
          supportsVision: typeof row.supports_vision === 'boolean' ? row.supports_vision : undefined,
          reasoningEfforts: parseReasoningEfforts(row.reasoning_efforts),
        },
      ]
    }),
  )

/** The emoji twin of each icon token, kept in `logo` for clients that
 * still read it (the harness composes a spawn identity from either). */
const LOGO_FOR_TOKEN: Record<string, string> = {
  agent: '🤖',
  code: '💻',
  search: '🔍',
  terminal: '📟',
  database: '💾',
  test: '🧪',
  review: '🧐',
  docs: '📚',
  design: '🎨',
}

/**
 * The avatar button and its popover. The button is the mark in ink on an
 * outlined square, with a small pencil badge saying it can change. The
 * popover lists every mark with its name in a 3×3 grid, plus "No icon".
 */
function AvatarPicker({
  icon,
  readOnly,
  size = 'md',
  onIconChange,
}: {
  icon: string
  readOnly: boolean
  /** `lg` on the creation form, where the identity is the first thing on the page. */
  size?: 'md' | 'lg'
  onIconChange: (preset: { emoji: string; token: string } | null) => void
}) {
  const [state, setState] = useState<'closed' | 'open' | 'closing'>('closed')
  const wrapRef = useRef<HTMLDivElement>(null)
  const popRef = useRef<HTMLDivElement>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const titleId = useId()

  const close = useCallback(() => setState((current) => (current === 'open' ? 'closing' : current)), [])

  // The popover unmounts when its exit animation ends; with no animation
  // (reduced motion) it goes at once — Radix Presence's rule.
  useEffect(() => {
    if (state !== 'closing') return
    if (popRef.current && getComputedStyle(popRef.current).animationName === 'none') setState('closed')
  }, [state])

  useEffect(() => {
    if (state !== 'open') return
    const onPointerDown = (event: PointerEvent) => {
      if (!wrapRef.current?.contains(event.target as Node)) close()
    }
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      close()
      triggerRef.current?.focus()
    }
    document.addEventListener('pointerdown', onPointerDown)
    document.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      document.removeEventListener('keydown', onKeyDown)
    }
  }, [close, state])

  const shownToken = icon || 'agent'
  const shownLabel = icon ? (AGENT_SYMBOL_OPTIONS.find((o) => o.token === icon)?.label ?? icon) : 'none'

  return (
    <div ref={wrapRef} className="dir-ui-af-avatar-wrap" data-size={size}>
      <button
        ref={triggerRef}
        type="button"
        className="dir-ui-af-avatar-trigger"
        aria-label={`Icon: ${shownLabel}. Change icon`}
        aria-haspopup="dialog"
        aria-expanded={state === 'open'}
        disabled={readOnly}
        onClick={() => (state === 'open' ? close() : readOnly ? undefined : setState('open'))}
      >
        <AgentSymbol icon={shownToken} />
        {readOnly ? null : (
          <span className="dir-ui-af-avatar-badge" aria-hidden>
            <Pencil />
          </span>
        )}
      </button>
      {state !== 'closed' ? (
        <div
          ref={popRef}
          className="dir-ui-af-avatar-pop iii-ui-motion-dropdown"
          data-state={state === 'closing' ? 'closed' : 'open'}
          role="dialog"
          aria-labelledby={titleId}
          inert={state === 'closing'}
          onAnimationEnd={() => {
            if (state === 'closing') setState('closed')
          }}
        >
          <div className="dir-ui-af-avatar-pop-head">
            <p className="dir-ui-af-avatar-pop-title" id={titleId}>
              Icon
            </p>
            <button
              type="button"
              className="dir-ui-af-avatar-none"
              aria-pressed={icon === ''}
              onClick={() => onIconChange(null)}
            >
              No icon
            </button>
          </div>
          <div className="dir-ui-af-avatar-grid" role="group" aria-label="Icon">
            {AGENT_SYMBOL_OPTIONS.map((option) => (
              <button
                key={option.token}
                type="button"
                aria-pressed={icon === option.token}
                className="dir-ui-af-avatar-option"
                onClick={() => onIconChange({ emoji: LOGO_FOR_TOKEN[option.token] ?? '🤖', token: option.token })}
              >
                <AgentSymbol icon={option.token} />
                <span className="dir-ui-af-avatar-option-label">{option.label}</span>
              </button>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  )
}

/** Grow a textarea with its text (on value change and on width change). */
function useAutoResizeTextarea(value: string) {
  const ref = useRef<HTMLTextAreaElement>(null)
  useLayoutEffect(() => {
    const textarea = ref.current
    if (!textarea) return
    textarea.style.height = '0px'
    textarea.style.height = `${textarea.scrollHeight}px`
  }, [value])
  // …and when the pane width changes the wrap.
  useLayoutEffect(() => {
    const textarea = ref.current
    if (!textarea || typeof ResizeObserver === 'undefined') return
    let width = textarea.clientWidth
    const observer = new ResizeObserver(() => {
      if (textarea.clientWidth === width) return
      width = textarea.clientWidth
      textarea.style.height = '0px'
      textarea.style.height = `${textarea.scrollHeight}px`
    })
    observer.observe(textarea)
    return () => observer.disconnect()
  }, [])
  return ref
}

/**
 * The name and the line, edited in a dialog: two fields, Cancel, Done.
 * Done writes the draft; the page's save bar then saves it with everything
 * else. The id (the file name) never changes here.
 */
function EditIdentityDialog({
  open,
  onOpenChange,
  name,
  description,
  filePath,
  onApply,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  name: string
  description: string
  filePath: string
  onApply: (next: { name: string; description: string }) => void
}) {
  const [draftName, setDraftName] = useState(name)
  const [draftDescription, setDraftDescription] = useState(description)
  const fieldId = useId()
  const nameRef = useRef<HTMLInputElement | null>(null)
  // Every opening starts from what the page shows now.
  useEffect(() => {
    if (!open) return
    setDraftName(name)
    setDraftDescription(description)
  }, [open, name, description])
  const valid = draftName.trim().length > 0
  const submit = () => {
    if (!valid) return
    onApply({ name: draftName.trim(), description: draftDescription.trim() })
    onOpenChange(false)
  }
  return (
    <ShadcnDialog open={open} onOpenChange={onOpenChange}>
      <ShadcnDialogContent initialFocus={nameRef}>
        <form
          onSubmit={(event) => {
            event.preventDefault()
            submit()
          }}
        >
          <ShadcnDialogHeader>
            <ShadcnDialogTitle>Edit agent</ShadcnDialogTitle>
            <ShadcnDialogDescription>
              The name and the line shown wherever this agent is picked.
            </ShadcnDialogDescription>
          </ShadcnDialogHeader>
          <div className="dir-identity-fields">
            <div className="dir-field">
              <label htmlFor={`${fieldId}-name`} className="dir-field-label">
                Name
              </label>
              <ShadcnInput
                ref={nameRef}
                id={`${fieldId}-name`}
                value={draftName}
                required
                autoComplete="off"
                spellCheck={false}
                aria-invalid={valid ? undefined : true}
                aria-describedby={`${fieldId}-file`}
                onChange={(event) => setDraftName(event.currentTarget.value)}
              />
              <p id={`${fieldId}-file`} className="dir-field-help dir-create-file">
                {filePath}
              </p>
            </div>
            <div className="dir-field">
              <label htmlFor={`${fieldId}-description`} className="dir-field-label">
                Description <span className="dir-create-optional">Optional</span>
              </label>
              <ShadcnTextarea
                id={`${fieldId}-description`}
                className="dir-identity-description"
                value={draftDescription}
                rows={3}
                placeholder="One line on when to pick it."
                onChange={(event) => setDraftDescription(event.currentTarget.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
                    event.preventDefault()
                    submit()
                  }
                }}
              />
            </div>
          </div>
          <ShadcnDialogFooter>
            <ShadcnButton type="button" variant="ghost" onClick={() => onOpenChange(false)}>
              Cancel
            </ShadcnButton>
            <ShadcnButton type="submit" disabled={!valid}>
              Done
            </ShadcnButton>
          </ShadcnDialogFooter>
        </form>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}

/** The system prompt is the profile's markdown body: edited in the same
 * Monaco editor as skills, filling its tab. */
function SystemPromptEditor({ draft, editDraft, readOnly }: Pick<FormContext, 'draft' | 'editDraft' | 'readOnly'>) {
  const rawBody = frontmatterBody(draft)
  const separator = rawBody.startsWith('\r\n') ? '\r\n' : rawBody.startsWith('\n') ? '\n' : ''
  const value = rawBody.slice(separator.length)
  return (
    <CodeEditor
      value={value}
      onChange={(next) => editDraft(setFrontmatterBody(draft, `${separator}${next}`))}
      language="markdown"
      fill
      fontSize={14}
      readOnly={readOnly}
      aria-label="Instructions"
      placeholder="Describe the agent’s role, constraints and working style…"
      className="dir-agent-prompt-editor"
    />
  )
}

type PickerList = 'selected' | 'available'

type PickerRow = PickItem & { missing?: boolean }

/** Copy for one picker instance (skills or preloaded functions). */
interface PickerCopy {
  /** Form field name for the native checkboxes (`skills`, `functions`). */
  field: string
  /** Plural noun in messages ("skills", "functions"). */
  plural: string
  placeholder: string
  loadError: string
  loading: string
  missing: string
  emptySelected: (needle: boolean) => string
  emptyAvailable: (needle: boolean) => string
  /** Render labels in the mono voice (function ids are technical data). */
  mono?: boolean
}

const SKILLS_COPY: PickerCopy = {
  field: 'skills',
  plural: 'skills',
  placeholder: 'Search skills',
  loadError: 'Unable to load the skill list. Your selection is kept and saves as it is.',
  loading: 'Loading skills…',
  missing: 'Not in the skill list any more.',
  emptySelected: (needle) =>
    needle ? 'No selected skills match.' : 'None yet. Chats with this agent fetch skills when a task needs them.',
  emptyAvailable: (needle) => (needle ? 'No other skills match.' : 'Every skill is selected.'),
}

const FUNCTIONS_COPY: PickerCopy = {
  field: 'functions',
  plural: 'functions',
  placeholder: 'Search functions, like coder::',
  loadError: 'Unable to read the function registry. Your selection is kept and saves as it is.',
  loading: 'Loading functions…',
  missing: 'Not registered right now. Chats are told it is unavailable.',
  emptySelected: (needle) =>
    needle ? 'No selected functions match.' : 'None yet. Chats with this agent find functions through search.',
  emptyAvailable: (needle) => (needle ? 'No other functions match.' : 'Every registered function is selected.'),
  mono: true,
}

/** A key that types a character (no modifier), used to send typing back to search. */
function isPrintableKey(event: KeyboardEvent<HTMLElement>) {
  return event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey
}

/** One checkbox row: the library's anatomy (44px, title + one-line
 * description), with the check leading. */
function PickerRowView({
  item,
  field,
  checked,
  disabled,
  tabStop,
  mono,
  onChange,
  onFocus,
  register,
}: {
  item: PickerRow
  field: string
  checked: boolean
  disabled: boolean
  /** Roving tabindex: exactly one row per group sits in the Tab order. */
  tabStop: boolean
  mono?: boolean
  onChange: () => void
  onFocus: () => void
  register: (id: string, element: HTMLInputElement | null) => void
}) {
  return (
    <label className="dir-picker-row" data-mono={mono ? '' : undefined}>
      <input
        ref={(element) => register(item.id, element)}
        type="checkbox"
        name={field}
        value={item.id}
        checked={checked}
        disabled={disabled}
        tabIndex={tabStop ? 0 : -1}
        data-picker-row={item.id}
        className="dir-picker-native"
        onChange={onChange}
        onFocus={onFocus}
      />
      <span className="dir-picker-check" aria-hidden="true" data-checked={checked ? '' : undefined}>
        <Check />
      </span>
      <span className="dir-picker-text">
        <span className="dir-picker-title">
          <span className="dir-picker-name">{item.label}</span>
          {item.missing ? <span className="dir-picker-missing">missing</span> : null}
        </span>
        {item.desc ? <span className="dir-picker-desc">{item.desc}</span> : null}
      </span>
    </label>
  )
}

/** One picker group ("Selected" or "Available"): a sticky head with its count, then the checkbox rows. */
function PickerGroup({
  title,
  items,
  field,
  checked,
  disabled,
  empty,
  tabStopId,
  mono,
  onToggle,
  onRowFocus,
  register,
}: {
  title: string
  items: PickerRow[]
  field: string
  checked: boolean
  disabled: boolean
  empty: string
  tabStopId: string | null
  mono?: boolean
  onToggle: (id: string) => void
  onRowFocus: (id: string) => void
  register: (id: string, element: HTMLInputElement | null) => void
}) {
  const headId = useId()
  return (
    <section className="dir-picker-group" aria-labelledby={headId}>
      <h3 className="dir-picker-head" id={headId}>
        {title} <span className="dir-picker-count">{items.length}</span>
      </h3>
      {items.length === 0 ? (
        <p className="dir-picker-empty">{empty}</p>
      ) : (
        // biome-ignore lint/a11y/noRedundantRoles: keep list semantics where host styles drop markers
        <ul className="dir-picker-rows" role="list">
          {items.map((item) => (
            <li key={item.id}>
              <PickerRowView
                item={item}
                field={field}
                checked={checked}
                disabled={disabled}
                tabStop={item.id === tabStopId}
                mono={mono}
                onChange={() => onToggle(item.id)}
                onFocus={() => onRowFocus(item.id)}
                register={register}
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

/**
 * Search + one outlined list in two groups (Selected, then Available).
 * Checking a row moves it between the groups at once — no animation, the
 * focus stays on the slot it left. Fully keyboard operable:
 *
 *   search: ↓/↑ enter the list · Enter adds the first available match
 *           (the query stays, so `coder::` + Enter×N adds one per press) ·
 *           Esc clears the query
 *   rows:   ↓/↑ move (↑ from the top returns to search) · Home/End ·
 *           Space or Enter toggles · Esc returns to search · typing (or
 *           Backspace) goes straight back to the search box
 *
 * Each group is one Tab stop (roving tabindex), so a long function registry
 * never becomes hundreds of Tab presses.
 */
function PickerEditor({
  copy,
  items,
  error,
  missing,
  readOnly,
  isSelected,
  onToggle,
}: {
  copy: PickerCopy
  items: PickItem[] | null
  error: boolean
  missing: string[]
  readOnly: boolean
  isSelected: (id: string) => boolean
  onToggle: (id: string) => void
}) {
  const [filter, setFilter] = useState('')
  const [active, setActive] = useState<Record<PickerList, string | null>>({ selected: null, available: null })
  const searchRef = useRef<HTMLInputElement | null>(null)
  const rowsRef = useRef(new Map<string, HTMLInputElement>())
  const pendingFocusRef = useRef<{ list: PickerList; index: number } | null>(null)
  const listsId = useId()
  const needle = filter.trim().toLowerCase()
  const matches = (item: PickItem) =>
    !needle ||
    item.id.toLowerCase().includes(needle) ||
    item.label.toLowerCase().includes(needle) ||
    (item.desc ?? '').toLowerCase().includes(needle)

  const available: PickerRow[] = (items ?? []).filter((item) => !isSelected(item.id) && matches(item))
  const selectedItems: PickerRow[] = [
    ...(items ?? []).filter((item) => isSelected(item.id) && matches(item)),
    ...missing.map((id) => ({ id, label: id, desc: copy.missing, missing: true })).filter(matches),
  ]
  const rows: Record<PickerList, PickerRow[]> = { selected: selectedItems, available }
  const order = [...selectedItems, ...available].map((item) => item.id)

  const register = useCallback((id: string, element: HTMLInputElement | null) => {
    if (element) rowsRef.current.set(id, element)
    else rowsRef.current.delete(id)
  }, [])

  const focusRow = (id: string | undefined) => {
    if (!id) return false
    const element = rowsRef.current.get(id)
    if (!element) return false
    element.focus()
    element.closest('label')?.scrollIntoView?.({ block: 'nearest' })
    return true
  }
  const focusSearch = () => searchRef.current?.focus()

  // After a keyboard toggle the row re-renders in the other group; keep
  // the focus on the slot it left (or the search box when the group ran dry).
  useLayoutEffect(() => {
    const pending = pendingFocusRef.current
    if (!pending) return
    pendingFocusRef.current = null
    const list = rows[pending.list]
    const next = list[Math.min(pending.index, list.length - 1)]
    if (!next || !focusRow(next.id)) focusSearch()
  })

  /** Which group a row sits in right now, and at which slot. */
  const slotOf = (id: string): { list: PickerList; index: number } => {
    const list: PickerList = isSelected(id) || missing.includes(id) ? 'selected' : 'available'
    return { list, index: rows[list].findIndex((item) => item.id === id) }
  }
  const toggleFromKeyboard = (id: string) => {
    if (readOnly) return
    pendingFocusRef.current = slotOf(id)
    onToggle(id)
  }

  const onSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    switch (event.key) {
      case 'ArrowDown':
        if (focusRow(order[0])) event.preventDefault()
        return
      case 'ArrowUp':
        if (focusRow(order[order.length - 1])) event.preventDefault()
        return
      case 'Enter': {
        event.preventDefault()
        const first = available[0]
        if (!first || readOnly) return
        pendingFocusRef.current = null
        onToggle(first.id)
        return
      }
      case 'Escape':
        if (filter) {
          event.preventDefault()
          event.stopPropagation()
          setFilter('')
        }
        return
      default:
        return
    }
  }

  const onListsKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement
    const id = target.dataset?.pickerRow
    if (!id) return
    const index = order.indexOf(id)
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault()
        focusRow(order[index + 1])
        return
      case 'ArrowUp':
        event.preventDefault()
        if (index <= 0) focusSearch()
        else focusRow(order[index - 1])
        return
      case 'Home':
        event.preventDefault()
        focusRow(order[0])
        return
      case 'End':
        event.preventDefault()
        focusRow(order[order.length - 1])
        return
      case 'Enter':
        event.preventDefault()
        toggleFromKeyboard(id)
        return
      case ' ':
        // Space is the checkbox's own toggle (fires on keyup); only arm the
        // focus follow-up so the row's slot keeps the focus afterwards.
        if (!readOnly) pendingFocusRef.current = slotOf(id)
        return
      case 'Escape':
        event.preventDefault()
        event.stopPropagation()
        focusSearch()
        return
      case 'Backspace':
        event.preventDefault()
        setFilter((current) => current.slice(0, -1))
        focusSearch()
        return
      default:
        if (isPrintableKey(event)) {
          event.preventDefault()
          setFilter((current) => current + event.key)
          focusSearch()
        }
    }
  }

  const tabStopFor = (list: PickerList) => {
    const current = active[list]
    if (current && rows[list].some((item) => item.id === current)) return current
    return rows[list][0]?.id ?? null
  }
  const onRowFocus = (list: PickerList) => (id: string) =>
    setActive((current) => (current[list] === id ? current : { ...current, [list]: id }))

  let body: ReactNode
  if (error) {
    body = (
      <p className="dir-picker-empty" role="status">
        {copy.loadError}
      </p>
    )
  } else if (items === null) {
    body = <p className="dir-picker-empty">{copy.loading}</p>
  } else {
    body = (
      <>
        <PickerGroup
          title="Selected"
          items={selectedItems}
          field={copy.field}
          checked
          disabled={readOnly}
          empty={copy.emptySelected(needle.length > 0)}
          tabStopId={tabStopFor('selected')}
          mono={copy.mono}
          onToggle={toggleFromKeyboard}
          onRowFocus={onRowFocus('selected')}
          register={register}
        />
        <PickerGroup
          title="Available"
          items={available}
          field={copy.field}
          checked={false}
          disabled={readOnly}
          empty={copy.emptyAvailable(needle.length > 0)}
          tabStopId={tabStopFor('available')}
          mono={copy.mono}
          onToggle={toggleFromKeyboard}
          onRowFocus={onRowFocus('available')}
          register={register}
        />
      </>
    )
  }

  return (
    <div className="dir-picker" data-picker={copy.field}>
      <label className="dir-lib-search dir-picker-search">
        <Search aria-hidden className="dir-lib-search-icon" />
        <input
          ref={searchRef}
          type="search"
          name={`${copy.field}_filter`}
          value={filter}
          onChange={(event) => setFilter(event.currentTarget.value)}
          onKeyDown={onSearchKeyDown}
          placeholder={copy.placeholder}
          aria-label={`Search ${copy.plural}`}
          aria-controls={listsId}
          aria-keyshortcuts="ArrowDown ArrowUp Enter Escape"
          spellCheck={false}
          autoComplete="off"
        />
        {filter ? (
          <button
            type="button"
            className="dir-lib-search-clear"
            aria-label="Clear search"
            onClick={() => setFilter('')}
          >
            <X aria-hidden />
          </button>
        ) : null}
      </label>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: arrow-key relay between the checkboxes inside */}
      <div id={listsId} className="dir-picker-list" onKeyDown={onListsKeyDown}>
        {body}
      </div>
    </div>
  )
}

/** One agent in the "Based on" list: the shared mark, the name and the line. */
interface BaseOption {
  id: string
  name: string
  description?: string
  icon?: string | null
}

/**
 * The "Based on" picker: the composer's agent-picker anatomy (mark, name,
 * one line, a tick on the chosen row) in a 360px popover with a search,
 * and None as the first row. Arrow keys walk the rows; typing goes back
 * to the search; Enter in the search picks the first match.
 */
function BasedOnPicker({
  value,
  options,
  loading,
  disabled,
  onChange,
}: {
  value: string
  options: BaseOption[]
  loading: boolean
  disabled: boolean
  onChange: (id: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const searchRef = useRef<HTMLInputElement | null>(null)
  const listRef = useRef<HTMLDivElement | null>(null)
  const listId = useId()
  const needle = query.trim().toLowerCase()
  const shown = options.filter(
    (row) =>
      !needle ||
      row.name.toLowerCase().includes(needle) ||
      row.id.toLowerCase().includes(needle) ||
      (row.description ?? '').toLowerCase().includes(needle),
  )
  const selected = options.find((row) => row.id === value)
  const choose = (id: string) => {
    onChange(id)
    setOpen(false)
  }
  const rows = () => [...(listRef.current?.querySelectorAll<HTMLButtonElement>('[data-base-row]') ?? [])]
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    const all = rows()
    if (all.length === 0) return
    event.preventDefault()
    const at = all.indexOf(document.activeElement as HTMLButtonElement)
    const next = event.key === 'ArrowDown' ? Math.min(all.length - 1, at + 1) : at <= 0 ? -1 : at - 1
    if (next < 0) searchRef.current?.focus()
    else all[next]?.focus()
  }

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (!next) setQuery('')
      }}
    >
      <PopoverTrigger
        className="dir-base-trigger"
        disabled={disabled}
        aria-label={`Based on: ${selected ? selected.name : value || 'none'}`}
        aria-haspopup="listbox"
      >
        {selected ? (
          <>
            <span className="dir-base-mark" aria-hidden>
              <AgentSymbol icon={selected.icon} profileId={selected.id} />
            </span>
            <span className="dir-base-trigger-text">{selected.name}</span>
          </>
        ) : (
          <span className="dir-base-trigger-text is-empty">{value || 'None'}</span>
        )}
        <ChevronDown aria-hidden className="dir-base-chevron" />
      </PopoverTrigger>
      <PopoverContent
        align="start"
        sideOffset={6}
        className="dir-base-pop"
        initialFocus={searchRef}
        onKeyDown={onKeyDown}
      >
        <label className="dir-lib-search dir-base-search">
          <Search aria-hidden className="dir-lib-search-icon" />
          <input
            ref={searchRef}
            type="search"
            value={query}
            placeholder="Search agents"
            aria-label="Search agents"
            aria-controls={listId}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setQuery(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key !== 'Enter') return
              event.preventDefault()
              const first = shown[0]
              if (first) choose(first.id)
            }}
          />
        </label>
        <div role="listbox" aria-label="Based on" id={listId} ref={listRef} className="dir-base-list">
          {needle ? null : (
            <button
              type="button"
              role="option"
              aria-selected={!value}
              data-base-row=""
              className="dir-base-row"
              onClick={() => choose('')}
            >
              <span className="dir-base-mark is-none" aria-hidden>
                <X />
              </span>
              <span className="dir-base-row-text">
                <span className="dir-base-row-name">None</span>
                <span className="dir-base-row-desc">Only this agent’s own instructions.</span>
              </span>
              {value ? null : <Check aria-hidden className="dir-base-row-check" />}
            </button>
          )}
          {loading && options.length === 0 ? (
            <p className="dir-base-empty">Loading agents…</p>
          ) : shown.length === 0 ? (
            <p className="dir-base-empty">No agents match.</p>
          ) : (
            shown.map((row) => (
              <button
                key={row.id}
                type="button"
                role="option"
                aria-selected={row.id === value}
                data-base-row=""
                className="dir-base-row"
                onClick={() => choose(row.id)}
              >
                <span className="dir-base-mark" aria-hidden>
                  <AgentSymbol icon={row.icon} profileId={row.id} />
                </span>
                <span className="dir-base-row-text">
                  <span className="dir-base-row-name">{row.name}</span>
                  {row.description ? <span className="dir-base-row-desc">{row.description}</span> : null}
                </span>
                {row.id === value ? <Check aria-hidden className="dir-base-row-check" /> : null}
              </button>
            ))
          )}
        </div>
      </PopoverContent>
    </Popover>
  )
}

/** One placeholder block; sizes mirror the control it stands in for. */
function Bar({ w, h = 10 }: { w: string | number; h?: number }) {
  return <Skeleton style={{ display: 'block', width: w, height: h }} />
}

/** The agent page's shape (header, tabs, settings rows) as skeleton blocks. */
function AgentFormSkeletonLayout() {
  return (
    <div className="dir-agent dir-agent-skeleton">
      <div className="dir-agent-head">
        <Bar w={48} h={48} />
        <div className="dir-agent-identity">
          <Bar w="min(52%, 280px)" h={22} />
          <Bar w="min(72%, 420px)" h={12} />
        </div>
      </div>
      <div className="dir-agent-tabs-skeleton">
        {[72, 104, 56, 80].map((w) => (
          <Bar key={w} w={w} h={12} />
        ))}
      </div>
      <div className="dir-agent-settings">
        {[0, 1, 2, 3].map((row) => (
          <div key={row} className="dir-agent-setting">
            <div className="dir-agent-setting-copy">
              <Bar w={96} h={12} />
              <Bar w="min(80%, 220px)" h={10} />
            </div>
            <Bar w="100%" h={34} />
          </div>
        ))}
      </div>
    </div>
  )
}

/** Loading state for the agent page, announced as a status. */
export function AgentFormSkeleton() {
  return (
    <div className="dir-ui-af-loading t-skel" data-state="loading" role="status" aria-label="Loading agent">
      <div className="t-skel-skeleton" aria-hidden="true">
        <AgentFormSkeletonLayout />
      </div>
      <div className="t-skel-content" aria-hidden="true" />
    </div>
  )
}

/** Server-side cap on `composer_placeholder` (iii-directory
    `AGENT_COMPOSER_PLACEHOLDER_MAX_CHARS`); the field enforces it too. */
export const COMPOSER_PLACEHOLDER_MAX_CHARS = 200

/**
 * Write the profile's composer example as typed, or drop the key when it is
 * blank so the chat falls back to its generic hint. Every other frontmatter
 * key and the body are left untouched.
 */
export function withComposerPlaceholder(draft: string, next: string): string {
  return next.trim()
    ? setFrontmatterField(draft, 'composer_placeholder', next)
    : withoutFrontmatterFields(draft, ['composer_placeholder'])
}

/** The composer example text field, capped at the server's length. */
function ComposerExampleField({
  id,
  value,
  readOnly,
  onChange,
}: {
  id: string
  value: string
  readOnly: boolean
  onChange: (next: string) => void
}) {
  const textareaRef = useAutoResizeTextarea(value)
  return (
    <textarea
      ref={textareaRef}
      id={id}
      name="composer_placeholder"
      value={value}
      rows={1}
      maxLength={COMPOSER_PLACEHOLDER_MAX_CHARS}
      readOnly={readOnly}
      aria-describedby={`${id}-hint`}
      placeholder="Example: Review my workers and suggest useful tests."
      className="dir-ui-af-text-input"
      onChange={(event) => onChange(event.currentTarget.value)}
    />
  )
}

type AgentTab = 'overview' | 'prompt' | 'skills' | 'functions'

/** One optional setting on the creation form: a disclosure whose closed
 * line already says what the agent gets (`Session default`, `2 skills`). */
function CreateOption({
  label,
  value,
  hint,
  children,
}: {
  label: string
  value: ReactNode
  hint?: ReactNode
  children: ReactNode
}) {
  return (
    <details className="dir-create-option">
      <summary className="dir-create-option-summary">
        <span className="dir-create-option-label">{label}</span>
        <span className="dir-create-option-value">{value}</span>
        <ChevronRight aria-hidden className="dir-create-option-chevron" />
      </summary>
      <div className="dir-create-option-body">
        {hint ? <p className="dir-field-help">{hint}</p> : null}
        {children}
      </div>
    </details>
  )
}

/** The agent page: identity header (edited in place), then Overview · Instructions · Skills · Functions. A new agent gets the creation form instead. */
export function AgentForm(ctx: FormContext) {
  const {
    host,
    draft,
    editDraft,
    readOnly,
    fieldId,
    nameValue,
    descriptionValue,
    setName,
    setDescription,
    creating,
    saving,
    deleting,
    saveError,
    onSave,
    onCancel,
    onRemove,
    onDuplicate,
    onUseAsBase,
    entryKey,
  } = ctx
  const skills = readFrontmatterStringList(draft, 'skills').values
  const functions = readFrontmatterStringList(draft, 'functions').values
  const extendsId = readFrontmatterField(draft, ['extends']).value.trim()
  const model = readFrontmatterField(draft, ['model']).value.trim()
  const reasoningEffort = readFrontmatterField(draft, ['reasoning_effort']).value.trim() || 'default'
  const icon = readFrontmatterField(draft, ['icon']).value.trim()
  const hidden = readFrontmatterField(draft, ['hidden']).value.trim() === 'true'
  const composerPlaceholder = readFrontmatterField(draft, ['composer_placeholder']).value
  const skillCatalog = useCatalog(host, fetchSkills)
  const functionCatalog = useCatalog(host, fetchFunctions)
  const modelCatalog = useCatalog(host, fetchModels)
  const agentCatalog = useCatalog(host, fetchAgents)
  const derived = useMemo(() => slugify(nameValue), [nameValue])
  // A new agent that builds on another shows what it builds on: the base's
  // instructions as chats will get them, read here, never edited from here.
  const [baseInstructions, setBaseInstructions] = useState<string | null>(null)
  useEffect(() => {
    if (!creating || !extendsId) {
      setBaseInstructions(null)
      return
    }
    let cancelled = false
    host.iii
      .call<{ system_prompt?: string }>('directory::agents::get', { id: extendsId })
      .then((out) => {
        if (!cancelled) setBaseInstructions(typeof out?.system_prompt === 'string' ? out.system_prompt.trim() : null)
      })
      .catch(() => {
        if (!cancelled) setBaseInstructions(null)
      })
    return () => {
      cancelled = true
    }
  }, [host, creating, extendsId])
  const [tab, setTab] = useState<AgentTab>('overview')
  const draftRef = useRef(draft)
  draftRef.current = draft
  const commitDraft = (next: string) => {
    draftRef.current = next
    editDraft(next)
  }

  const [editingIdentity, setEditingIdentity] = useState(false)
  const applyIdentity = (next: { name: string; description: string }) => {
    const current = draftRef.current
    const withName = setFrontmatterField(current, 'name', next.name)
    commitDraft(setFrontmatterField(withName, 'description', next.description))
  }

  const setModel = (next: string) => {
    const current = draftRef.current
    commitDraft(
      next
        ? setFrontmatterField(current, 'model', next)
        : withoutFrontmatterFields(current, ['model', 'reasoning_effort']),
    )
  }
  const setReasoningEffort = (next: string) => {
    const current = draftRef.current
    commitDraft(
      next && next !== 'default'
        ? setFrontmatterField(current, 'reasoning_effort', next)
        : withoutFrontmatterFields(current, ['reasoning_effort']),
    )
  }
  const setExtends = (next: string) => {
    const current = draftRef.current
    commitDraft(
      next ? setFrontmatterField(current, 'extends', next, true) : withoutFrontmatterFields(current, ['extends']),
    )
  }
  const setAvatar = (preset: { emoji: string; token: string } | null) => {
    const current = draftRef.current
    if (preset === null) {
      commitDraft(withoutFrontmatterFields(current, ['logo', 'icon']))
      return
    }
    const withLogo = setFrontmatterField(current, 'logo', preset.emoji)
    commitDraft(setFrontmatterField(withLogo, 'icon', preset.token, true))
  }
  const setHidden = (next: boolean) => {
    const current = draftRef.current
    commitDraft(
      next ? setFrontmatterField(current, 'hidden', 'true', true) : withoutFrontmatterFields(current, ['hidden']),
    )
  }
  const setComposerPlaceholder = (next: string) => {
    commitDraft(withComposerPlaceholder(draftRef.current, next))
  }
  const setInstructions = (next: string) => {
    commitDraft(setFrontmatterBody(draftRef.current, next ? `\n${next}` : ''))
  }
  const useStarter = (starter: AgentStarter) => {
    commitDraft(applyStarter(draftRef.current, starter))
  }
  const equivalentSkillIds = (catalogId: string) => {
    const ids = [catalogId]
    if (catalogId.endsWith('/index')) {
      ids.push(catalogId.slice(0, -'/index'.length))
    } else {
      ids.push(`${catalogId}/index`)
    }
    return ids
  }
  const isSkillSelected = (id: string) => equivalentSkillIds(id).some((candidate) => skills.includes(candidate))
  const toggleSkill = (id: string) => {
    const equivalents = new Set(equivalentSkillIds(id))
    const next = isSkillSelected(id) ? skills.filter((skill) => !equivalents.has(skill)) : [...skills, id]
    editDraft(setFrontmatterStringList(draft, 'skills', next))
  }
  const knownSkillIds = new Set((skillCatalog.items ?? []).flatMap((item) => equivalentSkillIds(item.id)))
  const missingSkills = skillCatalog.items === null ? [] : skills.filter((id) => !knownSkillIds.has(id))
  // Preloaded functions: verbatim engine function ids, no aliasing.
  const isFunctionSelected = (id: string) => functions.includes(id)
  const toggleFunction = (id: string) => {
    const current = draftRef.current
    const currentFunctions = readFrontmatterStringList(current, 'functions').values
    const next = currentFunctions.includes(id) ? currentFunctions.filter((fn) => fn !== id) : [...currentFunctions, id]
    commitDraft(setFrontmatterStringList(current, 'functions', next))
  }
  const knownFunctionIds = new Set((functionCatalog.items ?? []).map((item) => item.id))
  const missingFunctions = functionCatalog.items === null ? [] : functions.filter((id) => !knownFunctionIds.has(id))
  const pickerOptions = useMemo(() => {
    const options = modelCatalog.items ?? []
    if (!model || options.some((option) => option.id === model)) return options
    return [{ id: model, label: model }, ...options]
  }, [model, modelCatalog.items])
  const modelKnown = !model || modelCatalog.items === null || modelCatalog.items.some((option) => option.id === model)
  // A profile never extends itself; an unknown current value stays visible
  // (same trick as `pickerOptions`) so the author can see what to fix.
  const parentOptions = useMemo(() => {
    const rows = (agentCatalog.items ?? []).filter((row) => row.id !== entryKey)
    if (!extendsId || rows.some((row) => row.id === extendsId)) return rows
    return [{ id: extendsId, name: extendsId }, ...rows]
  }, [agentCatalog.items, entryKey, extendsId])
  // Server-side verdict on the SAVED chain; refreshes with the catalog on
  // the next form mount.
  const inheritanceError = agentCatalog.items?.find((row) => row.id === entryKey)?.inheritance_error ?? null
  const catalogsLoading =
    (skillCatalog.items === null && !skillCatalog.error) ||
    (functionCatalog.items === null && !functionCatalog.error) ||
    (modelCatalog.items === null && !modelCatalog.error)

  const modelLabel = model
    ? (pickerOptions.find((option) => option.id === model)?.label ?? model)
    : 'the session’s model'
  const summary = [
    modelLabel,
    countLabel(skills.length, { one: 'skill', other: 'skills' }),
    countLabel(functions.length, { one: 'function', other: 'functions' }),
    ...(extendsId ? [`based on ${extendsId}`] : []),
  ].join(' · ')

  // The four settings controls, shared by the Overview tab and the
  // creation form's disclosures.
  const modelControl = (
    <div className="dir-agent-setting-control">
      <ModelPicker
        value={model || null}
        options={pickerOptions}
        thinkingLevel={reasoningEffort}
        onChange={setModel}
        onThinkingLevelChange={setReasoningEffort}
        disabled={readOnly || modelCatalog.error}
        loading={modelCatalog.items === null && !modelCatalog.error}
        showRefresh={false}
        showProviderConfiguration={false}
        showReasoningEffort
        placeholder="Session default"
        className="dir-agent-picker"
      />
      {model && !readOnly ? (
        <IconButton label="Use the session default model" onClick={() => setModel('')}>
          <X />
        </IconButton>
      ) : null}
    </div>
  )
  const basedOnControl = (
    <div className="dir-agent-setting-control">
      <BasedOnPicker
        value={extendsId}
        options={parentOptions}
        loading={agentCatalog.items === null && !agentCatalog.error}
        disabled={readOnly || agentCatalog.error}
        onChange={setExtends}
      />
      {inheritanceError ? <p className="dir-agent-setting-error">{inheritanceError}</p> : null}
    </div>
  )
  const composerExampleControl = (
    <div className="dir-agent-setting-control">
      <ComposerExampleField
        id={`${fieldId}-composer-placeholder`}
        value={composerPlaceholder}
        readOnly={readOnly}
        onChange={setComposerPlaceholder}
      />
    </div>
  )
  const hiddenControl = (
    <div className="dir-agent-setting-control is-switch">
      <Switch
        id={`${fieldId}-hidden`}
        aria-describedby={`${fieldId}-hidden-hint`}
        checked={hidden}
        disabled={readOnly}
        onChange={(event) => setHidden(event.currentTarget.checked)}
      />
    </div>
  )

  const settings = (
    <>
      <div className="dir-agent-settings">
        <div className="dir-agent-setting">
          <div className="dir-agent-setting-copy">
            <span className="dir-agent-setting-label">Model</span>
            <span className="dir-agent-setting-hint">
              {modelKnown
                ? 'The model new chats start on. Leave empty to use the session’s.'
                : 'This model is not in the model list any more.'}
            </span>
          </div>
          {modelControl}
        </div>

        <div className="dir-agent-setting">
          <div className="dir-agent-setting-copy">
            <span className="dir-agent-setting-label">Based on</span>
            <span className="dir-agent-setting-hint">
              {inheritanceError ? 'The saved chain does not resolve.' : 'Start from another agent and add to it.'}
            </span>
          </div>
          {basedOnControl}
        </div>

        <div className="dir-agent-setting">
          <div className="dir-agent-setting-copy">
            <label className="dir-agent-setting-label" htmlFor={`${fieldId}-composer-placeholder`}>
              Composer example
            </label>
            <span className="dir-agent-setting-hint" id={`${fieldId}-composer-placeholder-hint`}>
              Shown in an empty chat box for this agent. Never sent, and not inherited.
            </span>
          </div>
          {composerExampleControl}
        </div>

        <div className="dir-agent-setting">
          <div className="dir-agent-setting-copy">
            <label className="dir-agent-setting-label" htmlFor={`${fieldId}-hidden`}>
              Hide from the new-chat list
            </label>
            <span className="dir-agent-setting-hint" id={`${fieldId}-hidden-hint`}>
              Still usable as a base for other agents.
            </span>
          </div>
          {hiddenControl}
        </div>
      </div>
      <p className="dir-agent-summary">
        <span className="dir-agent-summary-label">New chats start with</span> {summary}
      </p>
      {onRemove ? (
        <div className="dir-agent-danger">
          <ShadcnButton
            variant="ghost"
            size="sm"
            className="dir-delete"
            disabled={saving || deleting}
            onClick={onRemove}
          >
            <Trash2 aria-hidden />
            Delete agent
          </ShadcnButton>
        </div>
      ) : null}
    </>
  )

  const skillsPicker = (
    <PickerEditor
      copy={SKILLS_COPY}
      items={skillCatalog.items}
      error={skillCatalog.error}
      missing={missingSkills}
      readOnly={readOnly}
      isSelected={isSkillSelected}
      onToggle={toggleSkill}
    />
  )
  const functionsPicker = (
    <PickerEditor
      copy={FUNCTIONS_COPY}
      items={functionCatalog.items}
      error={functionCatalog.error}
      missing={missingFunctions}
      readOnly={readOnly}
      isSelected={isFunctionSelected}
      onToggle={toggleFunction}
    />
  )

  const [copied, setCopied] = useState(false)
  const copyTimer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(copyTimer.current), [])
  const copyId = () => {
    if (!entryKey) return
    void copyText(entryKey).then((ok) => {
      if (!ok) return
      setCopied(true)
      window.clearTimeout(copyTimer.current)
      copyTimer.current = window.setTimeout(() => setCopied(false), 1400)
    })
  }

  if (creating) {
    return (
      <AgentCreateView
        fieldId={fieldId}
        name={nameValue}
        description={descriptionValue}
        instructions={frontmatterBody(draft).replace(/^\r?\n/, '')}
        derived={derived}
        starter={matchedStarter(nameValue, icon)}
        saving={saving}
        saveError={saveError}
        onSave={onSave}
        onCancel={onCancel}
        onNameChange={setName}
        onDescriptionChange={setDescription}
        onInstructionsChange={setInstructions}
        onStarter={useStarter}
        avatar={<AvatarPicker icon={icon} readOnly={readOnly} size="lg" onIconChange={setAvatar} />}
        options={{
          model: {
            value: model
              ? `${modelLabel}${reasoningEffort !== 'default' ? ` · ${reasoningEffort}` : ''}`
              : 'Session default',
            control: modelControl,
          },
          skills: {
            value: skills.length ? countLabel(skills.length, { one: 'skill', other: 'skills' }) : 'None',
            control: skillsPicker,
          },
          functions: {
            value: functions.length ? countLabel(functions.length, { one: 'function', other: 'functions' }) : 'None',
            control: functionsPicker,
          },
          basedOn: {
            value: extendsId ? (parentOptions.find((row) => row.id === extendsId)?.name ?? extendsId) : 'None',
            control: basedOnControl,
          },
          baseName: extendsId ? (parentOptions.find((row) => row.id === extendsId)?.name ?? extendsId) : null,
          baseInstructions: extendsId ? baseInstructions : null,
          chat: {
            value:
              [composerPlaceholder.trim() ? 'example set' : '', hidden ? 'hidden' : ''].filter(Boolean).join(' · ') ||
              'Defaults',
            composerExample: composerExampleControl,
            hidden: hiddenControl,
          },
        }}
      />
    )
  }

  return (
    <div
      className={`dir-ui-af-loading t-skel${catalogsLoading ? '' : ' is-revealed'}`}
      data-state={catalogsLoading ? 'loading' : 'loaded'}
      aria-busy={catalogsLoading}
    >
      <div className="t-skel-skeleton" aria-hidden={!catalogsLoading}>
        <AgentFormSkeletonLayout />
      </div>
      <div className="t-skel-content" aria-hidden={catalogsLoading} inert={catalogsLoading}>
        <div className="dir-agent">
          <header className="dir-agent-head">
            <AvatarPicker icon={icon} readOnly={readOnly} onIconChange={setAvatar} />
            <div className="dir-agent-identity">
              <div className="dir-agent-title-row">
                <h2 className="dir-agent-title">{nameValue.trim() || 'Untitled agent'}</h2>
                {readOnly ? null : (
                  <IconButton label="Edit name and description" onClick={() => setEditingIdentity(true)}>
                    <Pencil />
                  </IconButton>
                )}
              </div>
              {descriptionValue.trim() ? (
                <p className="dir-agent-lead">{descriptionValue}</p>
              ) : readOnly ? null : (
                <button type="button" className="dir-agent-lead is-empty" onClick={() => setEditingIdentity(true)}>
                  Add a description
                </button>
              )}
              <p className="dir-agent-file">{`agents/${entryKey}.md`}</p>
            </div>
            <EditIdentityDialog
              open={editingIdentity}
              onOpenChange={setEditingIdentity}
              name={nameValue}
              description={descriptionValue}
              filePath={`agents/${entryKey}.md`}
              onApply={applyIdentity}
            />
            {onUseAsBase ? (
              // A new agent that builds on this one: its instructions, skills
              // and functions come along, and the new one adds to them.
              <ShadcnButton
                variant="outline"
                size="sm"
                className="dir-agent-base"
                title="Start a new agent that builds on this one"
                onClick={onUseAsBase}
              >
                <Layers aria-hidden />
                Use as base
              </ShadcnButton>
            ) : null}
            <ShadcnDropdownMenu>
              <ShadcnDropdownMenuTrigger
                render={
                  <ShadcnButton variant="ghost" size="icon-sm" aria-label="More agent actions">
                    <Ellipsis aria-hidden />
                  </ShadcnButton>
                }
              />
              <ShadcnDropdownMenuContent align="end" sideOffset={6} className="dir-menu">
                <ShadcnDropdownMenuGroup>
                  <ShadcnDropdownMenuItem closeOnClick={false} onClick={copyId}>
                    {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
                    {copied ? 'Copied' : 'Copy id'}
                  </ShadcnDropdownMenuItem>
                  {onDuplicate ? (
                    <ShadcnDropdownMenuItem onClick={onDuplicate}>
                      <CopyPlus aria-hidden />
                      Duplicate
                    </ShadcnDropdownMenuItem>
                  ) : null}
                </ShadcnDropdownMenuGroup>
              </ShadcnDropdownMenuContent>
            </ShadcnDropdownMenu>
          </header>

          <ShadcnTabs value={tab} onValueChange={(next) => setTab(next as AgentTab)} className="dir-agent-tabs">
            <ShadcnTabsList variant="line" activateOnFocus className="dir-agent-tablist">
              <ShadcnTabsTrigger value="overview">Overview</ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="prompt">Instructions</ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="skills">
                Skills <span className="dir-agent-tab-count">{skills.length}</span>
              </ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="functions">
                Functions <span className="dir-agent-tab-count">{functions.length}</span>
              </ShadcnTabsTrigger>
            </ShadcnTabsList>
            <ShadcnTabsContent value="overview" keepMounted className="dir-agent-panel is-scroll">
              {settings}
            </ShadcnTabsContent>
            <ShadcnTabsContent value="prompt" keepMounted className="dir-agent-panel is-editor">
              <p className="dir-agent-panel-hint">
                What every chat with this agent follows. With a base agent, empty instructions run the base’s alone.
              </p>
              <SystemPromptEditor draft={draft} editDraft={editDraft} readOnly={readOnly} />
            </ShadcnTabsContent>
            <ShadcnTabsContent value="skills" keepMounted className="dir-agent-panel is-fill">
              <p className="dir-agent-panel-hint">Selected skills load into every chat this agent starts.</p>
              {skillsPicker}
            </ShadcnTabsContent>
            <ShadcnTabsContent value="functions" keepMounted className="dir-agent-panel is-fill">
              <p className="dir-agent-panel-hint">
                Functions this agent calls all the time. Their contracts load up front, so it calls them without
                searching first.
              </p>
              {functionsPicker}
            </ShadcnTabsContent>
          </ShadcnTabs>
        </div>
      </div>
    </div>
  )
}

interface CreateOptionSpec {
  value: ReactNode
  control: ReactNode
}

type CreateStep = 'identity' | 'instructions' | 'setup'

const CREATE_STEPS: { id: CreateStep; label: string }[] = [
  { id: 'identity', label: 'Identity' },
  { id: 'instructions', label: 'Instructions' },
  { id: 'setup', label: 'Setup' },
]

/**
 * The creation flow, in three steps that each fit the pane without the page
 * scrolling: who the agent is (a template, the mark, the name, the line),
 * what it follows (the instructions, filling the step), and what it gets
 * (model, skills, functions, base and chat settings as rows). A stepper
 * names the steps and lets you jump back; the foot carries Back, Next and
 * Create. ⌘S creates from any step once the name is usable.
 */
function AgentCreateView({
  fieldId,
  name,
  description,
  instructions,
  derived,
  starter,
  saving,
  saveError,
  onSave,
  onCancel,
  onNameChange,
  onDescriptionChange,
  onInstructionsChange,
  onStarter,
  avatar,
  options,
}: {
  fieldId: string
  name: string
  description: string
  instructions: string
  derived: string
  starter: AgentStarter | undefined
  saving: boolean
  saveError: string | null
  onSave: () => void
  onCancel?: () => void
  onNameChange: (next: string) => void
  onDescriptionChange: (next: string) => void
  onInstructionsChange: (next: string) => void
  onStarter: (starter: AgentStarter) => void
  avatar: ReactNode
  options: {
    model: CreateOptionSpec
    skills: CreateOptionSpec
    functions: CreateOptionSpec
    basedOn: CreateOptionSpec
    /** The agent this one builds on, by name; `null` for none. */
    baseName: string | null
    /** What the base tells every chat, to read; `null` while unknown or with no base. */
    baseInstructions: string | null
    chat: { value: ReactNode; composerExample: ReactNode; hidden: ReactNode }
  }
}) {
  const [step, setStep] = useState<CreateStep>('identity')
  const stepIndex = CREATE_STEPS.findIndex((s) => s.id === step)
  const descriptionRef = useAutoResizeTextarea(description)
  const titleId = useId()
  const stepsId = useId()
  const nameTyped = name.trim().length > 0
  // A name made only of punctuation or symbols has no file name.
  const nameUnusable = nameTyped && derived === ''
  const nameOk = nameTyped && !nameUnusable
  const canCreate = nameOk && !saving
  const nameHelpId = `${fieldId}-name-help`
  const last = stepIndex === CREATE_STEPS.length - 1
  const status = saveError
    ? saveError
    : saving
      ? 'Creating…'
      : !nameTyped
        ? 'Add a name to go on.'
        : nameUnusable
          ? 'The name needs a letter or a number.'
          : last
            ? `Creates agents/${derived}.md`
            : `agents/${derived}.md · not saved yet`

  // Moving on from the first step is the name check; the rest is free.
  const goTo = (index: number) => {
    const target = CREATE_STEPS[Math.max(0, Math.min(CREATE_STEPS.length - 1, index))]
    if (!target || (index > 0 && !nameOk)) return
    setStep(target.id)
  }
  const nameInputRef = useRef<HTMLInputElement | null>(null)
  const instructionsRef = useRef<HTMLTextAreaElement | null>(null)
  // Each step opens on its first field.
  useEffect(() => {
    if (step === 'identity') nameInputRef.current?.focus()
    else if (step === 'instructions') instructionsRef.current?.focus()
  }, [step])

  return (
    <div className="dir-create" aria-labelledby={titleId}>
      <header className="dir-create-top">
        <div className="dir-create-column dir-create-top-row">
          <h2 className="dir-create-title" id={titleId}>
            New agent
          </h2>
          <ol className="dir-create-steps" aria-label="Steps" id={stepsId}>
            {CREATE_STEPS.map((entry, index) => {
              const state = index === stepIndex ? 'current' : index < stepIndex ? 'done' : 'todo'
              const reachable = index === 0 || nameOk
              return (
                <li key={entry.id} className="dir-create-step" data-state={state}>
                  <button
                    type="button"
                    className="dir-create-step-button"
                    aria-current={state === 'current' ? 'step' : undefined}
                    disabled={!reachable || saving}
                    onClick={() => goTo(index)}
                  >
                    <span className="dir-create-step-index" aria-hidden>
                      {state === 'done' ? <Check /> : index + 1}
                    </span>
                    <span className="dir-create-step-label">{entry.label}</span>
                  </button>
                </li>
              )
            })}
          </ol>
        </div>
      </header>

      <div className="dir-create-scroll">
        <div className="dir-create-column">
          {step === 'identity' ? (
            <section className="dir-create-panel" aria-label="Identity">
              {options.baseName ? (
                <p className="dir-create-base" role="note">
                  <Layers aria-hidden />
                  <span>
                    Builds on <strong>{options.baseName}</strong>. Its instructions, skills and functions come along;
                    what you add here goes on top. Change it under Setup.
                  </span>
                </p>
              ) : null}
              <div className="dir-create-identity">
                {avatar}
                <div className="dir-create-fields">
                  <div className="dir-field">
                    <label className="dir-field-label" htmlFor={`${fieldId}-name`}>
                      Name
                    </label>
                    <input
                      ref={nameInputRef}
                      id={`${fieldId}-name`}
                      name="name"
                      className="dir-input dir-create-name"
                      value={name}
                      placeholder="Code reviewer"
                      required
                      autoComplete="off"
                      spellCheck={false}
                      readOnly={saving}
                      aria-invalid={nameUnusable || undefined}
                      aria-describedby={nameHelpId}
                      onChange={(event) => onNameChange(event.currentTarget.value)}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter' && !event.metaKey && !event.ctrlKey) {
                          event.preventDefault()
                          goTo(stepIndex + 1)
                        }
                      }}
                    />
                    <p
                      className={
                        nameUnusable
                          ? 'dir-field-help dir-field-error'
                          : derived
                            ? 'dir-field-help dir-create-file'
                            : 'dir-field-help'
                      }
                      id={nameHelpId}
                    >
                      {nameUnusable
                        ? 'Use at least one letter or number: the file name comes from the name.'
                        : derived
                          ? `agents/${derived}.md`
                          : 'The file name comes from the name.'}
                    </p>
                  </div>
                  <div className="dir-field">
                    <label className="dir-field-label" htmlFor={`${fieldId}-description`}>
                      Description <span className="dir-create-optional">Optional</span>
                    </label>
                    <textarea
                      ref={descriptionRef}
                      id={`${fieldId}-description`}
                      name="description"
                      className="dir-textarea dir-create-description"
                      value={description}
                      rows={1}
                      placeholder="One line on when to pick it. Shown under the name in the agent picker."
                      readOnly={saving}
                      onChange={(event) => onDescriptionChange(event.currentTarget.value)}
                    />
                  </div>
                </div>
              </div>

              <div className="dir-create-section-head">
                <h3 className="dir-create-section-title">Or start from a template</h3>
                <p className="dir-create-section-lead">
                  Fills the name, the icon and the instructions. Edit anything after.
                </p>
              </div>
              <div className="dir-create-starters">
                {AGENT_STARTERS.map((option) => (
                  <button
                    key={option.id}
                    type="button"
                    className="dir-create-starter"
                    aria-pressed={starter?.id === option.id}
                    disabled={saving}
                    onClick={() => onStarter(option)}
                  >
                    <span className="dir-create-starter-mark" aria-hidden>
                      <AgentSymbol icon={option.icon} />
                    </span>
                    <span className="dir-create-starter-text">
                      <span className="dir-create-starter-name">{option.name}</span>
                      <span className="dir-create-starter-desc">{option.description}</span>
                    </span>
                    {starter?.id === option.id ? <Check aria-hidden className="dir-create-starter-check" /> : null}
                  </button>
                ))}
              </div>
            </section>
          ) : null}

          {step === 'instructions' ? (
            <section className="dir-create-panel is-fill" aria-label="Instructions">
              <div className="dir-create-label-row">
                <label className="dir-field-label" htmlFor={`${fieldId}-instructions`}>
                  Instructions
                </label>
                <span className="dir-create-label-aside">Markdown</span>
              </div>
              <p className="dir-field-help" id={`${fieldId}-instructions-hint`}>
                {options.baseName
                  ? `${options.baseName}’s instructions run first. Add what this agent does differently, or leave this empty to run them alone.`
                  : 'What every chat with this agent follows: its role, how it works, what it avoids.'}
              </p>
              {options.baseName && options.baseInstructions ? (
                // The prompt this agent starts from, in full: nobody should
                // have to leave the form to see what they are adding to.
                <details className="dir-create-option dir-create-baseprompt">
                  <summary className="dir-create-option-summary">
                    <span className="dir-create-option-label">{options.baseName}’s instructions</span>
                    <span className="dir-create-option-value">
                      {countLabel(options.baseInstructions.split(/\r?\n/).length, { one: 'line', other: 'lines' })} ·
                      read only
                    </span>
                    <ChevronRight aria-hidden className="dir-create-option-chevron" />
                  </summary>
                  {/* biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region has to take the keyboard, or its text past the fold is out of reach */}
                  <pre className="dir-create-baseprompt-text" tabIndex={0}>
                    {options.baseInstructions}
                  </pre>
                </details>
              ) : null}
              <textarea
                ref={instructionsRef}
                id={`${fieldId}-instructions`}
                name="instructions"
                className="dir-textarea dir-create-instructions"
                value={instructions}
                spellCheck
                placeholder={
                  'You are a code reviewer. Read the change as the person who will maintain it.\n\n- Start with correctness, then readability, then missing tests.\n- Say why each issue matters and suggest a fix.'
                }
                aria-describedby={`${fieldId}-instructions-hint`}
                readOnly={saving}
                onChange={(event) => onInstructionsChange(event.currentTarget.value)}
              />
            </section>
          ) : null}

          {step === 'setup' ? (
            <section className="dir-create-panel" aria-label="Setup">
              <p className="dir-create-section-lead">The defaults suit most agents. Open what this one needs.</p>
              <div className="dir-create-options">
                <CreateOption
                  label="Model"
                  value={options.model.value}
                  hint="The model new chats start on. Leave it on the session’s to follow whatever the person picked."
                >
                  {options.model.control}
                </CreateOption>
                <CreateOption
                  label="Skills"
                  value={options.skills.value}
                  hint="Selected skills load into every chat this agent starts."
                >
                  {options.skills.control}
                </CreateOption>
                <CreateOption
                  label="Functions"
                  value={options.functions.value}
                  hint="Functions this agent calls all the time. Their contracts load up front, so it calls them without searching first."
                >
                  {options.functions.control}
                </CreateOption>
                <CreateOption
                  label="Based on"
                  value={options.basedOn.value}
                  hint="Start from another agent and add to it."
                >
                  {options.basedOn.control}
                </CreateOption>
                <CreateOption label="In the chat" value={options.chat.value}>
                  <div className="dir-create-chat">
                    <div className="dir-field">
                      <label className="dir-field-label" htmlFor={`${fieldId}-composer-placeholder`}>
                        Composer example
                      </label>
                      <p className="dir-field-help" id={`${fieldId}-composer-placeholder-hint`}>
                        Shown in an empty chat box for this agent. Never sent.
                      </p>
                      {options.chat.composerExample}
                    </div>
                    <div className="dir-create-switch-row">
                      <div className="dir-agent-setting-copy">
                        <label className="dir-agent-setting-label" htmlFor={`${fieldId}-hidden`}>
                          Hide from the new-chat list
                        </label>
                        <span className="dir-agent-setting-hint" id={`${fieldId}-hidden-hint`}>
                          Still usable as a base for other agents.
                        </span>
                      </div>
                      {options.chat.hidden}
                    </div>
                  </div>
                </CreateOption>
              </div>
            </section>
          ) : null}
        </div>
      </div>

      <footer className="dir-create-foot">
        <div className="dir-create-column dir-create-foot-row">
          <p
            className="dir-create-status"
            data-tone={saveError ? 'alert' : undefined}
            role={saveError ? 'alert' : 'status'}
          >
            {status}
          </p>
          <div className="dir-create-actions">
            {stepIndex === 0 ? (
              onCancel ? (
                <ShadcnButton variant="ghost" size="sm" disabled={saving} onClick={onCancel}>
                  Cancel
                </ShadcnButton>
              ) : null
            ) : (
              <ShadcnButton variant="ghost" size="sm" disabled={saving} onClick={() => goTo(stepIndex - 1)}>
                Back
              </ShadcnButton>
            )}
            {last ? (
              <ShadcnButton size="sm" disabled={!canCreate} onClick={onSave}>
                {saving ? 'Creating…' : saveError ? 'Try again' : 'Create agent'}
                <ShadcnKbdGroup className="dir-savebar-kbd" aria-hidden>
                  <ShadcnKbd>⌘</ShadcnKbd>
                  <ShadcnKbd>S</ShadcnKbd>
                </ShadcnKbdGroup>
              </ShadcnButton>
            ) : (
              <ShadcnButton size="sm" disabled={!nameOk || saving} onClick={() => goTo(stepIndex + 1)}>
                Next
                <ChevronRight aria-hidden />
              </ShadcnButton>
            )}
          </div>
        </div>
      </footer>
    </div>
  )
}
