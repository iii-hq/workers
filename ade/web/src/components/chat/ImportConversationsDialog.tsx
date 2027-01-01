import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import {
  ArrowLeft,
  Bot,
  Check,
  CircleCheck,
  Copy,
  FilePen,
  FileText,
  FolderX,
  Globe,
  Info,
  ListChecks,
  Loader2,
  type LucideIcon,
  MessagesSquare,
  Plug,
  RotateCw,
  Search,
  SearchX,
  SquareTerminal,
  TriangleAlert,
  Wrench,
} from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Checkbox } from '@/components/ui/Checkbox'
import {
  FormDialogDescription,
  FormDialogTitle,
  PanelDialogContent,
} from '@/components/ui/FormDialog'
import { Input } from '@/components/ui/Input'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { Select, type SelectOption } from '@/components/ui/Select'
import { Skeleton } from '@/components/ui/Skeleton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { copyTextToClipboard } from '@/lib/clipboard'
import {
  type AgentSession,
  type AgentSessionPreview,
  type AgentSessions,
  attachSession,
  type ConversationPreview,
  type ConversationSource,
  continueHarness,
  conversationSources,
  conversationTitle,
  type Discovery,
  discoverConversations,
  discoveryNotices,
  type ExternalConversation,
  homePath,
  importConversation,
  listAgentSessions,
  listedHarnesses,
  openElsewhereNote,
  type PreviewMessage,
  previewAgentSession,
  previewConversation,
  previewNotices,
  projectName,
  promptText,
  searchSessions,
  sessionConversation,
  sessionsHome,
  titleFromPrompt,
} from '@/lib/conversation-import'
import { errText } from '@/lib/errors'
import {
  type HarnessEntry,
  harnessEntry,
  refreshHarnessCatalog,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { usePhoneBack } from '@/lib/phone-shell'
import { expandHome } from '@/lib/project-index'
import { formatElapsed } from '@/lib/relative-time'
import { cn } from '@/lib/utils'
import { withoutSecrets } from '@/lib/without-secrets'
import { HarnessMark } from './HarnessMark'
import './import-conversations.css'

/*
 * Import conversations: one calm column of choices and a quiet preview
 * beside it, in the shape of an importer (Linear, Arc's "import from
 * browser"). Pick a source, tick conversations, read enough of the one in
 * focus to recognise it, import. Notices that are true of every history
 * (what the import leaves behind, the preview window, unreadable files) are
 * said once, in muted type; warn tone is kept for a real problem with the
 * history on screen.
 *
 * The body is a container: from @2xl it is list + preview side by side,
 * below that (a phone, a narrow pane) the preview is a second step with a
 * way back.
 */

const SOURCE_OPTIONS = (
  Object.keys(conversationSources) as ConversationSource[]
).map((value) => ({ value, label: conversationSources[value] }))
const SEARCH_DEBOUNCE_MS = 250

/** What one import run ended up doing, announced when it ends. */
export interface ImportSummary {
  imported: number
  messages: number
  commands: number
  failed: number
  lastSessionId: string | null
}

function plural(count: number, one: string, many = `${one}s`): string {
  return `${count} ${count === 1 ? one : many}`
}

/** `verb` is `Continued` for a listed run: its chats are bound to the agent's sessions, not copies. */
export function summaryText(
  value: ImportSummary,
  verb: 'Imported' | 'Continued' = 'Imported',
): string {
  const failures = value.failed === 0 ? '' : ` · ${value.failed} failed`
  if (value.imported === 0) return `Nothing ${verb.toLowerCase()}${failures}`
  const commands =
    value.commands === 0 ? '' : ` · ${plural(value.commands, 'command')}`
  const messages =
    value.messages === 0 ? '' : ` · ${plural(value.messages, 'message')}`
  return `${verb} ${plural(value.imported, 'chat')}${messages}${commands}${failures}`
}

/** "2h ago" for a source timestamp, in the sidebar's own elapsed copy. */
export function whenLabel(timestamp: number, now = Date.now()): string {
  const elapsed = formatElapsed(timestamp, now)
  if (elapsed === null) return ''
  return elapsed === 'just now' ? elapsed : `${elapsed} ago`
}

/**
 * The list with the next page appended. The server pages by offset into a list ordered by
 * modification time, so a history that is still being written can shift a conversation onto
 * the following page: keep each one once.
 */
export function mergePages(current: Discovery, page: Discovery): Discovery {
  const known = new Set(current.conversations.map((c) => c.id))
  const before = current.skipped_histories ?? []
  const skipped = new Set(before.map((h) => h.id))
  const listed = page.skipped_histories ?? []
  const added = listed.filter((h) => !skipped.has(h.id))
  return {
    ...page,
    skipped:
      (current.skipped ?? 0) +
      (page.skipped ?? 0) -
      (listed.length - added.length),
    skipped_histories: [...before, ...added],
    conversations: [
      ...current.conversations,
      ...page.conversations.filter((c) => !known.has(c.id)),
    ],
  }
}

function basename(path: string): string {
  return (
    path
      .split(/[\\/]+/)
      .filter(Boolean)
      .pop() ?? path
  )
}

function firstString(
  input: Record<string, unknown>,
  keys: readonly string[],
): string {
  for (const key of keys) {
    const value = input[key]
    if (typeof value === 'string' && value.trim()) return value.trim()
  }
  return ''
}

export type CallKind =
  | 'run'
  | 'read'
  | 'edit'
  | 'search'
  | 'fetch'
  | 'delegate'
  | 'plan'
  | 'mcp'
  | 'other'

/**
 * One call as a single quiet line: what kind of thing it did, a verb, and
 * the argument that says the most (the command, the file, the query).
 */
export function callSummary(
  functionId: string,
  input: unknown,
): { kind: CallKind; verb: string; detail: string } {
  const args =
    input !== null && typeof input === 'object' && !Array.isArray(input)
      ? (input as Record<string, unknown>)
      : {}
  // Agents prefix most commands with a `cd` into the project: the rest is the command.
  const commandLine = (raw: string): string =>
    raw
      .replace(/^cd\s+("[^"]*"|'[^']*'|\S+)\s*(?:&&|;)\s*/, '')
      .split('\n')[0]
      ?.trim() ?? ''
  if (functionId.startsWith('agent::')) {
    // An ACP agent's call, named by its ACP kind; the title is never the verb.
    const kind = functionId.slice('agent::'.length)
    const path = firstString(args, ['path'])
    const title = firstString(args, ['title'])
    const command = commandLine(firstString(args, ['command']))
    const detail = path ? basename(path) : title
    switch (kind) {
      case 'execute':
        return command
          ? { kind: 'run', verb: 'Ran', detail: command }
          : { kind: 'run', verb: 'Ran a command', detail }
      case 'read':
        return { kind: 'read', verb: 'Read', detail }
      case 'edit':
        return { kind: 'edit', verb: 'Edited', detail }
      case 'delete':
        return { kind: 'edit', verb: 'Deleted', detail }
      case 'move':
        return { kind: 'edit', verb: 'Moved', detail }
      case 'search':
        return { kind: 'search', verb: 'Searched', detail }
      case 'fetch':
        return { kind: 'fetch', verb: 'Fetched', detail }
      case 'plan':
        return { kind: 'plan', verb: 'Updated the plan', detail }
      default:
        return { kind: 'other', verb: 'Used a tool', detail }
    }
  }
  const id = functionId.toLowerCase()
  if (['exec', 'bash', 'shell', 'local_shell', 'exec_command'].includes(id)) {
    const command = commandLine(firstString(args, ['command', 'cmd']))
    return command
      ? { kind: 'run', verb: 'Ran', detail: command }
      : { kind: 'run', verb: 'Ran a command', detail: '' }
  }
  if (['read', 'read_file', 'view', 'notebookread'].includes(id)) {
    const path = firstString(args, ['file_path', 'path', 'notebook_path'])
    return path
      ? { kind: 'read', verb: 'Read', detail: basename(path) }
      : { kind: 'read', verb: 'Read a file', detail: '' }
  }
  if (
    [
      'edit',
      'write',
      'multiedit',
      'notebookedit',
      'apply_patch',
      'str_replace',
    ].includes(id)
  ) {
    let path = firstString(args, ['file_path', 'path', 'notebook_path'])
    let more = 0
    const changes = args.changes
    if (!path && changes && typeof changes === 'object') {
      const paths = Array.isArray(changes)
        ? changes
            .map((change) =>
              change && typeof change === 'object'
                ? firstString(change as Record<string, unknown>, ['path'])
                : '',
            )
            .filter(Boolean)
        : Object.keys(changes)
      path = paths[0] ?? ''
      more = Math.max(0, paths.length - 1)
    }
    const detail = path
      ? `${basename(path)}${more > 0 ? ` and ${plural(more, 'more file', 'more files')}` : ''}`
      : ''
    return { kind: 'edit', verb: detail ? 'Edited' : 'Edited files', detail }
  }
  if (['grep', 'glob', 'web_search', 'websearch', 'search'].includes(id)) {
    return {
      kind: 'search',
      verb: 'Searched',
      detail: firstString(args, ['pattern', 'query', 'q']),
    }
  }
  if (['webfetch', 'fetch', 'web_fetch'].includes(id)) {
    return {
      kind: 'fetch',
      verb: 'Fetched',
      detail: firstString(args, ['url']),
    }
  }
  if (['task', 'agent', 'spawn_agent'].includes(id)) {
    return {
      kind: 'delegate',
      verb: 'Delegated',
      detail: firstString(args, ['description', 'prompt']),
    }
  }
  if (['update_plan', 'todowrite'].includes(id)) {
    return { kind: 'plan', verb: 'Updated the plan', detail: '' }
  }
  const mcp =
    /^mcp__(.+?)__(.+)$/.exec(functionId) ?? /^(.+?)::(.+)$/.exec(functionId)
  if (mcp) {
    return { kind: 'mcp', verb: mcp[2], detail: mcp[1] }
  }
  const name = Object.keys(args).find((key) => firstString(args, [key])) ?? ''
  const detail = withoutSecrets(firstString(args, [name]), name)
  return { kind: 'other', verb: functionId, detail }
}

const CALL_ICON: Record<CallKind, LucideIcon> = {
  run: SquareTerminal,
  read: FileText,
  edit: FilePen,
  search: Search,
  fetch: Globe,
  delegate: Bot,
  plan: ListChecks,
  mcp: Plug,
  other: Wrench,
}

export type PreviewRow =
  | { kind: 'text'; id: string; role: 'user' | 'assistant'; text: string }
  | {
      kind: 'call'
      id: string
      functionId: string
      call: CallKind
      verb: string
      detail: string
      failed: boolean
    }

/**
 * The preview in reading order: text turns, and one call row per call placed
 * where the call happened, carrying the recorded result's outcome. A result
 * whose call is missing from the window still shows as a row. A prompt shows
 * only the person's own words; a turn that was all injected context is left
 * out.
 */
export function previewRows(messages: PreviewMessage[]): PreviewRow[] {
  const results = new Map<string, PreviewMessage>()
  for (const message of messages) {
    if (message.role === 'function_result' && message.call_id) {
      results.set(message.call_id, message)
    }
  }
  const claimed = new Set<string>()
  const rows: PreviewRow[] = []
  for (const message of messages) {
    if (message.role === 'function_result') {
      if (message.call_id && claimed.has(message.call_id)) continue
      const functionId = message.function_id ?? 'tool'
      const summary = callSummary(functionId, null)
      rows.push({
        kind: 'call',
        id: message.id,
        functionId,
        call: summary.kind,
        verb: summary.verb,
        detail: summary.detail,
        failed: message.is_error === true,
      })
      continue
    }
    const text =
      message.role === 'user' ? promptText(message.text) : message.text.trim()
    if (text) {
      rows.push({ kind: 'text', id: message.id, role: message.role, text })
    }
    for (const call of message.calls ?? []) {
      claimed.add(call.id)
      const summary = callSummary(call.function_id, call.arguments)
      rows.push({
        kind: 'call',
        id: `${message.id}:${call.id}`,
        functionId: call.function_id,
        call: summary.kind,
        verb: summary.verb,
        detail: withoutSecrets(summary.detail),
        failed: results.get(call.id)?.is_error === true,
      })
    }
  }
  return rows
}

export function previewCounts(messages: PreviewMessage[]): {
  messages: number
  commands: number
} {
  let text = 0
  let commands = 0
  for (const message of messages) {
    if (message.role === 'function_result') commands += 1
    else if (message.text.trim()) text += 1
  }
  return { messages: text, commands }
}

/** What the preview pane shows: a file's preview, or the messages a listed session's agent replayed. */
export type PaneContent = Omit<ConversationPreview, 'conversation'>

/**
 * The preview's title: the listed one when it reads as words, else the
 * first prompt of a preview that starts at the beginning, else the project
 * and day the listing fell back to.
 */
export function previewTitle(
  conversation: Omit<ExternalConversation, 'source'>,
  preview: PaneContent | null,
): string {
  if (titleFromPrompt(conversation.title))
    return conversationTitle(conversation)
  if (preview && !previewNotices(preview).truncated) {
    for (const message of preview.messages) {
      if (message.role !== 'user') continue
      const title = titleFromPrompt(message.text)
      if (title) return title
    }
  }
  return conversationTitle(conversation)
}

type RowStatus = 'queued' | 'importing' | 'done' | 'failed'

/** A `listed` row continues the agent's own session, so it says "Continued", as the footer does. */
function RowStatusLabel({
  status,
  listed,
}: {
  status: RowStatus
  listed?: boolean
}) {
  if (status === 'importing') {
    return (
      <span className="flex items-center gap-1.5 text-body text-ink-faint">
        <Loader2
          className="size-4 animate-spin motion-reduce:animate-none"
          aria-hidden
        />
        {listed ? 'Continuing' : 'Importing'}
      </span>
    )
  }
  if (status === 'done') {
    return (
      <span className="flex items-center gap-1.5 text-body text-ok">
        <CircleCheck className="size-4" aria-hidden />
        {listed ? 'Continued' : 'Imported'}
      </span>
    )
  }
  if (status === 'failed') {
    return (
      <span className="flex items-center gap-1.5 text-body text-alert">
        <TriangleAlert className="size-4" aria-hidden />
        Failed
      </span>
    )
  }
  return <span className="text-body text-ink-faint">Queued</span>
}

export function HistoryRow({
  conversation,
  listed,
  previewable,
  selected,
  open,
  page = false,
  status,
  failure,
  busy,
  now,
  onToggle,
  onOpen,
  onKeyDown,
}: {
  conversation: Omit<ExternalConversation, 'source'>
  /** A listed source's row: it shows the whole folder (`homePath(cwd)`), since a listed source spans many folders and the row's folder becomes the chat's, and its button ticks the row unless it is `previewable`. */
  listed?: boolean
  /** A listed row whose agent can replay it: it behaves as a file row (its button opens the preview, `aria-current` when open, no `aria-pressed`). */
  previewable?: boolean
  selected: boolean
  open: boolean
  /** The list has the page to itself: no preview beside it to point at. */
  page?: boolean
  status?: RowStatus
  failure?: string
  busy: boolean
  now?: number
  onToggle: () => void
  onOpen: () => void
  onKeyDown?: (event: KeyboardEvent<HTMLButtonElement>) => void
}) {
  useDateTimeFormat()
  const title = conversationTitle(conversation)
  const project = projectName(conversation.cwd)
  const meta = [
    listed
      ? conversation.cwd && homePath(conversation.cwd)
      : // A title that fell back to the project already names it.
        project && !title.startsWith(`${project} · `)
        ? project
        : null,
    whenLabel(conversation.updated_at, now),
    conversation.message_count === undefined
      ? null
      : plural(conversation.message_count, 'message'),
  ].filter(Boolean)
  return (
    <div
      data-import-row={conversation.id}
      data-selected={selected || undefined}
      data-open={open || undefined}
      data-status={status}
      className={cn(
        'import-row iii-ui-motion-control group/row flex items-start gap-3 rounded-md px-3 py-2.5 pointer-coarse:px-4 transition-colors hover:bg-surface-hover has-[[data-row-button]:focus-visible]:ring-3 has-[[data-row-button]:focus-visible]:ring-ring/50',
        open && !page && 'bg-surface-selected hover:bg-surface-active',
      )}
    >
      {/* The box only selects; the rest of the row opens the preview. */}
      <Checkbox
        className="mt-px shrink-0"
        checked={selected}
        disabled={busy}
        aria-label={`Select ${title}`}
        onChange={onToggle}
      />
      {/* The row draws the focus ring around the whole row. */}
      <Pressable
        data-row-button
        tabIndex={open ? 0 : -1}
        onClick={onOpen}
        onKeyDown={onKeyDown}
        aria-current={listed && !previewable ? undefined : open || undefined}
        aria-pressed={listed && !previewable ? selected : undefined}
        className="min-w-0 flex-1 text-left focus-visible:ring-0"
      >
        <span className="block truncate font-inter text-sm leading-5 text-ink pointer-coarse:text-base">
          {title}
        </span>
        <span className="mt-0.5 block truncate font-inter text-body leading-5 text-ink-faint tabular-nums">
          {meta.join(' · ')}
        </span>
        {failure ? (
          <span
            title={failure}
            className="mt-0.5 line-clamp-3 font-inter text-body leading-5 text-alert"
          >
            {failure}
          </span>
        ) : null}
      </Pressable>
      {status ? (
        <span className="mt-0.5 shrink-0">
          <RowStatusLabel status={status} listed={listed} />
        </span>
      ) : null}
    </div>
  )
}

function SkeletonRows() {
  return (
    <div aria-hidden className="flex flex-col">
      {[0.82, 0.64, 0.74, 0.56, 0.68].map((width, index) => (
        <div
          // biome-ignore lint/suspicious/noArrayIndexKey: a fixed placeholder list.
          key={index}
          className="flex items-start gap-3 px-3 py-2.5"
          style={{ opacity: 1 - index * 0.16 }}
        >
          <Skeleton className="size-4.5" />
          <div className="min-w-0 flex-1 pt-0.5">
            <Skeleton
              className="block h-3"
              style={{ width: `${width * 100}%` }}
            />
            <Skeleton className="mt-2 block h-2.5 w-2/5" />
          </div>
        </div>
      ))}
    </div>
  )
}

function PreviewSkeleton() {
  return (
    <div aria-hidden className="flex flex-col gap-5">
      <div className="ml-auto w-3/5 rounded-xl bg-surface px-3.5 py-3">
        <Skeleton className="block h-2.5 w-full" />
        <Skeleton className="mt-2 block h-2.5 w-2/3" />
      </div>
      <div className="flex flex-col gap-2">
        <Skeleton className="block h-2.5 w-full" />
        <Skeleton className="block h-2.5 w-11/12" />
        <Skeleton className="block w-3/5 h-2.5" />
      </div>
      <div className="flex flex-col gap-2.5">
        <Skeleton className="block h-2.5 w-1/2" />
        <Skeleton className="block h-2.5 w-2/5" />
      </div>
    </div>
  )
}

/** A centred placeholder: a soft glyph tile, one line of title, one of help, actions. */
function Placeholder({
  icon: Icon,
  tone = 'quiet',
  title,
  children,
  actions,
  role,
}: {
  icon: LucideIcon
  tone?: 'quiet' | 'alert'
  title: string
  children?: ReactNode
  actions?: ReactNode
  role?: 'alert' | 'status'
}) {
  return (
    <div
      role={role}
      className="mx-auto flex h-full w-full max-w-sm flex-col items-center justify-center px-4 py-8 text-center font-inter"
    >
      <span
        className={cn(
          'mb-3 flex size-10 items-center justify-center rounded-lg',
          tone === 'alert'
            ? 'bg-alert-muted text-alert'
            : 'bg-muted text-ink-faint',
        )}
      >
        <Icon className="size-5" aria-hidden />
      </span>
      <p className="text-sm font-medium text-ink">{title}</p>
      {children ? (
        <div className="mt-1 w-full text-body leading-5 text-ink-faint">
          {children}
        </div>
      ) : null}
      {actions ? (
        <div className="mt-4 flex flex-wrap justify-center gap-2">
          {actions}
        </div>
      ) : null}
    </div>
  )
}

/** Why histories are not in the list, a reason a line. */
function SkippedReasons({ reasons }: { reasons: string[] }) {
  return (
    <span className="block">
      {reasons.length > 0
        ? reasons.map((reason) => (
            <span key={reason} className="block">
              {reason}
            </span>
          ))
        : 'Empty, unsupported or unreadable histories are left out'}
    </span>
  )
}

function TextRow({
  role,
  text,
  sourceLabel,
}: {
  role: 'user' | 'assistant'
  text: string
  sourceLabel: string
}) {
  if (role === 'user') {
    return (
      <article
        data-preview-role="user"
        aria-label="You"
        className="my-3 ml-auto w-fit max-w-[85%] rounded-xl bg-muted px-3.5 py-2.5"
      >
        <p className="line-clamp-6 whitespace-pre-wrap break-words font-inter text-sm leading-6 text-ink">
          {text}
        </p>
      </article>
    )
  }
  return (
    <article
      data-preview-role="assistant"
      aria-label={sourceLabel}
      className="my-3"
    >
      <p className="line-clamp-8 whitespace-pre-wrap break-words font-inter text-sm leading-6 text-ink">
        {text}
      </p>
    </article>
  )
}

/** One call as a quiet line: glyph, verb, the argument that matters in mono. */
function CallRow({
  functionId,
  call,
  verb,
  detail,
  failed,
}: {
  functionId: string
  call: CallKind
  verb: string
  detail: string
  failed: boolean
}) {
  const Icon = CALL_ICON[call]
  return (
    <div
      data-preview-role="function-call"
      data-function-id={functionId}
      data-function-status={failed ? 'error' : 'done'}
      className="flex h-7 min-w-0 items-center gap-2 font-inter text-body text-ink-faint"
    >
      {/* A failed call only tints its glyph: shells exit non-zero all the
 time, and a column of red labels would outshout the transcript. */}
      <Icon
        className={cn('size-4 shrink-0', failed && 'text-alert/80')}
        aria-hidden
      />
      <span className="shrink-0">{verb}</span>
      {detail ? (
        <span className="min-w-0 truncate font-geist-mono text-xs">
          {detail}
        </span>
      ) : null}
      {failed ? <span className="sr-only">(failed)</span> : null}
    </div>
  )
}

export function PreviewPane({
  sourceLabel,
  conversation,
  preview,
  error,
  loading,
  selected,
  busy,
  continuing,
  onToggle,
  onBack,
  listed,
  unsupported,
  continued,
  onRetry,
}: {
  /** Who speaks: `conversationSources[source]`, or the agent's name. */
  sourceLabel: string
  conversation: Omit<ExternalConversation, 'source'> | null
  preview: PaneContent | null
  error: string
  loading: boolean
  selected?: boolean
  busy?: boolean
  /** The import continues the agent's session, so the chat runs in the session's own folder. */
  continuing?: boolean
  onToggle?: () => void
  onBack?: () => void
  /** The previewed row is an agent's listed session: its own words for each state. */
  listed?: boolean
  /** listed: the agent's sentence when it does not replay sessions. */
  unsupported?: string
  /** listed: the session was continued in a chat by this dialog's run. */
  continued?: boolean
  /** listed: asks the agent again after a failed replay. */
  onRetry?: () => void
}) {
  useDateTimeFormat()
  const rows = useMemo(
    () => (preview ? previewRows(preview.messages) : []),
    [preview],
  )
  const notices = preview ? previewNotices(preview) : null
  const shown = preview ? previewCounts(preview.messages) : null
  const total =
    conversation?.message_count !== undefined
      ? {
          messages: conversation.message_count,
          commands: conversation.command_count ?? 0,
        }
      : shown && !notices?.truncated
        ? shown
        : null
  const title = conversation ? previewTitle(conversation, preview) : ''
  const launchCwd = continuing ? conversation?.launch_cwd : undefined
  const project = projectName(launchCwd ?? conversation?.cwd)
  return (
    <section
      aria-label="Preview"
      className="flex min-h-0 flex-1 flex-col overflow-hidden"
    >
      {conversation ? (
        <header className="shrink-0 border-b border-edge px-5 pt-3 pb-2.5">
          <div className="flex items-start gap-2">
            {onBack ? (
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      className="-mt-0.5 -ml-1.5 shrink-0 @2xl:hidden"
                      aria-label="Back to chats"
                      onClick={onBack}
                    >
                      <ArrowLeft />
                    </Button>
                  }
                />
                <TooltipContent side="bottom">Back to chats</TooltipContent>
              </Tooltip>
            ) : null}
            <h3 className="line-clamp-2 min-w-0 flex-1 font-inter text-sm font-semibold leading-6 text-ink">
              {title}
            </h3>
            {onToggle ? (
              // The list's own box is out of sight on the preview step.
              <span className="shrink-0 @2xl:hidden">
                <Checkbox
                  checked={selected === true}
                  disabled={busy}
                  aria-label={`Select ${title}`}
                  onChange={onToggle}
                />
              </span>
            ) : null}
          </div>
          <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 font-inter text-body leading-5 text-ink-faint">
            <Tooltip>
              <TooltipTrigger
                render={
                  <span className="inline-flex max-w-[16rem] items-center gap-1.5 rounded-md bg-surface px-1.5 py-0.5 text-xs font-medium text-ink-faint">
                    <FolderGlyph />
                    <span className="truncate">{project ?? 'No project'}</span>
                  </span>
                }
              />
              <TooltipContent side="bottom">
                {launchCwd
                  ? `Continues in ${launchCwd}`
                  : continuing
                    ? 'This history does not name the folder it started in, so it cannot be continued: turn off Continue to import a copy'
                    : (conversation.cwd ?? 'No project recorded')}
              </TooltipContent>
            </Tooltip>
            {Number.isFinite(conversation.updated_at) ? (
              <span className="tabular-nums">
                {formatDateTime(conversation.updated_at, {
                  date: { month: 'short', day: 'numeric' },
                  time: { hour: 'numeric', minute: '2-digit' },
                })}
              </span>
            ) : null}
            {total ? (
              <>
                <span aria-hidden>·</span>
                <span className="tabular-nums">
                  {plural(total.messages, 'message')}
                  {total.commands > 0
                    ? ` · ${plural(total.commands, 'command')}`
                    : ''}
                </span>
              </>
            ) : null}
          </div>
        </header>
      ) : null}
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 py-3">
        {!conversation ? (
          <Placeholder icon={MessagesSquare} title="Nothing to preview">
            {listed
              ? 'Choose a session to read the end of it here.'
              : 'Choose a chat to read the end of it here.'}
          </Placeholder>
        ) : listed && continued ? (
          <Placeholder
            role="status"
            icon={MessagesSquare}
            title="Continued in a chat"
          >
            This session’s messages are in that chat.
          </Placeholder>
        ) : listed && unsupported ? (
          <Placeholder role="status" icon={MessagesSquare} title="No preview">
            {`${unsupported} The session can still be continued.`}
          </Placeholder>
        ) : error && listed ? (
          <Placeholder
            role="alert"
            icon={TriangleAlert}
            tone="alert"
            title={`${sourceLabel} could not replay this session`}
            actions={
              onRetry ? (
                <Button variant="secondary" onClick={onRetry}>
                  <RotateCw aria-hidden />
                  Try again
                </Button>
              ) : null
            }
          >
            <span className="break-all font-geist-mono text-xs">{error}</span>
          </Placeholder>
        ) : error ? (
          <Placeholder
            icon={TriangleAlert}
            tone="alert"
            title="Could not read this chat"
          >
            <span className="break-all font-geist-mono text-xs">{error}</span>
          </Placeholder>
        ) : loading || !preview || !notices || !shown ? (
          <>
            {listed && loading ? (
              <p
                role="status"
                className="flex items-center gap-1.5 text-body text-ink-faint"
              >
                <Loader2
                  className="size-4 animate-spin motion-reduce:animate-none"
                  aria-hidden
                />
                {`Asking ${sourceLabel} for this session's messages`}
              </p>
            ) : null}
            <PreviewSkeleton />
          </>
        ) : (
          <>
            {notices.truncated ? (
              <p className="mb-1 text-center font-inter text-xs text-ink-faint tabular-nums">
                {conversation.message_count !== undefined
                  ? `Showing the last ${shown.messages} of ${plural(conversation.message_count, 'message')}`
                  : 'Showing the latest activity'}
              </p>
            ) : null}
            {notices.problems.map((problem) => (
              <p
                key={problem}
                className="my-2 flex items-start gap-2 font-inter text-body leading-5 text-warn"
              >
                <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
                {problem}
              </p>
            ))}
            {rows.length === 0 ? (
              listed ? (
                <Placeholder
                  role="status"
                  icon={MessagesSquare}
                  title="Nothing to show"
                >
                  {`${sourceLabel} replayed no messages for this session.`}
                </Placeholder>
              ) : (
                <Placeholder icon={MessagesSquare} title="Nothing to import">
                  This chat has no messages or commands to bring across.
                </Placeholder>
              )
            ) : null}
            {rows.map((row) =>
              row.kind === 'text' ? (
                <TextRow
                  key={row.id}
                  role={row.role}
                  text={row.text}
                  sourceLabel={sourceLabel}
                />
              ) : (
                <CallRow
                  key={row.id}
                  functionId={row.functionId}
                  call={row.call}
                  verb={row.verb}
                  detail={row.detail}
                  failed={row.failed}
                />
              ),
            )}
          </>
        )}
      </div>
    </section>
  )
}

export function SourceUnavailable({
  source,
  directory,
  onSwitch,
  onRetry,
}: {
  source: ConversationSource
  directory?: string
  onSwitch: (next: ConversationSource) => void
  onRetry: () => void
}) {
  const other = SOURCE_OPTIONS.find((option) => option.value !== source)
  return (
    <Placeholder
      icon={FolderX}
      title={`No ${conversationSources[source]} history on this machine`}
      actions={
        <>
          {other ? (
            <Button variant="secondary" onClick={() => onSwitch(other.value)}>
              Try {other.label}
            </Button>
          ) : null}
          <Button variant="secondary" onClick={onRetry}>
            Check again
          </Button>
        </>
      }
    >
      ADE looked in{' '}
      {directory ? (
        <span className="font-geist-mono text-xs text-ink">
          {homePath(directory)}
        </span>
      ) : (
        'its history directory'
      )}{' '}
      and found nothing to read. When ADE runs in a container, that directory
      has to be mounted into it.
    </Placeholder>
  )
}

export function DiscoveryFailed({
  error,
  onRetry,
}: {
  error: string
  onRetry: () => void
}) {
  const [copied, setCopied] = useState(false)
  return (
    <Placeholder
      role="alert"
      icon={TriangleAlert}
      tone="alert"
      title="Could not read the history directory"
      actions={
        <>
          <Button variant="secondary" onClick={onRetry}>
            <RotateCw aria-hidden />
            Retry
          </Button>
          <Button
            variant="secondary"
            onClick={() => {
              void copyTextToClipboard(error).then((ok) => {
                if (!ok) return
                setCopied(true)
                window.setTimeout(() => setCopied(false), 1200)
              })
            }}
          >
            {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
            {copied ? 'Copied' : 'Copy error'}
          </Button>
        </>
      }
    >
      Nothing was imported or changed.
      <code className="mt-3 block break-all rounded-lg bg-surface px-3 py-2 text-left font-geist-mono text-xs leading-5 text-ink-faint">
        {error}
      </code>
    </Placeholder>
  )
}

export function SessionsUnavailable({
  agent,
  answer,
  onRetry,
}: {
  agent: string
  answer: Exclude<AgentSessions, { status: 'ok' }>
  onRetry: () => void
}) {
  if (answer.status === 'unsupported') {
    return <Placeholder role="status" icon={FolderX} title={answer.message} />
  }
  if (answer.status === 'sign_in') {
    return (
      <Placeholder
        role="status"
        icon={TriangleAlert}
        title={`Sign in to ${agent}`}
        actions={
          <Button variant="secondary" onClick={onRetry}>
            Check again
          </Button>
        }
      >
        {answer.message}
      </Placeholder>
    )
  }
  return (
    <Placeholder
      role="alert"
      icon={TriangleAlert}
      tone="alert"
      title={`${agent} could not list its sessions`}
      actions={
        <Button variant="secondary" onClick={onRetry}>
          <RotateCw aria-hidden />
          Retry
        </Button>
      }
    >
      {answer.message}
    </Placeholder>
  )
}

const LEFT_BEHIND =
  'Messages and commands come across; reasoning, attachments and subagents stay behind.'

export function ImportFooter({
  phase,
  selectedCount,
  canImport,
  progress,
  summary,
  onCancel,
  onImport,
  onImportMore,
  onRetryFailed,
  onOpen,
  continueIn,
  listedIn,
  phone = false,
}: {
  phase: 'browse' | 'importing' | 'done'
  selectedCount: number
  canImport: boolean
  progress: { done: number; total: number; title: string }
  summary: ImportSummary | null
  /** The agent the source's sessions can continue in; null when they cannot. */
  continueIn: {
    name: string
    /** What to do about a session still open elsewhere. */
    openElsewhere: string
    checked: boolean
    onChange: (checked: boolean) => void
  } | null
  /** The agent a listed source's sessions continue in: every row continues, so there is no choice. */
  listedIn?: string
  /** A page of its own: wide buttons, and its header already goes back. */
  phone?: boolean
  onCancel: () => void
  onImport: () => void
  onImportMore: () => void
  onRetryFailed: () => void
  onOpen: () => void
}) {
  const size = phone ? 'touch' : 'lg'
  if (phase === 'importing') {
    const percent =
      progress.total === 0
        ? 0
        : Math.round((progress.done / progress.total) * 100)
    return (
      <div className="flex items-center gap-4 font-inter" role="status">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-baseline gap-2 text-sm">
            <span className="shrink-0 font-medium text-ink tabular-nums">
              {listedIn ? 'Continuing' : 'Importing'}{' '}
              {Math.min(progress.done + 1, progress.total)} of {progress.total}
            </span>
            <span className="truncate text-body text-ink-faint">
              {progress.title}
            </span>
          </div>
          <div className="mt-2 h-1 overflow-hidden rounded-full bg-surface">
            <div
              className="iii-ui-motion-control h-1 rounded-full bg-primary transition-[width]"
              style={{ width: `${percent}%` }}
            />
          </div>
        </div>
      </div>
    )
  }
  if (phase === 'done' && summary) {
    const outcome =
      summary.imported === 0 ? 'none' : summary.failed > 0 ? 'partial' : 'all'
    return (
      <div className="flex flex-wrap items-center gap-x-4 gap-y-3 font-inter">
        <p
          role={outcome === 'none' ? 'alert' : 'status'}
          className="flex min-w-[14rem] flex-1 items-center gap-2 text-sm text-ink"
        >
          {outcome === 'all' ? (
            <CircleCheck className="size-4 shrink-0 text-ok" aria-hidden />
          ) : (
            <TriangleAlert
              className={cn(
                'size-4 shrink-0',
                outcome === 'none' ? 'text-alert' : 'text-attention',
              )}
              aria-hidden
            />
          )}
          {summaryText(summary, listedIn ? 'Continued' : 'Imported')}
        </p>
        <div
          className={cn(
            'flex items-center gap-2',
            phone ? 'w-full *:flex-1' : 'shrink-0',
          )}
        >
          <Button size={size} variant="secondary" onClick={onImportMore}>
            Import more
          </Button>
          {summary.lastSessionId ? (
            <Button size={size} onClick={onOpen}>
              {summary.imported > 1
                ? `Open last ${listedIn ? 'continued' : 'imported'}`
                : 'Open chat'}
            </Button>
          ) : (
            <Button size={size} onClick={onRetryFailed}>
              Retry failed
            </Button>
          )}
        </div>
      </div>
    )
  }
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-3 font-inter">
      <div className="flex min-w-[16rem] flex-1 flex-col items-start gap-0.5">
        {continueIn ? (
          <Checkbox
            label={
              <span className="font-medium">
                {`Continue in ${continueIn.name}`}
              </span>
            }
            checked={continueIn.checked}
            onChange={(event) =>
              continueIn.onChange(event.currentTarget.checked)
            }
          />
        ) : null}
        <p
          className={cn(
            'text-body leading-5 text-ink-faint',
            // Under the words of the box it explains.
            continueIn && 'pl-6',
          )}
        >
          {listedIn
            ? `Each chat opens with the session's earlier messages when ${listedIn} can replay them, and ${listedIn} picks the session up with everything it remembers. Close the session where it is open first.`
            : continueIn?.checked
              ? phone
                ? continueIn.openElsewhere
                : `${continueIn.name} picks each session up with everything it remembers. ${continueIn.openElsewhere}`
              : LEFT_BEHIND}
        </p>
      </div>
      <div
        className={cn(
          'flex items-center gap-2',
          phone ? 'w-full *:flex-1' : 'ml-auto shrink-0',
        )}
      >
        {phone ? null : (
          <Button size={size} variant="secondary" onClick={onCancel}>
            Cancel
          </Button>
        )}
        <Button size={size} disabled={!canImport} onClick={onImport}>
          {listedIn
            ? selectedCount > 1
              ? `Continue ${selectedCount} in ${listedIn}`
              : `Continue in ${listedIn}`
            : selectedCount === 0
              ? 'Import'
              : `Import ${plural(selectedCount, 'chat')}`}
        </Button>
      </div>
    </div>
  )
}

// Session ids are the agent's own: two agents can list the same one.
function previewKey(harness: string, id: string): string {
  return `${harness} ${id}`
}

/** An agent that does not replay says so once, for all its sessions. */
function cachedPreview(
  cache: Map<string, AgentSessionPreview>,
  harness: string,
  id: string,
): AgentSessionPreview | undefined {
  return cache.get(harness) ?? cache.get(previewKey(harness, id))
}

export function ImportConversationsDialog({
  open,
  onOpenChange,
  onImported,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  onImported: (id: string) => void
}) {
  const [source, setSource] = useState<ConversationSource>('codex')
  // The listed source picked; null means the file source `source`.
  const [pickedAgent, setPickedAgent] = useState<HarnessEntry | null>(null)
  const agentId = pickedAgent?.id ?? null
  const [sessions, setSessions] = useState<AgentSessions | null>(null)
  const [folderDraft, setFolderDraft] = useState('')
  const [folder, setFolder] = useState('')
  const [query, setQuery] = useState('')
  const [search, setSearch] = useState('')
  const [retry, setRetry] = useState(0)
  const generation = useRef(0)
  const listRef = useRef<HTMLElement>(null)
  const folderRef = useRef<HTMLInputElement>(null)
  // A relist asked from the folder field or a retry disables the field and unmounts the retry: focus goes back to the field once the answer is in.
  const refocusFolder = useRef(false)
  const [discovery, setDiscovery] = useState<Discovery | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [openId, setOpenId] = useState<string | null>(null)
  // Below @2xl the preview is a step of its own; wider, both show.
  const [step, setStep] = useState<'list' | 'preview'>('list')
  // The preview column, focused when Try again unmounts itself and the list is out of sight.
  const paneRef = useRef<HTMLDivElement>(null)
  // Below @2xl a step hides the other column and the control that had focus in it: what takes the focus once the step shows.
  const stepFocus = useRef<'pane' | 'row' | null>(null)
  const rowButton = (id: string | null) =>
    id === null
      ? null
      : (listRef.current?.querySelector<HTMLButtonElement>(
          `[data-import-row="${CSS.escape(id)}"] [data-row-button]`,
        ) ?? null)
  const [preview, setPreview] = useState<ConversationPreview | null>(null)
  const [previewError, setPreviewError] = useState('')
  const [previewLoading, setPreviewLoading] = useState(false)
  const [phase, setPhase] = useState<'browse' | 'importing' | 'done'>('browse')
  const [status, setStatus] = useState<Record<string, RowStatus>>({})
  const [failures, setFailures] = useState<Record<string, string>>({})
  const [progress, setProgress] = useState({ done: 0, total: 0, title: '' })
  const [summary, setSummary] = useState<ImportSummary | null>(null)
  const busy = phase === 'importing'
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  // The dialog stays mounted while closed: read the engine only while it is open.
  const caps = useChatCapabilities(open)
  const catalog = useHarnessCatalog(open && caps.harnesses)
  const agent = continueHarness(source, catalog, caps.adoptHarnesses)
  const present = listedHarnesses(catalog, caps.sessionHarnesses)
  // A run keeps its agent on screen, also one that left the catalogue mid-run.
  const listed =
    busy && pickedAgent && !present.some((h) => h.id === pickedAgent.id)
      ? [...present, pickedAgent]
      : present
  const listedAgent = listed.find((h) => h.id === agentId) ?? null
  const listedAgentId = listedAgent?.id ?? null
  const sourceOptions: SelectOption<string>[] = [
    ...SOURCE_OPTIONS,
    ...listed.map((h) => ({ value: h.id, label: h.name })),
  ]
  const [continueInAgent, setContinueInAgent] = useState(true)
  const continuing = agent !== null && continueInAgent
  const previewable =
    listedAgent !== null &&
    caps.sessionPreview &&
    listedAgent.worker === 'acp-client'
  // The person opened a row since the list last started: the dialog's own pick of the first row asks no agent.
  const [previewOpened, setPreviewOpened] = useState(false)
  // `ok` and `continued` answers under previewKey(harness, id), `unsupported` under the harness alone.
  const previewCache = useRef(new Map<string, AgentSessionPreview>())
  // The last answer that landed (the only home of a failed one); setting it re-renders after a cache write.
  const [shownPreview, setShownPreview] = useState<{
    key: string
    answer: AgentSessionPreview
  } | null>(null)
  // Each replay starts the agent: one at a time per dialog.
  const previewChain = useRef<Promise<void>>(Promise.resolve())
  const previewGeneration = useRef(0)
  const previewWanted = useRef<string | null>(null)
  // So a load queued twice for a failed row runs once.
  const previewLanded = useRef<string | null>(null)
  const [previewRetry, setPreviewRetry] = useState(0)

  function forgetPreviews() {
    previewCache.current.clear()
    previewGeneration.current += 1
    previewLanded.current = null
    setShownPreview(null)
  }

  // An agent that leaves the catalogue drops the dialog back to the file source, but never mid-run; it is not listed again until it is picked again.
  useEffect(() => {
    if (agentId !== null && !listedAgent) setPickedAgent(null)
  }, [agentId, listedAgent])

  // The catalogue is read once per tab; the person may have signed in since.
  useEffect(() => {
    if (open && caps.harnesses) void refreshHarnessCatalog()
  }, [open, caps.harnesses])

  // Search as you type: the server filters, so wait for the typing to settle.
  useEffect(() => {
    const timer = window.setTimeout(
      () => setSearch(query.trim()),
      SEARCH_DEBOUNCE_MS,
    )
    return () => window.clearTimeout(timer)
  }, [query])

  // biome-ignore lint/correctness/useExhaustiveDependencies: retry explicitly reruns the same discovery request.
  useEffect(() => {
    generation.current += 1
    if (!open) {
      // Closing forgets a picked agent: the next opening starts no agent until one is picked.
      setPickedAgent(null)
      forgetPreviews()
      setPreviewOpened(false)
      return
    }
    // Search must never reach the agent, and the file list never runs behind a picked one.
    if (agentId !== null) return
    let cancelled = false
    setLoading(true)
    // A new search keeps the current list on screen until the next one lands;
    // a new source (or a reopened dialog) starts from nothing.
    setDiscovery((value) => (value?.source === source ? value : null))
    setSelected(new Set())
    setStatus({})
    setFailures({})
    setSummary(null)
    setPhase('browse')
    setError('')
    void discoverConversations({ source, query: search })
      .then((value) => {
        if (cancelled) return
        setDiscovery(value)
        setOpenId((current) =>
          current && value.conversations.some((c) => c.id === current)
            ? current
            : (value.conversations[0]?.id ?? null),
        )
      })
      .catch((e) => {
        if (!cancelled) setError(errText(e))
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [open, source, search, retry, agentId])

  useEffect(() => {
    setPreview(null)
    setPreviewError('')
    if (!openId || !open || agentId !== null) {
      setPreviewLoading(false)
      return
    }
    let cancelled = false
    setPreviewLoading(true)
    void previewConversation(source, openId)
      .then((value) => {
        if (!cancelled) setPreview(value)
      })
      .catch((e) => {
        if (!cancelled) setPreviewError(errText(e))
      })
      .finally(() => {
        if (!cancelled) setPreviewLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [source, openId, open, agentId])

  useEffect(() => {
    if (loading || !refocusFolder.current) return
    refocusFolder.current = false
    folderRef.current?.focus()
  }, [loading])

  // biome-ignore lint/correctness/useExhaustiveDependencies: retry explicitly asks the agent again.
  useEffect(() => {
    if (!open || !listedAgentId) return
    let cancelled = false
    setPreviewOpened(false)
    setStep('list')
    setSelected(new Set())
    setStatus({})
    setFailures({})
    setSummary(null)
    setPhase('browse')
    setError('')
    setSessions(null) // unmounts SessionsUnavailable, so Retry and Check again are gone while the agent is asked
    setLoading(true)
    void listAgentSessions(listedAgentId, folder || undefined).then(
      (answer) => {
        if (cancelled) return
        setSessions(answer)
        setOpenId(
          answer.status === 'ok'
            ? (answer.sessions[0]?.agent_session_id ?? null)
            : null,
        )
        setLoading(false)
      },
    )
    return () => {
      cancelled = true
    }
  }, [open, listedAgentId, folder, retry])

  const conversations: Omit<ExternalConversation, 'source'>[] = listedAgent
    ? sessions?.status === 'ok'
      ? searchSessions(sessions.sessions, search).map(sessionConversation)
      : []
    : (discovery?.conversations ?? [])
  // Only PreviewPane reads it, and only for a file source.
  const openConversation =
    discovery?.conversations.find((c) => c.id === openId) ?? null
  const selectedIds = conversations
    .filter((c) => selected.has(c.id))
    .map((c) => c.id)
  const allSelected =
    conversations.length > 0 && selectedIds.length === conversations.length
  const someSelected = selectedIds.length > 0 && !allSelected
  const notices = discovery ? discoveryNotices(discovery) : null
  // For a list with no rows, which has no footer to say it.
  const leftOut =
    notices && notices.skipped > 0 ? (
      <span className="mt-2 block">
        {notices.skipped === 1
          ? '1 history was left out'
          : `${notices.skipped} histories were left out`}
        <SkippedReasons reasons={notices.reasons} />
      </span>
    ) : null
  // A listed source searches on the client: when the search hides the open row, the first shown one holds the tab stop.
  const rowOpenId =
    listedAgent && !conversations.some((c) => c.id === openId)
      ? (conversations[0]?.id ?? null)
      : openId
  // Only the row the person opened is replayed, never one a search brings to the top.
  const previewedId =
    previewable && previewOpened && conversations.some((c) => c.id === openId)
      ? openId
      : null
  // A chat already continues it, so the agent would refuse the replay.
  const previewContinued =
    previewedId !== null && status[previewedId] === 'done'
  // With nothing previewed (an agent that stops replaying, a search that hides the opened row) the preview step has no way back.
  const layoutStep = listedAgent && previewedId === null ? 'list' : step
  useEffect(() => {
    const to = stepFocus.current
    stepFocus.current = null
    // Two columns leave the list in sight, and the focus on its row.
    if (to === 'pane' && listRef.current?.checkVisibility?.() === false)
      paneRef.current?.focus()
    else if (to === 'row') rowButton(rowOpenId)?.focus()
  })
  const back = () => {
    stepFocus.current = 'row'
    setStep('list')
  }
  const previewedSession =
    sessions?.status === 'ok'
      ? (sessions.sessions.find((s) => s.agent_session_id === previewedId) ??
        null)
      : null
  const previewAnswer =
    previewedSession && listedAgentId
      ? (cachedPreview(
          previewCache.current,
          listedAgentId,
          previewedSession.agent_session_id,
        ) ??
        (shownPreview?.key ===
        previewKey(listedAgentId, previewedSession.agent_session_id)
          ? shownPreview.answer
          : undefined))
      : undefined

  // biome-ignore lint/correctness/useExhaustiveDependencies: previewRetry asks a failed preview again.
  useEffect(() => {
    const key =
      open &&
      previewable &&
      listedAgentId &&
      previewedSession &&
      !busy &&
      !previewContinued
        ? previewKey(listedAgentId, previewedSession.agent_session_id)
        : null
    previewWanted.current = key
    if (!key || !listedAgentId || !previewedSession) return
    const [harness, session] = [listedAgentId, previewedSession]
    if (cachedPreview(previewCache.current, harness, session.agent_session_id))
      return
    setShownPreview((shown) => (shown?.key === key ? null : shown)) // a failed answer is asked again
    if (previewLanded.current === key) previewLanded.current = null
    const generation = previewGeneration.current
    previewChain.current = previewChain.current
      .then(async () => {
        // Its turn: only for the row still previewed, with no answer since it was queued, in the same cache.
        if (
          generation !== previewGeneration.current ||
          previewWanted.current !== key ||
          previewLanded.current === key ||
          cachedPreview(previewCache.current, harness, session.agent_session_id)
        )
          return
        const answer = await previewAgentSession(harness, session)
        if (generation !== previewGeneration.current) return
        if (answer.status === 'ok' || answer.status === 'continued')
          previewCache.current.set(key, answer)
        if (answer.status === 'unsupported')
          previewCache.current.set(harness, answer)
        previewLanded.current = key
        setShownPreview({ key, answer })
      })
      .catch(() => {})
  }, [
    open,
    previewable,
    listedAgentId,
    previewedSession,
    previewRetry,
    busy,
    previewContinued,
  ])

  function switchSource(next: string) {
    if (busy || next === (listedAgentId ?? source)) return
    setQuery('')
    setSearch('')
    setOpenId(null)
    setStep('list')
    setFolderDraft('')
    setFolder('')
    setSessions(null)
    const file = SOURCE_OPTIONS.find((o) => o.value === next)
    if (file) {
      setPickedAgent(null)
      setSource(file.value)
    } else {
      setPickedAgent(listed.find((h) => h.id === next) ?? null)
      // The file list's footer, skipped count and notices all read `discovery`.
      setDiscovery(null)
    }
  }

  function toggle(id: string) {
    if (busy) return
    setSelected((value) => {
      const next = new Set(value)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  function toggleAll() {
    if (busy) return
    setSelected(
      allSelected ? new Set() : new Set(conversations.map((c) => c.id)),
    )
  }

  /** ↑/↓ (and Home/End) move the preview through the list; Space ticks the row. */
  function rowKeyDown(id: string, event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === ' ') {
      event.preventDefault()
      toggle(id)
      return
    }
    const index = conversations.findIndex((c) => c.id === id)
    const target =
      event.key === 'ArrowDown'
        ? index + 1
        : event.key === 'ArrowUp'
          ? index - 1
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? conversations.length - 1
              : null
    if (target === null) return
    event.preventDefault()
    const next =
      conversations[Math.max(0, Math.min(target, conversations.length - 1))]
    if (!next) return
    setOpenId(next.id)
    setPreviewOpened(true)
    rowButton(next.id)?.focus()
  }

  async function loadMore() {
    if (!discovery?.next_cursor || loading) return
    const requestGeneration = generation.current
    setLoading(true)
    setError('')
    try {
      const page = await discoverConversations({
        source,
        query: search,
        cursor: discovery.next_cursor,
      })
      if (generation.current !== requestGeneration) return
      setDiscovery(mergePages(discovery, page))
    } catch (e) {
      if (generation.current === requestGeneration) setError(errText(e))
    } finally {
      if (generation.current === requestGeneration) setLoading(false)
    }
  }

  async function importIds(ids: string[]) {
    if (ids.length === 0) return
    const listedRows: AgentSession[] | null =
      listedAgent && sessions?.status === 'ok' ? sessions.sessions : null
    // Every listed row, not only the searched ones, so "Retry failed" still titles a row the search now hides.
    const titles = new Map(
      (listedRows ? listedRows.map(sessionConversation) : conversations).map(
        (c) => [c.id, conversationTitle(c)],
      ),
    )
    setPhase('importing')
    setStep('list')
    setSummary(null)
    setFailures({})
    setStatus(Object.fromEntries(ids.map((id) => [id, 'queued' as const])))
    let imported = 0
    let messages = 0
    let commands = 0
    let failed = 0
    let lastSessionId: string | null = null
    for (const [index, id] of ids.entries()) {
      setProgress({
        done: index,
        total: ids.length,
        title: titles.get(id) ?? '',
      })
      setStatus((value) => ({ ...value, [id]: 'importing' }))
      try {
        if (listedAgent && listedRows) {
          const session = listedRows.find((s) => s.agent_session_id === id)
          const title = titles.get(id)
          // The run blocks every way the list can change (busy); a row that is gone fails like any other row.
          if (!session || title === undefined)
            throw new Error('This session is no longer in the list.')
          const result = await attachSession(listedAgent.id, session, title)
          imported += 1
          messages += result.messages ?? 0
          lastSessionId = result.session_id
        } else {
          const result = await importConversation(
            source,
            id,
            continuing ? agent.id : undefined,
          )
          imported += 1
          messages += result.total_messages
          commands += result.imported_commands ?? 0
          lastSessionId = result.session_id
        }
        setStatus((value) => ({ ...value, [id]: 'done' }))
      } catch (e) {
        failed += 1
        setFailures((value) => ({ ...value, [id]: errText(e) }))
        setStatus((value) => ({ ...value, [id]: 'failed' }))
      }
    }
    setProgress({ done: ids.length, total: ids.length, title: '' })
    // The batch is over: say so once, for the whole selection. Rows can be
    // scrolled out of view, and nothing else in the console announces a
    // conversation created behind this dialog.
    setSummary({ imported, messages, commands, failed, lastSessionId })
    setPhase('done')
    // A continued session has new messages, and its agent is free to replay again.
    forgetPreviews()
  }

  function importMore() {
    setPhase('browse')
    setSummary(null)
    setStatus({})
    // Failed rows stay selected, with their sentence: one refused because it cannot continue can go again with the box off.
    setSelected(new Set(failedIds))
  }

  const failedIds = Object.entries(status)
    .filter(([, value]) => value === 'failed')
    .map(([id]) => id)

  const reading = layoutStep === 'preview'
  usePhoneBack(phone && open, () => onOpenChange(false))
  usePhoneBack(phone && open && reading, back)

  /* Where the list was read from: under it, or at its end on a phone. */
  const readFrom = discovery ? (
    <p className="flex h-9 shrink-0 items-center gap-1.5 border-t border-edge px-5 font-inter text-xs text-ink-faint pointer-coarse:px-4">
      <Tooltip>
        <TooltipTrigger
          render={
            <span className="flex min-w-0 items-center gap-1.5">
              <FolderGlyph />
              <span className="truncate font-geist-mono">
                {homePath(discovery.directory)}
              </span>
            </span>
          }
        />
        <TooltipContent side="bottom">{`${discovery.directory} on the ADE host`}</TooltipContent>
      </Tooltip>
      {notices && notices.skipped > 0 ? (
        <Tooltip>
          <TooltipTrigger
            render={
              <span className="shrink-0 tabular-nums">
                · {notices.skipped} skipped
              </span>
            }
          />
          <TooltipContent side="bottom">
            <SkippedReasons reasons={notices.reasons} />
          </TooltipContent>
        </Tooltip>
      ) : null}
    </p>
  ) : listedAgent && sessions?.status === 'ok' && sessions.truncated ? (
    <p className="flex h-9 shrink-0 items-center gap-1.5 border-t border-edge px-5 font-inter text-xs text-ink-faint pointer-coarse:px-4">
      <Info className="size-4 shrink-0" aria-hidden />
      {`${listedAgent.name} has more sessions than this list shows. Type a folder to narrow it.`}
    </p>
  ) : null

  const now = Date.now()
  const showSkeleton = loading && !discovery
  const unavailable = discovery !== null && !discovery.available
  const noResults =
    (listedAgent ? sessions?.status === 'ok' : discovery?.available === true) &&
    conversations.length === 0 &&
    !loading
  const countLabel =
    listedAgent && sessions?.status === 'ok'
      ? `${conversations.length}${sessions.truncated ? '+' : ''}`
      : discovery?.available
        ? `${conversations.length}${discovery.next_cursor ? '+' : ''}`
        : ''

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next)
      }}
    >
      <PanelDialogContent
        data-import-page={phone || undefined}
        variant={phone ? 'screen' : 'default'}
        showCloseButton={!phone}
        className={
          phone
            ? undefined
            : 'flex h-[min(720px,calc(100dvh-2rem))] w-[calc(100%-2rem)] max-w-250 flex-col overflow-hidden [--dialog-max-width:1000px]'
        }
      >
        {phone ? (
          <PhoneHeader
            onBack={reading ? back : () => !busy && onOpenChange(false)}
            backLabel={reading ? 'Back to chats' : 'Close'}
            title={<FormDialogTitle>Import chats</FormDialogTitle>}
            subtitle="Your agents’ sessions on this machine"
          />
        ) : (
          <div className="flex shrink-0 flex-col gap-1 px-5 pt-5 pr-12">
            <FormDialogTitle>Import chats</FormDialogTitle>
            <FormDialogDescription>
              Pick up your agents’ sessions from this machine where they left
              off.
            </FormDialogDescription>
          </div>
        )}

        {phone && !reading ? (
          <fieldset
            aria-label="History source"
            className="import-sources flex shrink-0 gap-2 overflow-x-auto px-4 pt-2"
          >
            {sourceOptions.map((option) => {
              const on = option.value === (listedAgentId ?? source)
              return (
                <Pressable
                  key={option.value}
                  aria-pressed={on}
                  disabled={busy}
                  onClick={() => on || switchSource(option.value)}
                  className="flex h-11 shrink-0 items-center rounded-full"
                >
                  <span
                    className={cn(
                      'flex h-9 items-center gap-2 rounded-full border px-3 text-sm font-medium',
                      on
                        ? 'border-ink bg-surface-selected text-ink'
                        : 'border-edge text-ink-faint',
                    )}
                  >
                    <HarnessMark
                      harness={harnessEntry(catalog, option.value)}
                      className="size-4"
                    />
                    {option.label}
                  </span>
                </Pressable>
              )
            })}
          </fieldset>
        ) : null}
        <div
          className={cn(
            'shrink-0 flex-wrap items-center gap-2',
            phone ? 'px-4 pt-2 pb-2' : 'px-5 pt-4 pb-3',
            // One session on the whole page: nothing to choose here.
            phone && reading ? 'hidden' : 'flex',
          )}
        >
          {phone ? null : (
            <Select
              aria-label="History source"
              className="shrink-0"
              value={listedAgentId ?? source}
              options={sourceOptions}
              onChange={switchSource}
            />
          )}
          <SearchField
            height={phone ? 'touch' : 'auto'}
            className="min-w-32 flex-1"
            name="import-search"
            aria-label="Search by title or project"
            placeholder="Search by title or project"
            value={query}
            onChange={setQuery}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                setSearch(query.trim())
              }
            }}
            disabled={busy || unavailable}
          />
          {listedAgent ? (
            <Input
              ref={folderRef}
              className="min-w-32 flex-1"
              aria-label="Filter by folder path"
              placeholder="Filter by folder path"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              enterKeyHint="search"
              value={folderDraft}
              onChange={setFolderDraft}
              disabled={busy || loading}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault()
                  // `~/…` as a row shows it, made absolute when a row tells where home is.
                  const next = expandHome(
                    folderDraft.trim(),
                    sessions?.status === 'ok'
                      ? sessionsHome(sessions.sessions)
                      : null,
                  )
                  if (next !== folder) refocusFolder.current = true
                  setFolder(next)
                }
              }}
            />
          ) : null}
        </div>

        <div
          className={cn(
            '@container flex min-h-0 flex-1 flex-col',
            !(phone && reading) && 'border-t border-edge',
          )}
        >
          {error ? (
            <DiscoveryFailed
              error={error}
              onRetry={() => setRetry((value) => value + 1)}
            />
          ) : listedAgent && sessions && sessions.status !== 'ok' ? (
            <SessionsUnavailable
              agent={listedAgent.name}
              answer={sessions}
              onRetry={() => {
                refocusFolder.current = true
                setRetry((value) => value + 1)
              }}
            />
          ) : unavailable ? (
            <SourceUnavailable
              source={source}
              directory={discovery?.directory}
              onSwitch={switchSource}
              onRetry={() => setRetry((value) => value + 1)}
            />
          ) : noResults ? (
            // Nothing to list: the whole body says so, with the way on.
            search ? (
              <Placeholder
                icon={SearchX}
                title={`No matches for “${search}”`}
                actions={
                  discovery?.next_cursor ? (
                    <Button variant="secondary" onClick={() => void loadMore()}>
                      Search older histories
                    </Button>
                  ) : (
                    <Button variant="secondary" onClick={() => setQuery('')}>
                      Clear search
                    </Button>
                  )
                }
              >
                {discovery?.next_cursor
                  ? 'None of the newest histories match. Older ones have not been searched yet.'
                  : 'Search matches chat titles, folders and ids.'}
                {leftOut}
              </Placeholder>
            ) : listedAgent ? (
              <Placeholder
                role="status"
                icon={MessagesSquare}
                title={
                  folder
                    ? `No ${listedAgent.name} sessions in this folder`
                    : `No ${listedAgent.name} sessions`
                }
              >
                {folder
                  ? `Check the folder, or clear it and press Enter to list the sessions ${listedAgent.name} shows without one.`
                  : "Some agents list only one folder's sessions. Type its path above and press Enter."}
              </Placeholder>
            ) : (
              <Placeholder
                icon={MessagesSquare}
                title={
                  leftOut
                    ? `No ${conversationSources[source]} chats to import`
                    : `No ${conversationSources[source]} chats yet`
                }
                actions={SOURCE_OPTIONS.filter((o) => o.value !== source).map(
                  (o) => (
                    <Button
                      key={o.value}
                      variant="secondary"
                      onClick={() => switchSource(o.value)}
                    >
                      Try {o.label}
                    </Button>
                  ),
                )}
              >
                {leftOut ??
                  `Conversations show up here once ${conversationSources[source]} has saved one on this machine.`}
              </Placeholder>
            )
          ) : (
            <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)] @2xl:grid-cols-[22rem_minmax(0,1fr)]">
              <div
                data-step={layoutStep}
                className="flex min-h-0 flex-col border-edge data-[step=preview]:hidden @2xl:border-r @2xl:data-[step=preview]:flex"
              >
                {/* The select-all box sits on the rows' own checkbox column. */}
                <div
                  className={cn(
                    'flex shrink-0 items-center gap-3 border-b border-edge font-inter',
                    phone ? 'h-12 px-4' : 'h-11 px-5',
                  )}
                >
                  {showSkeleton ? (
                    <>
                      <Skeleton className="size-4.5" />
                      <span
                        role={listedAgent ? 'status' : undefined}
                        className="flex items-center gap-1.5 text-body text-ink-faint"
                      >
                        <Loader2
                          className="size-4 animate-spin motion-reduce:animate-none"
                          aria-hidden
                        />
                        {listedAgent
                          ? `Asking ${listedAgent.name} for its sessions`
                          : `Reading ${conversationSources[source]} history`}
                      </span>
                    </>
                  ) : (
                    <>
                      <Checkbox
                        className="shrink-0"
                        checked={allSelected}
                        indeterminate={someSelected}
                        disabled={busy || conversations.length === 0}
                        aria-label="Select all"
                        onChange={toggleAll}
                      />
                      <span className="min-w-0 flex-1 truncate text-body text-ink-faint tabular-nums">
                        {selectedIds.length === 0 ? (
                          'Select all'
                        ) : (
                          <span className="font-medium text-ink">
                            {selectedIds.length} selected
                          </span>
                        )}
                      </span>
                      {selectedIds.length > 0 && !busy ? (
                        <Button
                          variant="quiet"
                          size={phone ? 'touch' : 'xs'}
                          className={phone ? '-mr-3' : '-mr-1.5'}
                          onClick={() => setSelected(new Set())}
                        >
                          Clear
                        </Button>
                      ) : loading ? (
                        <Loader2
                          className="size-4 animate-spin text-ink-faint motion-reduce:animate-none"
                          aria-label="Searching"
                        />
                      ) : countLabel ? (
                        <span className="shrink-0 text-body text-ink-faint tabular-nums">
                          {countLabel}
                        </span>
                      ) : null}
                    </>
                  )}
                </div>
                <section
                  ref={listRef}
                  aria-label="Available histories"
                  className={cn(
                    'flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain',
                    phone ? 'py-1' : 'p-2',
                  )}
                >
                  {showSkeleton ? <SkeletonRows /> : null}
                  {conversations.map((conversation) => (
                    <HistoryRow
                      key={conversation.id}
                      conversation={conversation}
                      listed={listedAgent !== null}
                      previewable={previewable}
                      selected={selected.has(conversation.id)}
                      open={conversation.id === rowOpenId}
                      page={phone}
                      status={status[conversation.id]}
                      failure={failures[conversation.id]}
                      busy={busy}
                      now={now}
                      onToggle={() => toggle(conversation.id)}
                      onOpen={() => {
                        setOpenId(conversation.id)
                        setPreviewOpened(true)
                        // A listed session the agent cannot replay has no preview step: opening it ticks it.
                        if (listedAgent && !previewable) toggle(conversation.id)
                        else {
                          stepFocus.current = 'pane'
                          setStep('preview')
                        }
                      }}
                      onKeyDown={(event) => rowKeyDown(conversation.id, event)}
                    />
                  ))}
                  {discovery?.next_cursor && conversations.length > 0 ? (
                    <Button
                      variant="quiet"
                      className="mt-1 w-full"
                      disabled={loading || busy}
                      onClick={() => void loadMore()}
                    >
                      {loading ? (
                        <Loader2
                          className="animate-spin motion-reduce:animate-none"
                          aria-hidden
                        />
                      ) : null}
                      Load older chats
                    </Button>
                  ) : null}
                  {notices?.problems.map((problem) => (
                    <p
                      key={problem}
                      className="mt-2 flex items-start gap-2 px-3 font-inter text-body leading-5 text-warn"
                    >
                      <TriangleAlert
                        className="mt-0.5 size-4 shrink-0"
                        aria-hidden
                      />
                      {problem}
                    </p>
                  ))}
                  {phone && !showSkeleton ? readFrom : null}
                </section>
                {phone ? null : readFrom}
              </div>
              <div
                ref={paneRef}
                tabIndex={-1}
                data-step={layoutStep}
                className="flex min-h-0 flex-col outline-none data-[step=list]:hidden @2xl:data-[step=list]:flex"
              >
                {listedAgent && previewable ? (
                  <PreviewPane
                    listed
                    sourceLabel={listedAgent.name}
                    conversation={
                      previewedSession
                        ? {
                            ...sessionConversation(previewedSession),
                            launch_cwd: previewedSession.cwd,
                          }
                        : null
                    }
                    preview={
                      previewAnswer?.status === 'ok'
                        ? {
                            messages: previewAnswer.messages,
                            truncated: previewAnswer.truncated,
                            warnings: [],
                          }
                        : null
                    }
                    error={
                      previewAnswer?.status === 'failed'
                        ? previewAnswer.message
                        : ''
                    }
                    unsupported={
                      previewAnswer?.status === 'unsupported'
                        ? previewAnswer.message
                        : undefined
                    }
                    loading={
                      previewedSession !== null &&
                      previewAnswer === undefined &&
                      !busy &&
                      !previewContinued
                    }
                    continued={
                      previewContinued || previewAnswer?.status === 'continued'
                    }
                    selected={previewedId !== null && selected.has(previewedId)}
                    busy={busy}
                    continuing
                    onToggle={
                      previewedId ? () => toggle(previewedId) : undefined
                    }
                    onBack={phone ? undefined : back}
                    onRetry={() => {
                      setShownPreview(null)
                      setPreviewRetry((n) => n + 1)
                      // Try again unmounts itself: focus the previewed row, or the pane when the list is hidden (a hidden row takes no focus).
                      const row = rowButton(previewedId)
                      row?.focus()
                      if (!row || document.activeElement !== row)
                        paneRef.current?.focus()
                    }}
                  />
                ) : listedAgent ? (
                  <section
                    aria-label="Preview"
                    className="flex min-h-0 flex-1 flex-col overflow-hidden"
                  >
                    <Placeholder icon={MessagesSquare} title="No preview">
                      {`${listedAgent.name} keeps each session's messages. The chat opens with the ones ${listedAgent.name} can replay, and ${listedAgent.name} picks up where the session left off.`}
                    </Placeholder>
                  </section>
                ) : (
                  <PreviewPane
                    sourceLabel={conversationSources[source]}
                    conversation={openConversation}
                    preview={preview}
                    error={previewError}
                    loading={previewLoading || showSkeleton}
                    selected={openId !== null && selected.has(openId)}
                    busy={busy}
                    continuing={continuing}
                    onToggle={openId ? () => toggle(openId) : undefined}
                    onBack={phone ? undefined : back}
                  />
                )}
              </div>
            </div>
          )}
        </div>

        <div
          className={cn(
            'shrink-0 border-t border-edge',
            phone ? 'import-foot px-4 pt-3' : 'px-5 py-3.5',
          )}
        >
          <ImportFooter
            phone={phone}
            phase={phase}
            selectedCount={selectedIds.length}
            canImport={selectedIds.length > 0 && !loading && !error}
            progress={progress}
            summary={summary}
            continueIn={
              !listedAgent && agent
                ? {
                    name: agent.name,
                    openElsewhere: openElsewhereNote(agent.id),
                    checked: continueInAgent,
                    onChange: setContinueInAgent,
                  }
                : null
            }
            listedIn={listedAgent?.name}
            onCancel={() => onOpenChange(false)}
            onImport={() => void importIds(selectedIds)}
            onImportMore={importMore}
            onRetryFailed={() => void importIds(failedIds)}
            onOpen={() => {
              const id = summary?.lastSessionId
              if (id) onImported(id)
              onOpenChange(false)
            }}
          />
        </div>
      </PanelDialogContent>
    </Dialog>
  )
}
