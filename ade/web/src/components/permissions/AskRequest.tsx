import { type ReactNode, useState } from 'react'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { ThumbButton } from '@/components/ui/ThumbButton'
import type { HeldMessage, PermissionRequest } from '@/lib/backend/ask-entries'
import { cn } from '@/lib/utils'
import { CARD_LINES, FoldingBox } from './CallRequest'
import { type AskNeed, alwaysOptions, askWords, lastPart } from './needs-you'
import {
  RequestBox,
  RequestMarks,
  RequestRow,
  RequestText,
} from './RequestCard'
import { useArmed } from './use-armed'
import { useNeedsYouContext } from './use-needs-you'

// viewport: phone chrome — the whole request as a phone sheet vs a dialog;
// see viewport-breakpoint-conformance.test.ts.

type Details = PermissionRequest['details']

const str = (details: Details, key: string) =>
  typeof details[key] === 'string' ? (details[key] as string) : ''
const num = (details: Details, key: string) =>
  typeof details[key] === 'number' ? (details[key] as number) : undefined
/** From the chat's folder when it is in there, else whole. */
const filePath = (details: Details) =>
  details.outside === true
    ? str(details, 'path') || str(details, 'rel')
    : str(details, 'rel') || str(details, 'path')
const list = (details: Details, key: string) =>
  Array.isArray(details[key]) ? (details[key] as unknown[]) : []

/** Said when the harness itself cut what it sent: nobody should agree to the
 *  part they see and get the rest with it. */
function Cut({ children }: { children: ReactNode }) {
  return <p className="px-3 text-sm text-attention">{children}</p>
}

/** A harness's request exactly as it would run. */
export function AskRequestBody({ need }: { need: AskNeed }) {
  const { permission, trust, terminal, heldMessage } = need.entry
  if (permission)
    return (
      <>
        <PermissionBody need={need} request={permission} />
        <RequestMarks
          marks={permission.risk}
          glyph={askWords(need.entry).glyph}
        />
      </>
    )
  if (trust)
    return (
      <>
        <RequestBox>{trust.path}</RequestBox>
        {trust.found.length > 0 ? (
          <div className="flex flex-col gap-1 px-3">
            <p className="text-body text-ink-faint">This folder sets up:</p>
            <ul className="flex flex-col gap-1">
              {trust.found.map(({ file, what }) => (
                <li key={file} className="text-sm wrap-anywhere">
                  <span className="font-geist-mono text-body">{file}</span>
                  {what ? (
                    <span className="text-ink-faint"> · {what}</span>
                  ) : null}
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        <RequestMarks marks={trust.risk} />
      </>
    )
  if (heldMessage) return <HeldMessageBody message={heldMessage} />
  if (terminal?.dialog) return <RequestBox>{terminal.dialog}</RequestBox>
  return null
}

function PermissionBody({
  need,
  request,
}: {
  need: AskNeed
  request: PermissionRequest
}) {
  const { details } = request
  switch (request.kind) {
    case 'shell':
      return <CommandBody need={need} details={details} />
    case 'edit':
      return <EditBody details={details} />
    case 'write': {
      const total = num(details, 'lines_total') ?? 0
      const head = list(details, 'head').filter(
        (line): line is string => typeof line === 'string',
      )
      return (
        <>
          <RequestBox className="p-0">
            <FileHead
              path={filePath(details)}
              note={`${details.exists === true ? 'Replaces the file' : 'New file'} · ${total} ${total === 1 ? 'line' : 'lines'}`}
            />
            <div className="px-3 py-2">{head.join('\n')}</div>
          </RequestBox>
          {details.truncated === true ? (
            <Cut>Only the start of the file is shown here.</Cut>
          ) : null}
        </>
      )
    }
    case 'read':
      return (
        <RequestBox>
          {str(details, 'pattern') ? (
            <>
              {str(details, 'pattern')}
              <span className="text-ink-faint"> in </span>
            </>
          ) : null}
          {filePath(details)}
        </RequestBox>
      )
    case 'fetch':
      return (
        <>
          <RequestBox>
            <span className="text-ink-faint">GET </span>
            {str(details, 'url')}
          </RequestBox>
          {str(details, 'prompt') ? (
            <Asked text={str(details, 'prompt')} />
          ) : null}
        </>
      )
    case 'search': {
      const sites = (key: string) =>
        list(details, key)
          .filter((site): site is string => typeof site === 'string')
          .join(', ')
      return (
        <RequestBox>
          {str(details, 'query')}
          {sites('allowed_domains') ? (
            <span className="text-ink-faint">
              {'\n'}Only on {sites('allowed_domains')}
            </span>
          ) : null}
          {sites('blocked_domains') ? (
            <span className="text-ink-faint">
              {'\n'}Never on {sites('blocked_domains')}
            </span>
          ) : null}
        </RequestBox>
      )
    }
    case 'agent':
      return <Asked text={str(details, 'prompt')} />
    case 'mcp':
      return <Values label={request.tool} value={details.args} />
    default:
      return (
        <>
          <Values label={request.tool} value={details.input} />
          {details.truncated === true ? (
            <Cut>Only the start of what it is given is shown here.</Cut>
          ) : null}
        </>
      )
  }
}

/** What a tool is given: laid out when it is JSON, as it came when not. */
function Values({ label, value }: { label: string; value: unknown }) {
  const text =
    typeof value === 'string' ? value : JSON.stringify(value ?? {}, null, 2)
  return (
    <FoldingBox text={text}>
      {label ? <span className="block text-ink-faint">{label}</span> : null}
      {text}
    </FoldingBox>
  )
}

function Asked({ text }: { text: string }) {
  return text ? (
    <FoldingBox text={text}>
      <span className="block text-ink-faint">Asked to</span>
      {text}
    </FoldingBox>
  ) : null
}

function FileHead({ path, note }: { path: string; note?: ReactNode }) {
  return (
    <div className="flex items-center gap-2.5 border-b border-edge px-3 py-2 text-ink-faint">
      <span className="min-w-0 flex-1 wrap-anywhere">{path}</span>
      {note ? <span className="shrink-0">{note}</span> : null}
    </div>
  )
}

/* ── a command ───────────────────────────────────────────────────────── */

function CommandBody({ need, details }: { need: AskNeed; details: Details }) {
  const [open, setOpen] = useState(false)
  const command = str(details, 'command')
  const lines = command.split('\n')
  const long = lines.length > CARD_LINES || command.length > 900
  const folder = lastPart(str(details, 'cwd'))
  const cut = details.truncated === true
  return (
    <>
      {str(details, 'description') ? (
        <RequestText>
          <span className="text-ink-faint">Agent says: </span>
          {str(details, 'description')}
        </RequestText>
      ) : null}
      <RequestBox className={cn(long && 'max-h-65.5')}>
        <span className="text-ink-faint select-none">{folder} $ </span>
        {command}
      </RequestBox>
      {cut ? (
        <Cut>
          The end of this command is not shown. Read it in the terminal before
          you allow it.
        </Cut>
      ) : null}
      {long ? (
        <>
          <RequestRow aria-haspopup="dialog" onClick={() => setOpen(true)}>
            Show all · {num(details, 'lines_total') ?? lines.length} lines
          </RequestRow>
          <CommandSheet
            need={need}
            lines={lines}
            open={open}
            onOpenChange={setOpen}
          />
        </>
      ) : null}
    </>
  )
}

/** A long command whole, its lines numbered, with the same answers under it. */
function CommandSheet({
  need,
  lines,
  open,
  onOpenChange,
}: {
  need: AskNeed
  lines: readonly string[]
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const needsYou = useNeedsYouContext()
  const words = askWords(need.entry)
  const { armed, guard, press } = useArmed(open ? need.key : null)
  const sending =
    needsYou?.statusOf(need.key)?.error === undefined
      ? !!needsYou?.statusOf(need.key)
      : false
  const decide = (kind: 'deny' | 'allow-once') =>
    guard(() => {
      onOpenChange(false)
      void needsYou?.answer(need, { kind })
    })
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        variant="sheet"
        className="flex max-h-[85dvh] flex-col overflow-hidden sm:max-w-3xl"
        {...press}
      >
        <div className="flex shrink-0 flex-col gap-1.5 pr-10 max-sm:pl-2">
          <DialogTitle>{words.title}</DialogTitle>
          <p className="text-body text-ink-faint">{words.kind}</p>
          <RequestMarks
            marks={need.entry.permission?.risk ?? []}
            className="px-0"
          />
        </div>
        <div className="-mx-4 -mb-4 flex min-h-0 flex-1 flex-col max-sm:-mx-2 max-sm:-mb-3">
          <ol className="min-h-0 flex-1 overflow-y-auto border-y border-edge bg-background py-2.5 font-geist-mono text-body">
            {lines.map((line, index) => (
              <li
                // biome-ignore lint/suspicious/noArrayIndexKey: a line is its place.
                key={index}
                className="flex pr-3"
              >
                <span
                  aria-hidden="true"
                  className="w-10 shrink-0 pr-2.5 text-right text-ink-faint select-none"
                >
                  {index + 1}
                </span>
                <span className="min-w-0 wrap-anywhere whitespace-pre-wrap">
                  {line}
                </span>
              </li>
            ))}
          </ol>
          {needsYou ? (
            <div className="flex shrink-0 flex-col gap-2.5 bg-attention-surface px-3 py-3">
              {alwaysOptions(need).length === 0 ? (
                <p className="text-sm text-ink-faint">
                  This tool asks every time.
                </p>
              ) : null}
              <div className="flex gap-2 sm:justify-end">
                <ThumbButton
                  variant="secondary"
                  disabled={sending}
                  aria-disabled={!armed}
                  className="min-w-0 flex-1 sm:flex-none"
                  onClick={decide('deny')}
                >
                  Deny
                </ThumbButton>
                <ThumbButton
                  disabled={sending}
                  aria-disabled={!armed}
                  className="min-w-0 flex-1 sm:flex-none"
                  onClick={decide('allow-once')}
                >
                  Allow once
                </ThumbButton>
              </div>
            </div>
          ) : null}
        </div>
      </DialogContent>
    </Dialog>
  )
}

/* ── an edit ─────────────────────────────────────────────────────────── */

interface DiffLine {
  sign: ' ' | '-' | '+'
  text: string
  /** Its line in the file: the old one for a removed line. */
  number: number
}

/** The hunks as lines, numbered as the file has them. */
function diffLines(hunks: readonly unknown[]): DiffLine[] {
  const lines: DiffLine[] = []
  for (const raw of hunks) {
    const hunk = raw as {
      old_start?: unknown
      new_start?: unknown
      lines?: unknown
    } | null
    if (!hunk || !Array.isArray(hunk.lines)) continue
    let before = typeof hunk.old_start === 'number' ? hunk.old_start : 1
    let after = typeof hunk.new_start === 'number' ? hunk.new_start : 1
    for (const line of hunk.lines) {
      if (typeof line !== 'string') continue
      const sign = line[0] === '-' || line[0] === '+' ? line[0] : ' '
      lines.push({
        sign,
        text: line.slice(1),
        number: sign === '-' ? before : after,
      })
      if (sign !== '+') before++
      if (sign !== '-') after++
    }
  }
  return lines
}

const DIFF_TONE = {
  ' ': 'text-ink-faint',
  '-': 'bg-alert-muted',
  '+': 'bg-ok-muted',
} as const
const DIFF_WORD = { ' ': '', '-': 'Removed: ', '+': 'Added: ' } as const

function EditBody({ details }: { details: Details }) {
  const [open, setOpen] = useState(false)
  const lines = diffLines(list(details, 'hunks'))
  const shown = open ? lines : lines.slice(0, CARD_LINES)
  const added = num(details, 'added') ?? 0
  const removed = num(details, 'removed') ?? 0
  return (
    <>
      <RequestBox className="p-0">
        <FileHead
          path={filePath(details)}
          note={
            <span className="flex gap-2.5">
              {added > 0 ? <span className="text-ok">+{added}</span> : null}
              {removed > 0 ? (
                <span className="text-alert">−{removed}</span>
              ) : null}
            </span>
          }
        />
        <div className="py-1.5">
          {shown.map((line, index) => (
            <div
              // biome-ignore lint/suspicious/noArrayIndexKey: a line is its place.
              key={index}
              className={cn('flex pr-3', DIFF_TONE[line.sign])}
            >
              <span
                aria-hidden="true"
                className="w-9 shrink-0 pr-2 text-right text-ink-faint select-none"
              >
                {line.number}
              </span>
              <span aria-hidden="true" className="w-3.5 shrink-0 select-none">
                {line.sign}
              </span>
              <span className="min-w-0 wrap-anywhere whitespace-pre-wrap">
                {DIFF_WORD[line.sign] ? (
                  <span className="sr-only">{DIFF_WORD[line.sign]}</span>
                ) : null}
                {line.text || ' '}
              </span>
            </div>
          ))}
        </div>
      </RequestBox>
      {details.replace_all === true ? (
        <RequestText>Everywhere this text appears in the file.</RequestText>
      ) : null}
      {lines.length > CARD_LINES ? (
        <RequestRow aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          {open ? 'Show less' : `Show all · ${lines.length} lines`}
        </RequestRow>
      ) : null}
    </>
  )
}

/* ── a held message ──────────────────────────────────────────────────── */

function HeldMessageBody({ message }: { message: HeldMessage }) {
  return (
    <>
      <FoldingBox text={message.body}>{message.body}</FoldingBox>
      {message.complete ? null : (
        <Cut>
          Only the start is shown
          {message.linesTotal ? ` of ${message.linesTotal} lines` : ''}.
        </Cut>
      )}
      {message.reason ? <RequestText>{message.reason}</RequestText> : null}
    </>
  )
}
