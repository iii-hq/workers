import { Check } from '@iii-workers/icons'
import { type ReactNode, useMemo, useState } from 'react'
import { useClock } from '@/components/chat/background/use-clock'
import { FileChangeDiffs } from '@/components/chat/coder/FileChangeDiffs'
import {
  type FileChange,
  fileChanges,
  patchText,
} from '@/components/chat/coder/file-changes'
import { useChangeBodies } from '@/components/chat/coder/use-change-bodies'
import { unwrapEnvelope } from '@/components/chat/sandbox/parsers'
import { Button } from '@/components/shadcn/button'
import { useOpenMessageFile } from '@/lib/file-navigation'
import { requestPanelOpen } from '@/lib/panel-context'
import { getExtPage } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import { type FunctionCallStatus, FunctionCallStatusIcon } from './CallRow'
import { CallSheet, SheetCopyButton } from './CallSheet'
import { type CallWords, isFileChange } from './call-words'
import { formatRowDuration } from './row-summary'

const NO_CHANGES: readonly FileChange[] = []

/** What fits under a row on a phone: about a dozen lines. */
const SHORT_CHARS = 700
const SHORT_LINES = 12

function weight(value: unknown): { chars: number; lines: number } {
  let text: string
  try {
    text = JSON.stringify(unwrapEnvelope(value)) ?? ''
  } catch {
    return { chars: SHORT_CHARS + 1, lines: 0 }
  }
  return { chars: text.length, lines: text.split('\\n').length }
}

/** What a call of this kind comes back with, before its result is read. */
const LONG_KINDS: ReadonlySet<CallWords['glyph']> = new Set([
  'read',
  'search',
  'edit',
  'create',
  'delete',
  'folder',
  'command',
  'sandbox',
  'web',
  'web-search',
])

/**
 * Whether an opened call takes the screen on a phone. A diff, a file, a long
 * output and a command that still runs do; a short answer opens under its
 * row. Read when the row is tapped, not while it is drawn.
 */
export function opensAsSheet(
  message: FunctionCallMessage,
  words: CallWords,
): boolean {
  if (message.pendingApproval) return false
  if (message.running) return LONG_KINDS.has(words.glyph)
  if (message.unloaded) return LONG_KINDS.has(words.glyph)
  const output = message.output as { error?: unknown } | undefined
  const failed = !!output && typeof output === 'object' && 'error' in output
  if (!failed && isFileChange(message.functionId)) return true
  const result = weight(message.output)
  return (
    result.chars > SHORT_CHARS ||
    result.lines > SHORT_LINES ||
    weight(message.input).chars > SHORT_CHARS
  )
}

interface Copyable {
  label: string
  text: string
}

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

/** The part of a result someone would paste: what a command printed, a file's
 *  text, the lines a search found. Null for anything else. */
export function copyableResult(output: unknown): Copyable | null {
  const result = record(unwrapEnvelope(output))
  if (!result || 'error' in result) return null
  const streams = [result.stdout, result.stderr].filter(
    (stream): stream is string => typeof stream === 'string' && stream !== '',
  )
  if (streams.length > 0)
    return { label: 'Copy output', text: streams.join('\n') }
  const files = Array.isArray(result.results) ? result.results : [result]
  const contents = files
    .map((file) => record(file)?.content)
    .filter((content): content is string => typeof content === 'string')
  if (contents.length > 0)
    return { label: 'Copy content', text: contents.join('\n') }
  if (Array.isArray(result.content_matches)) {
    const lines = result.content_matches.map((match) => {
      const { path, line, text } = record(match) ?? {}
      return `${path}:${line}: ${text}`
    })
    const paths = (
      Array.isArray(result.path_matches) ? result.path_matches : []
    ).map((match) => String(record(match)?.path))
    return { label: 'Copy results', text: [...lines, ...paths].join('\n') }
  }
  return typeof result.body === 'string' && result.body
    ? { label: 'Copy response', text: result.body }
    : null
}

const CHANGE_WORDS: readonly [FileChange['kind'], string][] = [
  ['created', 'new'],
  ['updated', 'changed'],
  ['deleted', 'deleted'],
]

/** "1 new · 4 changed". */
function changeCounts(changes: readonly FileChange[]): string {
  return CHANGE_WORDS.flatMap(([kind, word]) => {
    const count = changes.filter((change) => change.kind === kind).length
    return count > 0 ? [`${count} ${word}`] : []
  }).join(' · ')
}

/** The one file a read was about, for the IDE. */
function readTarget(
  message: FunctionCallMessage,
  words: CallWords,
): { path: string; range?: { from: number; to: number } } | null {
  if (words.glyph !== 'read') return null
  const input = record(unwrapEnvelope(message.input))
  const only =
    Array.isArray(input?.paths) && input.paths.length === 1
      ? typeof input.paths[0] === 'string'
        ? { path: input.paths[0] }
        : record(input.paths[0])
      : input
  if (typeof only?.path !== 'string') return null
  const from = 'line_from' in only ? only.line_from : undefined
  const to = 'line_to' in only ? only.line_to : undefined
  return {
    path: only.path,
    ...(typeof from === 'number' && typeof to === 'number' && to >= from
      ? { range: { from, to } }
      : {}),
  }
}

interface CallDetailsSheetProps {
  onClose: () => void
  message: FunctionCallMessage
  title: ReactNode
  subject?: string
  words: CallWords
  status: FunctionCallStatus
  denied: boolean
  /** Why it did not work, when the result says. */
  reason?: string | null
  /** What the row opens to. */
  children: ReactNode
  /** The request and the response as they were, behind "Show raw"; absent
   *  when `children` is already that. */
  raw?: ReactNode
  /** The whole result as text, as its raw pane would copy it. */
  resultText: () => string
  /** The name of the function and its id, at the end of the body. */
  identity?: ReactNode
}

/**
 * The sheet of one call, mounted only while it is open. It draws what the row
 * opens to on a wide pane (the worker's own view, or the console's) in a body
 * of its own; a change to files is drawn as the diff itself.
 */
export function CallDetailsSheet({
  message,
  title,
  subject,
  words,
  status,
  denied,
  reason,
  children,
  raw,
  resultText,
  identity,
  onClose,
}: CallDetailsSheetProps) {
  const [showRaw, setShowRaw] = useState(false)
  const [openError, setOpenError] = useState<string | null>(null)
  const openFile = useOpenMessageFile()
  const now = useClock(status === 'running')
  const changes = useMemo(
    () =>
      (status === 'done' || status === 'error') && !denied && !message.unloaded
        ? (fileChanges(message.functionId, message.input, message.output) ??
          NO_CHANGES)
        : NO_CHANGES,
    [message, status, denied],
  )
  // A refused or failed call changed nothing: its own view says why.
  const drawsDiff =
    changes.length > 0 &&
    changes.some((change) => change.changeId || change.content || change.error)
  const bodies = useChangeBodies(drawsDiff ? changes : NO_CHANGES)
  const ide = !!getExtPage('ide')

  const go = (action: () => void | Promise<void>) => {
    setOpenError(null)
    Promise.resolve()
      .then(action)
      .then(onClose)
      .catch((error: unknown) =>
        setOpenError(error instanceof Error ? error.message : String(error)),
      )
  }
  const openChange = (change: FileChange) =>
    go(() => {
      const path = change.absolutePath ?? change.path
      if (!change.changeId) return openFile?.({ path })
      requestPanelOpen({
        pageId: 'ide',
        context: {
          type: 'change-diff',
          changeId: change.changeId,
          path,
          canViewFile: change.kind !== 'deleted',
        },
      })
    })
  const canOpenChange = (change: FileChange) =>
    ide &&
    !change.error &&
    (change.changeId !== undefined ||
      (change.kind !== 'deleted' && openFile !== undefined))
  const read = readTarget(message, words)
  const ideAction =
    drawsDiff && changes.length === 1 && canOpenChange(changes[0])
      ? () => openChange(changes[0])
      : read && ide && openFile
        ? () => go(() => openFile(read))
        : null

  const size = words.outcome.filter((part) => /^[+−]\d/.test(part.text))
  const outcome = words.outcome
    .filter((part) => !size.includes(part))
    .map((part) => part.text)
    .join(' ')
  const limit = record(unwrapEnvelope(message.input))?.timeout_ms
  const facts =
    status === 'running'
      ? [
          formatRowDuration(
            Math.max(0, Math.floor((now - message.createdAt) / 1000) * 1000),
          ),
          typeof limit === 'number'
            ? `limit ${formatRowDuration(limit)}`
            : null,
        ]
          .filter(Boolean)
          .join(' · ')
      : typeof message.durationMs === 'number'
        ? formatRowDuration(message.durationMs)
        : null
  const state = message.unloaded
    ? 'Loading'
    : status === 'running'
      ? 'Running'
      : denied
        ? 'Denied'
        : outcome ||
          (drawsDiff ? changeCounts(changes) : null) ||
          (status === 'error' ? 'Failed' : 'Done')

  const patch = () =>
    changes
      .map((change, index) => {
        const body = bodies[index]
        return body?.state === 'ready' ? patchText(change, body.bodies) : ''
      })
      .join('')
  const copyable = copyableResult(message.output)
  const settled = status !== 'running' && !message.unloaded

  return (
    <CallSheet
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      title={title}
      subject={subject}
      icon={
        status === 'done' && !words.passed ? (
          <Check aria-hidden className="size-4 shrink-0 text-ink" />
        ) : (
          <FunctionCallStatusIcon
            status={status}
            glyph={words.glyph}
            passed={words.passed}
            denied={denied}
          />
        )
      }
      state={state}
      tone={status === 'error' && !denied ? 'alert' : undefined}
      size={size}
      facts={facts}
      actions={
        settled ? (
          <>
            {openError ? (
              <p role="alert" className="w-full text-body text-alert">
                {openError}
              </p>
            ) : null}
            {raw && !ideAction ? (
              <Button
                variant="secondary"
                size="touch"
                className="min-w-0 flex-1"
                aria-pressed={showRaw}
                data-message-action="toggle-raw"
                onClick={() => setShowRaw((value) => !value)}
              >
                {showRaw ? 'Hide raw' : 'Show raw'}
              </Button>
            ) : null}
            {drawsDiff && !showRaw ? (
              <SheetCopyButton
                label="Copy diff"
                text={patch}
                disabled={!bodies.some((body) => body.state === 'ready')}
              />
            ) : (
              <SheetCopyButton
                label={copyable && !showRaw ? copyable.label : 'Copy result'}
                text={copyable && !showRaw ? () => copyable.text : resultText}
              />
            )}
            {ideAction ? (
              <Button
                size="touch"
                className="min-w-0 flex-1"
                data-message-action="open-in-ide"
                onClick={ideAction}
              >
                Open in IDE
              </Button>
            ) : null}
          </>
        ) : null
      }
    >
      {reason && status === 'error' ? (
        <p
          className="chat-call-sheet__reason"
          data-denied={denied || undefined}
        >
          {reason}
        </p>
      ) : null}
      {showRaw && raw ? (
        raw
      ) : drawsDiff ? (
        <FileChangeDiffs
          changes={changes}
          bodies={bodies}
          fallback={children}
          onOpen={changes.length > 1 ? openChange : undefined}
          canOpen={canOpenChange}
        />
      ) : (
        children
      )}
      {identity}
      {raw && ideAction ? (
        <div className="px-4 pb-4">
          <Button
            variant="quiet"
            size="touch"
            className="-ml-4"
            aria-pressed={showRaw}
            data-message-action="toggle-raw"
            onClick={() => setShowRaw((value) => !value)}
          >
            {showRaw ? 'Hide raw' : 'Show raw'}
          </Button>
        </div>
      ) : null}
    </CallSheet>
  )
}
