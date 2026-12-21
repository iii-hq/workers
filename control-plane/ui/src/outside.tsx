/**
 * Stopping and opening what runs outside iii (design/mensagens.md §5.2, §5.6): the one question Stop asks, the
 * failure with its next step, and the `open` command of a Claude background session. Outside iii is a source:
 * grey and dashed, never an error.
 */

import { Button, Popover, PopoverContent, PopoverTrigger, StatusPanel } from '@iii-dev/console-ui'
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { CircleDashed, LoaderCircle } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { executePreview, requestPreview } from './api'
import { failedResults, outcomeOf } from './model'
import { outsideTitle, stopFailure, stopQuestion } from './model-outside'
import type { ActivityDetail, ActivitySummary, Command } from './types'

/** The dashed circle of the source. */
export function OutsideGlyph({ size = 16 }: { size?: 16 }) {
  return <CircleDashed size={size} aria-hidden="true" />
}

type Phase = { name: 'ask' } | { name: 'busy' } | { name: 'failed'; headline: string; detail: string }

/**
 * "Stop Program name?": it says what stopping ends and frees, once. It informs and never blocks: Stop goes
 * straight through the control plane's own stop (preview, then execute), which ends the process by its identity.
 */
export function StopOutsidePopover({ host, activity, anchor, onClose, onStopped }: { host: Host; activity: ActivitySummary; anchor: HTMLElement | null; onClose: () => void; onStopped: () => void }) {
  const [phase, setPhase] = useState<Phase>({ name: 'ask' })
  const [pid, setPid] = useState<number | null>(null)
  useEffect(() => {
    let stale = false
    host.iii
      .call<{ activity: ActivityDetail }>('control-plane::activities::get', { activity_id: activity.id })
      .then((r) => !stale && setPid(r.activity.process?.pid ?? null))
      .catch(() => undefined)
    return () => {
      stale = true
    }
  }, [host, activity.id])
  const q = stopQuestion(activity, pid)
  const name = outsideTitle(activity).title
  const stop = async () => {
    setPhase({ name: 'busy' })
    try {
      const preview = await requestPreview(host.iii, 'stop', { activity_id: activity.id }, false)
      const answer = await executePreview(host.iii, preview.preview_id, `stop-${activity.id}-${Date.now().toString(36)}`)
      if ('preview' in answer) {
        setPhase({ name: 'failed', headline: `Couldn't stop ${name}`, detail: 'It changed while you decided. Look at it again, then stop it.' })
        return
      }
      const command = answer as Command
      if (outcomeOf(command) === 'completed' || outcomeOf(command) === 'working') {
        onStopped()
        onClose()
        return
      }
      const failed = failedResults(command)[0]
      setPhase({ name: 'failed', ...stopFailure(name, failed?.reason ?? command.status) })
    } catch (cause) {
      setPhase({ name: 'failed', ...stopFailure(name, errorMessage(cause)) })
    }
  }
  const command = pid != null ? `kill ${pid}` : null
  const box = anchor?.getBoundingClientRect()
  return (
    <Popover open onOpenChange={(open) => !open && onClose()}>
      <PopoverTrigger
        render={<span className="cp-os-anchor" aria-hidden="true" style={box ? { left: box.left, top: box.top, width: box.width, height: box.height } : undefined} />}
      />
      <PopoverContent align="end" className="cp-os-stop">
        <p className="cp-os-q">{q.headline}</p>
        <p className="cp-ui-meta cp-os-d">{q.detail}</p>
        {phase.name === 'failed' && (
          <StatusPanel
            variant="alert"
            role="alert"
            headline={phase.headline}
            detail={phase.detail}
            action={
              command ? (
                <Button size="sm" variant="secondary" onClick={() => void navigator.clipboard?.writeText(command)}>
                  Copy command
                </Button>
              ) : undefined
            }
          />
        )}
        <div className="cp-os-acts">
          <Button size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button size="sm" variant="primary" disabled={phase.name === 'busy'} onClick={() => void stop()}>
            {phase.name === 'busy' && <LoaderCircle size={16} className="iii-ui-spin" />}
            Stop
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}

/** What `open` answered for a Claude background session. */
export type OpenResult = { ok: true; spec: Record<string, unknown> } | { ok: false; headline: string; detail: string }

/**
 * `open` on an agent outside tmux (A31): the command answers the JSON of `claude::terminal::describe` in `message`.
 * A row that cannot be opened answers `not_openable`: it runs in another terminal and can only be stopped.
 */
export async function openInTerminal(host: Host, activity: ActivitySummary): Promise<OpenResult> {
  try {
    const preview = await requestPreview(host.iii, 'open', { activity_id: activity.id }, false)
    const answer = await executePreview(host.iii, preview.preview_id, `open-${activity.id}-${Date.now().toString(36)}`)
    if ('preview' in answer) return { ok: false, headline: "Couldn't open it", detail: 'It changed while you asked. Look at it again.' }
    const command = answer as Command
    const result = command.results?.[0]
    if (result?.reason === 'not_openable' || command.status === 'refused') return notOpenable()
    const message = result?.message ?? ''
    try {
      return { ok: true, spec: JSON.parse(message) as Record<string, unknown> }
    } catch {
      return { ok: false, headline: "Couldn't open it", detail: 'Its terminal did not say how to open it. It still runs where it was.' }
    }
  } catch (cause) {
    const text = errorMessage(cause)
    return /not_openable/.test(text) ? notOpenable() : { ok: false, headline: "Couldn't open it", detail: `${text} It still runs where it was.` }
  }
}

function notOpenable(): OpenResult {
  return { ok: false, headline: 'Running in another terminal', detail: "iii can't open it from here, or type into it. Answer it where it runs. You can stop it from here." }
}
