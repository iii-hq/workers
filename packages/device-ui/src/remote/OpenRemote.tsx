import {
  Button,
  EmptyState,
  IconButton,
  StatusDot,
  StatusPanel,
  TerminalCommandLine,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { ChevronLeft, Smartphone } from '@iii-workers/icons'
import { useState } from 'react'
import { type Coming, type Model, progress, type RemoteApi, type Source, system } from './api'

const LOOK_FIRST =
  'Look at expo.dev first whether a simulator still runs there, and stop it. Then what iii still knows of the last 24 hours is counted in full.'
const LOST = 'iii can’t tell any more what was started at Expo in the last 24 hours, so nothing starts there.'

const dollars = (cents: number) => `$${(cents / 100).toFixed(2)}`

/** What a person should know before they open this one. */
export function whatOpeningDoes(model: Model, source: Source): string {
  if (model.phone) {
    const ends = model.stays_allowed
      ? 'It stays allowed until somebody says no at the worker’s computer.'
      : 'It is allowed for 8 hours, until it is unplugged, or nobody used it for two hours.'
    return `A real phone, with what is on it. No agent can use it, but while it is allowed, programs on the worker’s computer and on iii’s engine can. The phone itself doesn’t show that it is being used. ${ends} When you close it, it goes back to its pool as you leave it: sign out of what you signed in to.`
  }
  if (source.kind === 'expo') {
    const { cents_per_minute: cents, max_minutes: minutes, minutes_a_day: day } = source
    const together = day === undefined ? '' : ` All Expo sources together may take ${day} minutes in 24 hours.`
    const longest = minutes ? ` or after ${minutes} minutes` : ''
    const most = cents && minutes ? `, so at most ${dollars(cents * minutes)}` : ''
    const price = cents ? ` It costs about ${dollars(cents)} a minute${most}.` : ''
    return `A fresh simulator in Expo's cloud. Every minute is charged to the Expo account behind “${source.name}”, until you close it${longest}.${price}${together}`
  }
  if (source.kind === 'ssh') {
    return model.running
      ? `It runs on ${source.name} already, and goes on running when you close it here.`
      : `It starts on ${source.name}. Closing it here shuts it down; nothing on it is deleted.`
  }
  return 'You get a fresh one. When you close it, it is deleted with all that is on it.'
}

/** One that isn't open: what it is, and the button that opens it. */
export function OpenRemote({
  api,
  model,
  source,
  onBack,
  onAsked,
}: {
  api: RemoteApi
  model: Model
  source: Source
  onBack?: () => void
  /** It was asked for, under this id. */
  onAsked: (id: string) => void
}) {
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const { confirm, dialog } = useConfirm()
  const costs = source.kind === 'expo'

  const countAgain = async () => {
    const ok = await confirm({
      title: 'Start the count again?',
      description: LOOK_FIRST,
      confirmLabel: 'I looked, start again',
    })
    if (!ok) return
    setBusy(true)
    setProblem(null)
    try {
      await api.countAgain(source.id)
    } catch (error) {
      setProblem(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  const open = async () => {
    if (costs) {
      const ok = await confirm({
        title: `Start ${model.model}? It costs money`,
        description: whatOpeningDoes(model, source),
        confirmLabel: 'Start and pay',
      })
      if (!ok) return
    }
    if (model.phone) {
      const ok = await confirm({
        title: `Open the real phone ${model.model}?`,
        description: whatOpeningDoes(model, source),
        confirmLabel: 'Open the phone',
      })
      if (!ok) return
    }
    setBusy(true)
    setProblem(null)
    try {
      const { device, coming } = await api.open(model, costs)
      const id = device?.id ?? coming?.id
      if (id) onAsked(id)
    } catch (error) {
      setProblem(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  const what = (
    <EmptyState
      icon={Smartphone}
      title={model.model}
      description={`${source.name} · ${system(model.platform, model.version)}. ${model.allow_with ? `${model.unavailable}:` : (model.unavailable ?? (source.count_lost ? LOST : whatOpeningDoes(model, source)))}`}
      action={
        model.unavailable
          ? undefined
          : source.count_lost
            ? { label: busy ? 'Counting…' : 'Start the count again', onClick: () => void countAgain() }
            : { label: busy ? 'Asking…' : costs ? 'Start, costs money' : 'Open', onClick: () => void open() }
      }
    />
  )
  return (
    <div className="devices-ui-stage">
      {onBack ? (
        <div className="devices-ui-back">
          <IconButton label="Back to the list" onClick={onBack}>
            <ChevronLeft size={16} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      {problem ? <StatusPanel variant="alert" role="alert" className="devices-ui-problem" headline={problem} /> : null}
      {model.allow_with ? (
        <div className="devices-ui-allow">
          {what}
          <TerminalCommandLine command={model.allow_with} copy className="devices-ui-command" />
        </div>
      ) : (
        what
      )}
      {dialog}
    </div>
  )
}

/** One on its way, or why it didn't come. */
export function ComingRemote({
  coming,
  source,
  onBack,
  onStop,
}: {
  coming: Coming
  source?: Source
  onBack?: () => void
  onStop: () => void
}) {
  const failed = coming.stage === 'failed'
  return (
    <div className="devices-ui-stage">
      {onBack ? (
        <div className="devices-ui-back">
          <IconButton label="Back to the list" onClick={onBack}>
            <ChevronLeft size={16} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      <div className="devices-ui-waiting" role="status">
        <StatusDot tone={failed ? 'alert' : 'warn'} pulse={!failed} aria-hidden />
        <p className="devices-ui-title">{coming.model}</p>
        <p className="devices-ui-why">{[source?.name, progress(coming)].filter(Boolean).join(' · ')}</p>
        <Button variant="secondary" size="sm" onClick={onStop}>
          {failed ? 'Put away' : 'Stop waiting'}
        </Button>
      </div>
    </div>
  )
}
