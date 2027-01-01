import { LoaderCircle, Square, X } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { AnsiText } from '@/components/ui/AnsiText'
import { IconButton } from '@/components/ui/IconButton'
import { StatusDot } from '@/components/ui/StatusDot'
import { Tray } from '@/components/ui/TrayButton'
import { useRestoredScriptRuns } from '@/hooks/use-script-runs'
import { readableCommand } from '@/lib/project-scripts'
import {
  allowScript,
  dismissScript,
  isRunning,
  refuseScript,
  type ScriptRun,
  stopScript,
} from '@/lib/script-runs'
import {
  formatClock,
  formatSpan,
  TRAY_LINGER_MS,
} from './background/background-items'
import { useClock } from './background/use-clock'
import { ScriptCommand } from './ScriptCommand'

/** The question can appear under the pointer: a click this soon after it was
    meant for something else. */
const FIRST_CLICK_MS = 500

/** What a run is doing, or how it ended, in one sentence. */
export function scriptRunText(run: ScriptRun): string {
  const name = readableCommand(run.name)
  const took =
    run.durationMs === undefined ? '' : ` after ${formatSpan(run.durationMs)}`
  switch (run.state) {
    case 'asking':
      return `${name} runs a command you haven't allowed yet`
    case 'running':
      return `${name} is running`
    case 'stopping':
      return `Stopping ${name}`
    case 'finished':
      return `${name} finished${took.replace('after', 'in')}`
    case 'stopped':
      return `${name} was stopped${took}`
    case 'lost':
      return `The IDE worker went away, so it isn't known how ${name} ended`
    case 'failed': {
      if (run.durationMs === undefined) return `${name} did not start`
      const code =
        run.exitCode === undefined ? '' : ` with exit code ${run.exitCode}`
      return `${name} failed${took}${code}`
    }
  }
}

/**
 * The project scripts of this chat, above the composer: what runs, with its
 * clock and Stop; what finished, for a minute; what failed, with its last
 * lines, until it is dismissed.
 */
export function ScriptRuns({ chatId }: { chatId: string }) {
  const runs = useRestoredScriptRuns(chatId)
  const now = useClock(
    runs.some((run) => isRunning(run) || run.state === 'finished'),
  )
  const shown = runs.filter(
    (run) =>
      run.state !== 'finished' || now - (run.endedAtMs ?? 0) < TRAY_LINGER_MS,
  )
  return (
    <>
      <p role="status" className="sr-only">
        {shown.map(scriptRunText).join('. ')}
      </p>
      {shown.length > 0 ? (
        <Tray className="mb-1" data-script-runs="">
          <ul className="flex flex-col">
            {shown.map((run) => (
              <ScriptRunRow key={run.jobId} run={run} now={now} />
            ))}
          </ul>
        </Tray>
      ) : null}
    </>
  )
}

function ScriptRunRow({ run, now }: { run: ScriptRun; now: number }) {
  const running = isRunning(run)
  const stopping = run.state === 'stopping'
  const asking = run.state === 'asking'
  const name = readableCommand(run.name)
  const [appearedAt] = useState(() => performance.now())
  const allow = () => {
    if (performance.now() - appearedAt < FIRST_CLICK_MS) return
    allowScript(run.jobId)
  }
  const tone =
    run.state === 'failed'
      ? 'alert'
      : asking
        ? 'warn'
        : running
          ? 'ok'
          : 'ghost'
  const notes = [
    run.holds && running ? 'Nothing goes to the agent before it ends.' : null,
    run.holds && asking ? 'Nothing goes to the agent before you answer.' : null,
    asking ? run.byItself : null,
    run.error ? (running ? `Couldn't stop it: ${run.error}` : run.error) : null,
    run.cut
      ? 'The IDE worker kept only the start of its output, so its last lines are missing.'
      : null,
  ].filter((note): note is string => Boolean(note))
  return (
    <li
      data-script-run={run.scriptId}
      data-state={run.state}
      className="flex min-w-0 flex-col px-3 py-1"
    >
      <div className="flex min-h-8 min-w-0 items-center gap-2 text-sm text-ink">
        <span className="flex size-4 shrink-0 items-center justify-center">
          <StatusDot tone={tone} pulse={running} />
        </span>
        <span className="min-w-0 flex-1 break-words">{scriptRunText(run)}</span>
        {running ? (
          <>
            <span className="shrink-0 font-mono text-xs text-ink-faint tabular-nums">
              {formatClock(now - run.startedAtMs)}
            </span>
            <IconButton
              label={stopping ? `Stopping ${name}` : `Stop ${name}`}
              aria-disabled={stopping || undefined}
              aria-busy={stopping || undefined}
              onClick={stopping ? undefined : () => void stopScript(run.jobId)}
            >
              {stopping ? (
                <LoaderCircle
                  aria-hidden
                  className="size-4 animate-spin motion-reduce:animate-none"
                />
              ) : (
                <Square aria-hidden className="size-4 fill-current" />
              )}
            </IconButton>
          </>
        ) : asking ? null : (
          <IconButton
            label={`Dismiss ${name}`}
            tooltip="Dismiss"
            onClick={() => dismissScript(run.jobId)}
          >
            <X aria-hidden className="size-4" />
          </IconButton>
        )}
      </div>
      {notes.map((note) => (
        <p key={note} className="pb-1 pl-6 text-xs break-words text-ink-faint">
          {note}
        </p>
      ))}
      {asking ? (
        <div className="flex flex-col gap-2 pb-2 pl-6">
          <ScriptCommand command={run.command ?? ''} folders={run.folders} />
          <div className="flex gap-2">
            <Button size="sm" onClick={allow}>
              Run
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => refuseScript(run.jobId)}
            >
              Don't run
            </Button>
          </div>
        </div>
      ) : null}
      {run.output ? (
        <pre
          data-script-output=""
          className="m-0 mb-1 ml-6 max-h-48 overflow-auto font-mono text-xs break-words whitespace-pre-wrap text-ink-faint"
        >
          <AnsiText text={run.output} />
        </pre>
      ) : null}
    </li>
  )
}
