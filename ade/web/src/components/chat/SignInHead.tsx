import { LoaderCircle, type LogIn } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { NeedsNote } from './ModelRows'

/** How a connection stands, in a word: works, needs a person, or unsettled. */
export interface ConnectionState {
  kind: 'ok' | 'needed' | 'busy' | 'off'
  label: string
}

/** The state beside a connection's name: its word, colour and mark. */
export function ConnectionNote({ state }: { state: ConnectionState }) {
  if (state.kind === 'needed') {
    return <NeedsNote className="text-body">{state.label}</NeedsNote>
  }
  return (
    <span
      role={state.kind === 'busy' ? 'status' : undefined}
      className={cn(
        'flex shrink-0 items-center gap-1.5 text-body',
        state.kind === 'ok' ? 'text-ok' : 'text-ink-faint',
      )}
    >
      {state.kind === 'busy' ? (
        <LoaderCircle className="iii-ui-spin size-4" aria-hidden />
      ) : (
        <span
          aria-hidden
          className={cn(
            'size-1.5 rounded-full',
            state.kind === 'ok' ? 'bg-ok' : 'bg-ink-ghost',
          )}
        />
      )}
      {state.label}
    </span>
  )
}

/** Over each way to connect a provider: what it is, and how it stands. */
export function SignInHead({
  icon: Icon,
  title,
  state,
}: {
  icon: typeof LogIn
  title: ReactNode
  /** Left out while nobody knows. */
  state?: ConnectionState
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  return (
    <header className="flex items-center justify-between gap-3">
      <span className="flex min-w-0 items-center gap-2.5">
        <Icon className="size-4.5 shrink-0 text-ink-faint" aria-hidden />
        <h3
          className={cn(
            'font-semibold text-ink',
            phone ? 'text-base' : 'text-sm',
          )}
        >
          {title}
        </h3>
      </span>
      {state ? <ConnectionNote state={state} /> : null}
    </header>
  )
}
