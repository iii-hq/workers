import { CircleAlert, CircleDashed, Check as Done, Info, Loader2, TriangleAlert } from 'lucide-react'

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

/** The mark as an icon, named for a screen reader (`label`, else its plain word). */
export function MarkIcon({ mark, label }: { mark: Mark; label?: string }) {
  const [Icon, word] = MARKS[mark]
  return (
    <Icon
      className={mark === 'work' ? 'iii-cloud-mark iii-ui-spin' : 'iii-cloud-mark'}
      data-mark={mark}
      role="img"
      aria-label={label ?? word}
    />
  )
}
