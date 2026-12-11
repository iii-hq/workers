/* The Chat cards for an ACP agent's tool calls: a command, the plan, and
   one card for every other tool. The frame is ide's terminal card
   (`ide/ui/src/function-call/shared.tsx`) composed from the console's
   shared parts; the raw request and response stay in the console's footer
   under every card, so nothing a card leaves out is lost. */

import {
  Badge,
  Button,
  EmptyState,
  Eyebrow,
  FileDiff,
  JsonHighlight,
  MetaRow,
  type MetaRowItem,
  TerminalCommandLine,
  TerminalStream,
  uiClasses,
} from '@iii-dev/console-ui'
import { formatDuration } from '@iii-dev/console-ui/format'
import { Circle, CircleCheck, CircleDot, CircleQuestionMark } from 'lucide-react'
import type { ReactNode } from 'react'
import {
  type CallArgs,
  type CallResult,
  cleanText,
  commandOf,
  cutText,
  descriptionOf,
  editDiffOf,
  isEmptyOutput,
  isImageResult,
  LONG_COMMAND_CHARS,
  MAX_FIELD_CHARS,
  MAX_FIELDS,
  MAX_LOCATIONS,
  type Plan,
  type PlanStatus,
  parseExecute,
  SHORT_FIELD_CHARS,
  type Subagent,
} from './parse'

interface CardProps {
  head?: ReactNode
  running?: boolean
  items?: MetaRowItem[]
  children?: ReactNode
  footer?: ReactNode
}

/** Head, metadata strip, body, footer; `calling…` in place of a running call's empty body. */
function Card({ head, running, items, children, footer }: CardProps) {
  return (
    <div className="acp-ui-card">
      {head ? <div className={running ? `acp-ui-card-head ${uiClasses.pulse}` : 'acp-ui-card-head'}>{head}</div> : null}
      {items?.length ? <MetaRow items={items} /> : null}
      {running && !children ? (
        <div className="acp-ui-running">calling…</div>
      ) : (
        <div className="acp-ui-card-body">{children}</div>
      )}
      {footer ? <div className="acp-ui-card-foot">{footer}</div> : null}
    </div>
  )
}

const IMAGE_NOTE = <p className="acp-ui-note">The result is an image; see the raw response.</p>
// The worker writes a tool's picture as an `image` block of its result, which
// the console draws, and the raw response no longer carries its base64.
const PICTURE_NOTE = <p className="acp-ui-note">The result is a picture.</p>

function TruncatedBadge() {
  return <Badge variant="warn">truncated</Badge>
}

/** What a running call has shown so far, or nothing. */
function progressOf(args: CallArgs): ReactNode {
  if (args.progress === undefined) return null
  return <TerminalStream label="progress" text={cleanText(args.progress).text} ansi />
}

export function ExecuteCard({ args, result }: { args: CallArgs; result?: CallResult }) {
  const command = commandOf(args) ?? ''
  const running = result === undefined
  const shown = cutText(command, MAX_FIELD_CHARS)
  const { input } = args
  const items: MetaRowItem[] = []
  if (typeof input.timeout === 'number' && Number.isFinite(input.timeout) && input.timeout > 0) {
    items.push({ label: 'timeout', value: formatDuration(input.timeout) })
  }
  // Neutral like ide's `on host`: a permanent warn tone reads as a perpetual alarm.
  if (input.dangerouslyDisableSandbox === true) items.push({ label: 'sandbox', value: 'off' })
  const head = <TerminalCommandLine command={shown.text} copy={!shown.cut && !running} />
  if (running) {
    return (
      <Card head={head} running items={items}>
        {progressOf(args)}
      </Card>
    )
  }

  const description = descriptionOf(args)
  const parsed = parseExecute(result.text, result.failed)
  const image = isImageResult(result.text)
  const { exitCode } = parsed
  const failedTone = result.failed || (exitCode !== undefined && exitCode !== 0)
  let exit: ReactNode = null
  if (exitCode !== undefined) {
    exit = <Badge variant={exitCode === 0 ? 'accent' : 'alert'}>{`exit ${exitCode}`}</Badge>
  } else if (result.failed) {
    exit = <Badge variant="alert">failed</Badge>
  }
  const truncated = (!image && parsed.truncated) || shown.cut
  const footer =
    exit || parsed.durationMs !== undefined || truncated ? (
      <>
        {exit}
        {parsed.durationMs !== undefined ? <Badge>{formatDuration(parsed.durationMs)}</Badge> : null}
        {truncated ? <TruncatedBadge /> : null}
      </>
    ) : null

  let output: ReactNode
  if (image) output = result.pictures > 0 ? PICTURE_NOTE : IMAGE_NOTE
  else if (isEmptyOutput(parsed.output)) {
    // A result that is only a picture printed nothing else.
    output =
      result.pictures > 0 ? (
        PICTURE_NOTE
      ) : (
        <EmptyState compact title="No output" description="The command printed nothing." />
      )
  } else output = <TerminalStream label="output" text={parsed.output} tone={failedTone ? 'err' : 'out'} ansi />

  return (
    <Card head={head} items={items} footer={footer}>
      {shown.text.includes('\n') || shown.text.length > LONG_COMMAND_CHARS ? (
        <TerminalStream label="command" text={shown.text} />
      ) : null}
      {description ? (
        <p className="acp-ui-desc" dir="auto">
          {description}
        </p>
      ) : null}
      {output}
    </Card>
  )
}

const PLAN_ICONS: Record<PlanStatus, { Icon: typeof Circle; label: string }> = {
  done: { Icon: CircleCheck, label: 'done' },
  active: { Icon: CircleDot, label: 'in progress' },
  pending: { Icon: Circle, label: 'pending' },
  unknown: { Icon: CircleQuestionMark, label: 'unknown' },
}

export function PlanCard({ plan }: { plan: Plan }) {
  if (plan.entries.length === 0 && plan.more === 0) {
    return (
      <Card>
        <EmptyState compact title="The plan is empty" description="The agent has no steps yet." />
      </Card>
    )
  }
  return (
    <Card>
      <Eyebrow>{`${plan.done} of ${plan.total} done`}</Eyebrow>
      <ul className="acp-ui-plan">
        {plan.entries.map((entry, i) => {
          const { Icon, label } = PLAN_ICONS[entry.status]
          // Entries have no id and the plan is rewritten in place: the index is the identity.
          return (
            <li key={i} data-status={entry.status}>
              <Icon size={16} role="img" aria-label={label} />
              <span dir="auto">{entry.text}</span>
            </li>
          )
        })}
      </ul>
      {plan.more > 0 ? <p className="acp-ui-note">{`and ${plan.more} more`}</p> : null}
    </Card>
  )
}

function stringify(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  } catch {
    return String(value)
  }
}

/** Every other tool: its title, paths, input fields and result. */
export function ToolCard({ kind, args, result }: { kind: string; args: CallArgs; result?: CallResult }) {
  const title = args.title.trim() ? args.title : kind
  const head = (
    <div className="acp-ui-title" dir="auto" title={title}>
      {title}
    </div>
  )
  const items: MetaRowItem[] = []
  const paths = new Set<string>()
  for (const location of args.locations.slice(0, MAX_LOCATIONS)) {
    paths.add(location.path)
    items.push({
      label: 'path',
      value: location.line === undefined ? location.path : `${location.path}:${location.line}`,
    })
  }
  if (args.locations.length > MAX_LOCATIONS) {
    items.push({ label: 'more', value: `+${args.locations.length - MAX_LOCATIONS}` })
  }

  const diff = editDiffOf(args)
  const keys = Object.keys(args.input).filter((key) => !key.startsWith('_') && !diff?.keys.includes(key))
  let truncated = false
  const fields: ReactNode[] = []
  for (const key of keys.slice(0, MAX_FIELDS)) {
    const value = args.input[key]
    if (typeof value === 'number' || typeof value === 'boolean') {
      items.push({ label: key, value: String(value) })
    } else if (typeof value === 'string' && !value.includes('\n') && value.length <= SHORT_FIELD_CHARS) {
      if (!paths.has(value)) items.push({ label: key, value })
    } else if (typeof value === 'string' || (Array.isArray(value) && value.every((part) => typeof part === 'string'))) {
      const cut = cutText(typeof value === 'string' ? value : value.join('\n'), MAX_FIELD_CHARS)
      truncated ||= cut.cut
      fields.push(<TerminalStream key={key} label={key} text={cut.text} />)
    } else {
      const cut = cutText(stringify(value), MAX_FIELD_CHARS)
      truncated ||= cut.cut
      fields.push(
        <div key={key} className="acp-ui-field">
          <Eyebrow>{key}</Eyebrow>
          <JsonHighlight code={cut.text} />
        </div>,
      )
    }
  }
  const hidden = keys.length - MAX_FIELDS

  if (result === undefined) {
    return (
      <Card head={head} running items={items}>
        {progressOf(args)}
      </Card>
    )
  }

  const image = isImageResult(result.text)
  const clean = cleanText(result.text)
  truncated ||= !image && clean.truncated
  let body: ReactNode
  if (image) body = result.pictures > 0 ? PICTURE_NOTE : IMAGE_NOTE
  else if (isEmptyOutput(clean.text)) {
    body =
      result.pictures > 0 ? (
        PICTURE_NOTE
      ) : (
        <EmptyState compact title="No result" description="The agent returned nothing." />
      )
  } else body = <TerminalStream label="result" text={clean.text} tone={result.failed ? 'err' : 'out'} ansi />

  const footer =
    result.failed || truncated ? (
      <>
        {result.failed ? <Badge variant="alert">failed</Badge> : null}
        {truncated ? <TruncatedBadge /> : null}
      </>
    ) : null

  return (
    <Card head={head} items={items} footer={footer}>
      {diff ? (
        <FileDiff
          oldFile={{ name: diff.name, contents: diff.oldText }}
          newFile={{ name: diff.name, contents: diff.newText }}
        />
      ) : null}
      {fields}
      {hidden > 0 ? <p className="acp-ui-note">{`${hidden} more fields in the raw request`}</p> : null}
      {body}
    </Card>
  )
}

/** The agent's own sub-agent: its task, how it ended, its reply, and a link
    to its session when the console can open one. */
export function SubagentCard({
  subagent,
  result,
  open,
}: {
  subagent: Subagent
  result?: CallResult
  open?: (sessionId: string) => void
}) {
  const { title, description, sessionId } = subagent
  const head = (
    <div className="acp-ui-title" dir="auto" title={title}>
      {title}
    </div>
  )
  let state: ReactNode
  if (result === undefined) state = <Badge variant="accent">working</Badge>
  else if (result.failed) state = <Badge variant="alert">failed</Badge>
  else state = <Badge>finished</Badge>
  const reply = result === undefined ? undefined : cleanText(result.text)
  const footer = (
    <>
      {state}
      {reply?.truncated ? <TruncatedBadge /> : null}
      {open && sessionId ? (
        <Button className="acp-ui-open" variant="secondary" size="sm" onClick={() => open(sessionId)}>
          Open
        </Button>
      ) : null}
    </>
  )
  const body =
    description || reply ? (
      <>
        {description ? (
          <p className="acp-ui-desc" dir="auto">
            {description}
          </p>
        ) : null}
        {reply ? (
          <p className="acp-ui-reply" dir="auto">
            {reply.text}
          </p>
        ) : null}
      </>
    ) : null
  return (
    <Card head={head} running={result === undefined} footer={footer}>
      {body}
    </Card>
  )
}

/** The function id in the console's card header: faint namespace, ink
    tail. Renders outside the scope wrapper, hence inline token styles. */
export function FunctionIdLabel({ functionId }: { functionId: string }) {
  const split = functionId.indexOf('::')
  if (split < 0) return <span style={{ color: 'var(--color-ink)' }}>{functionId}</span>
  return (
    <>
      <span style={{ color: 'var(--color-ink-faint)' }}>{functionId.slice(0, split + 2)}</span>
      <span style={{ color: 'var(--color-ink)', fontWeight: 500 }}>{functionId.slice(split + 2)}</span>
    </>
  )
}
