import { type ReactNode, useState } from 'react'
import { cn } from '@/lib/utils'
import { lastPart } from './needs-you'
import { RequestBox, RequestRow } from './RequestCard'

/** Lines a card shows before the rest waits behind "Show all". */
export const CARD_LINES = 12
/** The same for a text without line breaks. */
const CARD_CHARS = 900

/** A box whose text folds when it is long, and opens in place. */
export function FoldingBox({
  text,
  children,
}: {
  /** What is in it, to tell how long it is. */
  text: string
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const lines = text.split('\n').length
  const folds = lines > CARD_LINES || text.length > CARD_CHARS
  return (
    <>
      <RequestBox className={cn(folds && !open && 'max-h-65.5')}>
        {children}
      </RequestBox>
      {folds ? (
        <RequestRow aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          {open
            ? 'Show less'
            : `Show all${lines > 1 ? ` · ${lines} lines` : ''}`}
        </RequestRow>
      ) : null}
    </>
  )
}

const shown = (value: unknown): string =>
  typeof value === 'string' ? value : (JSON.stringify(value, null, 2) ?? '')

/**
 * What a held function gets, one argument a line, every one of them and as it
 * is sent. A command reads as in a terminal. The JSON is under "Show raw".
 */
export function CallRequest({
  value,
  command,
}: {
  value: unknown
  /** The call runs a command: `command` or `cmd` of its arguments. */
  command: boolean
}) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    const text = shown(value)
    return text && text !== 'null' ? (
      <FoldingBox text={text}>{text}</FoldingBox>
    ) : (
      <RequestBox className="text-ink-faint">No arguments</RequestBox>
    )
  }
  const args = Object.entries(value)
  const line = command
    ? args.find(
        ([name, arg]) =>
          (name === 'command' || name === 'cmd') && typeof arg === 'string',
      )
    : undefined
  const rest = args.filter((arg) => arg !== line)
  if (args.length === 0)
    return <RequestBox className="text-ink-faint">No arguments</RequestBox>
  const cwd = args.find(([name]) => name === 'cwd')?.[1]
  return (
    <FoldingBox text={args.map(([, arg]) => shown(arg)).join('\n')}>
      {line ? (
        <p>
          <span className="text-ink-faint select-none">
            {typeof cwd === 'string' ? `${lastPart(cwd)} ` : ''}${' '}
          </span>
          {String(line[1])}
        </p>
      ) : null}
      {rest.length > 0 ? (
        <dl
          className={cn(
            'grid grid-cols-[fit-content(38%)_minmax(0,1fr)] gap-x-4',
            line && 'mt-2 border-t border-edge pt-2',
          )}
        >
          {rest.map(([name, arg]) => (
            <div key={name} className="contents">
              <dt className="wrap-anywhere text-ink-faint">{name}</dt>
              <dd className="min-w-0 wrap-anywhere">{shown(arg)}</dd>
            </div>
          ))}
        </dl>
      ) : null}
    </FoldingBox>
  )
}
