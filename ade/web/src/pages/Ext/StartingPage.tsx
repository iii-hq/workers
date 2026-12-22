/**
 * The place of a worker's page while the worker is away: how far the machine
 * is (the engine, the workers, then what the page itself reads), over the last
 * rows the page left with the console, greyed and with their time. No tabs, no
 * chat and no buttons of the page, because none of them would work yet.
 */

import { Steps, StepTile } from '@iii-dev/native-ui-web/parts'
import {
  Activity,
  History,
  LoaderCircle,
  Plug,
  Server,
} from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { LiveBadge } from '@/components/ui/LiveBadge'
import { PageHeader, PageShell } from '@/components/ui/PageChrome'
import { StatusDot } from '@/components/ui/StatusDot'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { getIiiClient } from '@/lib/iii-client'
import { requestScreenOpen } from '@/lib/panel-context'
import { rememberedPage } from '@/lib/remembered-pages'
import type { Container, Status } from '@/pages/Workers/compose-api'
import type { RememberedRow } from '@/types/injectable-ui'

const POLL_MS = 2_000
/** Scripts and a reloaded worker come back sooner than this: no steps for them. */
const QUIET_MS = 1_000

const DOT = {
  waits: 'warn',
  stuck: 'alert',
  running: 'accent',
  idle: 'ghost',
  done: 'ok',
} as const satisfies Record<RememberedRow['state'], string>

const ICONS = [Plug, Server, Activity]

/** The engine and the compose project's workers, read again every 2 s while this is drawn. */
function useStart() {
  const [connected, setConnected] = useState(false)
  // Null until compose answers, and for good where it does not run.
  const [containers, setContainers] = useState<Container[] | null>(null)
  useEffect(() => {
    let gone = false
    let off: (() => void) | undefined
    let timer: ReturnType<typeof setTimeout> | undefined
    void getIiiClient()
      .then((client) => {
        if (gone) return
        const read = async () => {
          const status = await client
            .call<Status>('compose::status', {}, { timeoutMs: 5_000 })
            .catch(() => null)
          if (gone) return
          setContainers(status?.containers ?? null)
          timer = setTimeout(read, POLL_MS)
        }
        off = client.addConnectionStateListener((state) => {
          clearTimeout(timer)
          setConnected(state === 'connected')
          if (state === 'connected') void read()
        })
      })
      .catch(() => undefined)
    return () => {
      gone = true
      clearTimeout(timer)
      off?.()
    }
  }, [])
  return { connected, containers }
}

/** "As of 14:02", with the day when it is not today's. */
function asOf(at: number): string {
  const date = new Date(at)
  const time = date.toLocaleTimeString('en-GB', {
    hour: '2-digit',
    minute: '2-digit',
  })
  return date.toDateString() === new Date().toDateString()
    ? `As of ${time}`
    : `As of ${date.toLocaleDateString('en', { month: 'short', day: 'numeric' })}, ${time}`
}

export function StartingPage({
  pageId,
  onRequestClose,
}: {
  pageId: string
  onRequestClose?: () => void
}) {
  const [kept] = useState(() => rememberedPage(pageId))
  const [late, setLate] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), QUIET_MS)
    return () => clearTimeout(timer)
  }, [])
  const label = kept?.label || pageId
  return (
    <PageShell aria-label={label}>
      <PageHeader
        title={label}
        onClose={onRequestClose}
        actions={late ? <LiveBadge live={false} label="Starting" /> : undefined}
      />
      <div className="@container min-h-0 flex-1 overflow-y-auto px-3 py-3 sm:px-6">
        <div className="mx-auto flex w-full max-w-6xl flex-col gap-3">
          {late && <StartSteps label={label} machine={kept?.title ?? ''} />}
          {kept && kept.rows.length > 0 && (
            <LastKnown at={kept.at} rows={kept.rows} />
          )}
        </div>
      </div>
    </PageShell>
  )
}

function StartSteps({ label, machine }: { label: string; machine: string }) {
  const { connected, containers } = useStart()
  const total = containers?.length ?? 0
  const ready = containers?.filter((c) => c.state === 'ready').length ?? 0
  const failed = containers?.filter((c) => c.state === 'failed') ?? []
  const name = machine ? `Starting ${machine}` : 'Starting'
  const workers = total > 0 ? `${ready} of ${total}` : `Waiting for ${label}`
  return (
    <>
      <section
        role="status"
        aria-label={name}
        className="nui-root flex flex-col gap-4.5 rounded-xl border border-border bg-card px-2 pt-4 pb-3.5 @2xl:px-6"
      >
        <h2 className="flex items-center gap-2.5 px-2 font-inter text-base font-semibold text-ink @2xl:px-0">
          <LoaderCircle
            aria-hidden
            className="size-4 animate-spin motion-reduce:animate-none"
          />
          {name}
        </h2>
        <Steps
          axis="horizontal"
          reached
          steps={[
            { title: 'Engine', state: connected ? 'done' : 'active' },
            {
              title: 'Workers',
              state: connected ? 'active' : 'pending',
              detail: connected ? workers : undefined,
              progress: total > 0 ? ready / total : null,
            },
            { title: 'What runs', state: 'pending' },
          ]}
          marker={(step, i) => {
            const Icon = ICONS[i] ?? Activity
            return (
              <StepTile
                state={step.state}
                progress={step.progress}
                icon={<Icon className="size-5" />}
              />
            )
          }}
        />
      </section>
      {failed.map((c) => (
        <StatusPanel
          key={c.container}
          variant="alert"
          headline={`${c.container} didn't start`}
          detail="The others go on. Its error is in Workers."
          action={<OpenWorkers />}
        />
      ))}
      {total > 0 && ready === total && (
        <StatusPanel
          variant="info"
          headline={`Every worker is ready, and ${label} isn't back yet`}
          detail="It opens here by itself when its worker registers it. If that worker was removed, add it again in Workers."
          action={<OpenWorkers />}
        />
      )}
    </>
  )
}

function OpenWorkers() {
  return (
    <Button
      size="sm"
      variant="secondary"
      onClick={() => requestScreenOpen({ screen: 'workers' })}
    >
      Open Workers
    </Button>
  )
}

function LastKnown({
  at,
  rows,
}: {
  at: number
  rows: readonly RememberedRow[]
}) {
  return (
    <div className="flex flex-col gap-2.5">
      <span className="z-1 inline-flex h-7 items-center gap-1.5 self-center rounded-full bg-ink pr-3 pl-2.5 font-inter text-xs font-medium text-bg">
        <History aria-hidden className="size-4" />
        {asOf(at)}
      </span>
      <ul
        aria-label="Last known"
        className="rounded-xl border border-border bg-card p-2 opacity-60 grayscale"
      >
        {rows.map((row, i) => (
          <li
            // biome-ignore lint/suspicious/noArrayIndexKey: two rows can have one name, and the list never changes
            key={i}
            className="flex min-h-11 items-center gap-2.5 rounded-md pr-1 pl-2 font-inter text-sm text-ink @2xl:min-h-9 @2xl:text-body"
          >
            <StatusDot tone={DOT[row.state]} className="size-2" />
            <span className="min-w-0 truncate font-semibold">{row.name}</span>
            <span className="ml-auto shrink-0 text-ink-faint">
              {row.detail}
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}
