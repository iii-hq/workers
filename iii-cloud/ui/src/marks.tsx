import {
  Circle,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  Check as Done,
  Info,
  Loader2,
  TriangleAlert,
} from '@iii-workers/icons'

/** What a stage, a row or a finding is at: done, a problem, going, next, a warning, or only a note. */
export type Mark = 'ok' | 'bad' | 'work' | 'wait' | 'warn' | 'note'
const MARKS = {
  ok: [Done, 'done'],
  bad: [CircleAlert, 'problem'],
  work: [Loader2, 'working'],
  wait: [CircleDashed, 'next'],
  warn: [TriangleAlert, 'warning'],
  note: [Info, 'note'],
} as const
/** The look of a step in a line of steps: a done one is a ringed tick, the next one an empty ring. */
const RINGED = { ok: CircleCheck, wait: Circle } as const

/**
 * The mark as an icon, named for a screen reader (`label`, else its plain word; `decorative`: the text beside it
 * says it). `size="sm"` is 14 where a line of steps is tight; `ring` draws the steps' look.
 */
export function MarkIcon({
  mark,
  label,
  size,
  ring,
  decorative,
}: {
  mark: Mark
  label?: string
  size?: 'sm'
  ring?: boolean
  decorative?: boolean
}) {
  const [Base, word] = MARKS[mark]
  const Icon = ring && (mark === 'ok' || mark === 'wait') ? RINGED[mark] : Base
  return (
    <Icon
      className={mark === 'work' ? 'iii-cloud-mark iii-ui-spin' : 'iii-cloud-mark'}
      data-mark={mark}
      data-size={size}
      {...(decorative ? { 'aria-hidden': true } : { role: 'img', 'aria-label': label ?? word })}
    />
  )
}
