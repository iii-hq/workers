import { Button, Chip, StatusPanel, type ChipTone } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { ArrowLeft, ExternalLink } from 'lucide-react'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { FixStatus, OpportunityStatus, Verdict } from './types'
import { fmtInt, fmtNum, STATUS_LABEL, VERDICT_LABEL } from './model'

/**
 * Loads on mount and whenever `deps` change, keeps the previous data while it reloads, ignores stale answers and
 * polls while `poll(data)` returns a delay in ms.
 */
export function useLoad<T>(load: () => Promise<T>, deps: unknown[], poll?: (data: T | null) => number | false) {
  const key = JSON.stringify(deps)
  const [state, setState] = useState<{ key: string; data: T | null; error: string | null }>({ key, data: null, error: null })
  const [tick, setTick] = useState(0)
  const loadRef = useRef(load)
  const pollRef = useRef(poll)
  loadRef.current = load
  pollRef.current = poll

  useEffect(() => {
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const run = async () => {
      let data: T | null = null
      try {
        data = await loadRef.current()
        if (cancelled) return
        setState({ key, data, error: null })
      } catch (err) {
        if (cancelled) return
        setState((s) => ({ key, data: s.key === key ? s.data : null, error: errorMessage(err) }))
        data = null
      }
      const delay = pollRef.current?.(data)
      if (delay) timer = setTimeout(run, delay)
    }
    void run()
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [key, tick])

  const data = state.key === key ? state.data : null
  const error = state.key === key ? state.error : null
  const reload = useCallback(() => setTick((t) => t + 1), [])
  return { data, error, loading: data === null && error === null, reload }
}

/** Runs a mutation, remembers which one is in flight and its error message. */
export function useAct() {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const act = useCallback(async <T,>(name: string, fn: () => Promise<T>): Promise<T | undefined> => {
    setBusy(name)
    setError(null)
    try {
      return await fn()
    } catch (err) {
      setError(errorMessage(err))
      return undefined
    } finally {
      setBusy(null)
    }
  }, [])
  return { busy, error, act, clear: () => setError(null) }
}

export function ErrorPanel({ headline, message, onRetry }: { headline: string; message: string; onRetry?: () => void }) {
  return (
    <StatusPanel
      variant="alert"
      role="alert"
      headline={headline}
      detail={<span className="eval-ui-wrap">{message}</span>}
      action={onRetry ? <Button variant="secondary" size="sm" onClick={onRetry}>Try again</Button> : undefined}
    />
  )
}

/** Wide: list and detail side by side. Narrow: one at a time, with a labelled Back. */
export function Split({
  narrow,
  list,
  detail,
  placeholder,
  detailKey,
  onBack,
  backLabel,
  wide = false,
}: {
  narrow: boolean
  /** a list that is a table: give it more of the width */
  wide?: boolean
  list: ReactNode
  detail: ReactNode | null
  placeholder: ReactNode
  detailKey: string | null
  onBack: () => void
  backLabel: string
}) {
  if (narrow) {
    return detail ? (
      <div className="eval-ui-scroll">
        <Button variant="ghost" size="sm" className="eval-ui-back" onClick={onBack}>
          <ArrowLeft size={16} aria-hidden /> {backLabel}
        </Button>
        {detail}
      </div>
    ) : (
      <div className="eval-ui-scroll">{list}</div>
    )
  }
  return (
    <div className={`eval-ui-split${wide ? ' eval-ui-split--wide' : ''}`}>
      <div className="eval-ui-split__list">{list}</div>
      <div className="eval-ui-split__detail" key={detailKey ?? 'none'}>{detail ?? placeholder}</div>
    </div>
  )
}

export function Facts({ rows }: { rows: [label: string, value: ReactNode][] }) {
  return (
    <dl className="eval-ui-facts">
      {rows.map(([label, value]) => (
        <div key={label} className="eval-ui-facts__row">
          <dt>{label}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  )
}

export function Section({ title, hint, children, id }: { title: string; hint?: ReactNode; children: ReactNode; id?: string }) {
  return (
    <section className="eval-ui-section" id={id}>
      <h3 className="eval-ui-section__title">{title}</h3>
      {hint ? <p className="eval-ui-hint">{hint}</p> : null}
      {children}
    </section>
  )
}

export function ExtLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a className="eval-ui-link" href={href} target="_blank" rel="noopener noreferrer">
      {children}
      <ExternalLink size={16} aria-hidden />
    </a>
  )
}

const FIX_TONE: Record<FixStatus, ChipTone> = {
  queued: 'neutral',
  preparing: 'accent',
  coding: 'accent',
  pushed: 'accent',
  proving: 'accent',
  comparing: 'accent',
  done: 'success',
  failed: 'danger',
  cancelled: 'neutral',
}
export const FixChip = ({ status }: { status: FixStatus }) => <Chip tone={FIX_TONE[status]}>{STATUS_LABEL[status]}</Chip>

const VERDICT_TONE: Record<Verdict, ChipTone> = {
  improved: 'success',
  no_change: 'neutral',
  regression: 'danger',
  inconclusive: 'warning',
}
export const VerdictChip = ({ verdict }: { verdict: Verdict }) => <Chip tone={VERDICT_TONE[verdict]}>{VERDICT_LABEL[verdict]}</Chip>

const OPP_LABEL: Record<OpportunityStatus, string> = {
  open: 'Open',
  fixing: 'Fix running',
  fixed: 'Fixed',
  dismissed: 'Dismissed',
}
const OPP_TONE: Record<OpportunityStatus, ChipTone> = { open: 'neutral', fixing: 'accent', fixed: 'success', dismissed: 'neutral' }
export const OppChip = ({ status }: { status: OpportunityStatus }) => <Chip tone={OPP_TONE[status]}>{OPP_LABEL[status]}</Chip>

/** A number in the one compact format; the exact value is on hover. */
export function Num({ n, digits = 1 }: { n: number | null | undefined; digits?: number }) {
  return <span title={n === null || n === undefined ? undefined : fmtInt(n)}>{fmtNum(n, digits)}</span>
}
