import { Badge, Chip, type Host, type MetaRowItem, TerminalStream } from '@iii-dev/console-ui'
import { formatBytes, formatDuration } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import * as z from 'zod/mini'
import { pillForExit, truncateMiddle } from '../lib/format'
import { formatShellCommand } from './format'
import {
  type ShellExecRequest,
  type ShellExecResponse,
  safeParseResponse,
  shellExecRequestSchema,
  shellExecResponseSchema,
} from './parsers'
import { onRunningAvailable, runningId } from './running-available'
import { isSandboxTarget, items, kv, StreamBody, TerminalCard, targetItem } from './shared'

interface ShellExecViewProps {
  host: Host
  sessionId?: string
  callId?: string
  input: unknown
  output: unknown
  running?: boolean
}

export function ShellExecView({ host, sessionId, callId, input, output, running }: ShellExecViewProps) {
  const req = shellExecRequestSchema.safeParse(input)
  if (!req.success) return null
  const respData = output != null ? safeParseResponse(shellExecResponseSchema, output) : null
  return (
    <TerminalCard
      command={formatShellCommand(req.data)}
      running={running && output == null}
      runningBody={
        sessionId && callId && !isSandboxTarget(req.data.target) ? (
          <RunningOutput key={JSON.stringify([sessionId, callId])} host={host} sessionId={sessionId} callId={callId} />
        ) : null
      }
      items={execItems(req.data)}
      footer={respData ? <ShellExecFooter resp={respData} /> : null}
    >
      <StreamBody stdout={respData?.stdout} stderr={respData?.stderr} />
    </TerminalCard>
  )
}

const lines = z.object({
  next: z.number(),
  text: z.string(),
  started_at_ms: z.number(),
  now_ms: z.number(),
})
const runningAnswer = z.object({ output: z.optional(lines) })

interface RunningProps {
  host: Host
  sessionId: string
  callId: string
}

export function RunningOutput({ host, sessionId, callId }: RunningProps) {
  const [closed, setClosed] = useState(false)
  const [latest, setLatest] = useState<z.infer<typeof lines> | null>(null)
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    let generation = 0
    let shown = false
    let ended = false
    const close = () => {
      ended = shown
      setClosed(ended)
      setLatest(null)
    }
    let after: number | undefined
    const read = async (current: number) => {
      try {
        const result = await host.iii.call(runningId, {
          session_id: sessionId,
          call_id: callId,
          ...(after === undefined ? {} : { after }),
        })
        if (current !== generation) return
        const { output } = runningAnswer.parse(result)
        if (!output && shown) return close()
        if (output?.text) shown = true
        const unchanged = output && after === output.next
        after = output?.next
        setLatest((last) => {
          if (!output) return null
          return unchanged && last?.started_at_ms === output.started_at_ms ? { ...output, text: last.text } : output
        })
        timer = setTimeout(() => void read(current), 2_000)
      } catch {
        // An older harness has no running read.
        if (current === generation) close()
      }
    }
    let available = false
    const reset = () => {
      generation++
      clearTimeout(timer)
      after = undefined
      setLatest(null)
      if (!available && shown) close()
      if (!ended && available && !document.hidden) void read(generation)
    }
    document.addEventListener('visibilitychange', reset)
    const unsubscribe = onRunningAvailable(host, (registered) => {
      available = registered
      reset()
    })
    return () => {
      unsubscribe()
      generation++
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', reset)
    }
  }, [host, sessionId, callId])

  if (closed) return <div className="shui-running">Output at the end</div>
  if (!latest) return <div className="shui-running">calling…</div>
  const text = latest.text.replace(/\n$/, '').split('\n').slice(-6).join('\n')
  return (
    <>
      <div className="shui-card-body">
        {text ? <TerminalStream label="Latest output" text={text} clampChars={text.length} /> : 'No output yet.'}
      </div>
      <div className="shui-card-foot">
        <Badge>{formatDuration(Math.max(0, latest.now_ms - latest.started_at_ms))}</Badge>
      </div>
    </>
  )
}

/** Compact `$ cmd args` preview used in the pending-approval state. */
export function ShellExecPreview({ input }: { input: unknown }) {
  return <ShellExecPreviewRow input={input} />
}

/** Shared approval-surface row for exec and exec_bg previews (exec_bg
    adds the `bg` marker chip). The items carry the approval-relevant
    facts: target (host is the privileged one), cwd, env keys, stdin
    size. */
export function ShellExecPreviewRow({ input, bg }: { input: unknown; bg?: boolean }) {
  const req = shellExecRequestSchema.safeParse(input)
  if (!req.success) return null
  return (
    <TerminalCard
      command={formatShellCommand(req.data)}
      items={execItems(req.data)}
      chips={bg ? <Chip>bg</Chip> : null}
    />
  )
}

/* `stdin.length` undercounts multibyte input — the server caps and pipes
   bytes, so report the UTF-8 size. */
const utf8 = new TextEncoder()

/** Header items shared by exec/exec_bg cards and both previews. `env`
    surfaces sorted KEYS only — values can be secrets (the raw-json tab
    still has them). */
export function execItems(req: ShellExecRequest): MetaRowItem[] {
  const envKeys = req.env ? Object.keys(req.env).sort() : []
  return items(
    targetItem(req.target, true),
    req.cwd ? kv('cwd', truncateMiddle(req.cwd, 28)) : null,
    typeof req.timeout_ms === 'number' ? kv('timeout', `${req.timeout_ms}ms`) : null,
    envKeys.length > 0 ? kv('env', truncateMiddle(envKeys.join(', '), 24)) : null,
    req.stdin != null ? kv('stdin', formatBytes(utf8.encode(req.stdin).length)) : null,
  )
}

function ShellExecFooter({ resp }: { resp: ShellExecResponse }) {
  const exit = pillForExit(resp.exit_code)
  return (
    <>
      <Badge variant={exit.tone}>{exit.label}</Badge>
      <Badge>{formatDuration(resp.duration_ms)}</Badge>
      {resp.timed_out ? <Badge variant="warn">timed out</Badge> : null}
      {/* Explicit wire flags — no length heuristic; the server says so. */}
      {resp.stdout_truncated ? <Badge variant="warn">stdout truncated</Badge> : null}
      {resp.stderr_truncated ? <Badge variant="warn">stderr truncated</Badge> : null}
    </>
  )
}
