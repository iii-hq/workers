/**
 * The project scripts that run for a chat, as background jobs of the IDE
 * worker (`shell::exec_bg`): started, followed and stopped.
 *
 * The worker is the only one that knows a job, so nothing about a run is kept
 * here. Its job id names the chat and the script, and a page that opens the
 * chat reads the worker's list. A run ends with the worker's own event
 * (`shell::on-job-finished`); when the engine's functions change or the
 * connection comes back, the open ones are read once, because a worker that
 * restarted has forgotten its jobs and sends no event for them.
 */
import { errText, isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import {
  allowScripts,
  isAllowed,
  type ProjectScript,
  runsByItself,
  type ScriptPlace,
  type ScriptProject,
} from '@/lib/project-scripts'
import {
  dismissedJobs,
  isForgotten,
  type JobRecord,
  jobIdFor,
  lastLines,
  parseJobId,
  READ_TIMEOUT_MS,
  readJob,
  rememberDismissed,
} from '@/lib/script-jobs'

const HANDLER = 'iii::console::project-script'
/** Folds a burst of changes into one read. */
const CHECK_AFTER_MS = 300

export type ScriptRunState =
  /** Nobody has said yes to its command, as it is now. Nothing runs. */
  | 'asking'
  | 'running'
  | 'stopping'
  | 'finished'
  | 'failed'
  | 'stopped'
  /** The worker that ran it is gone, and how it ended with it. */
  | 'lost'

export interface ScriptRun {
  jobId: string
  chatId: string
  scriptId: string
  name: string
  state: ScriptRunState
  /** What it would run, while it asks. */
  command?: string
  /** The project's folders, while it asks: with others it asks again. */
  folders?: readonly string[]
  /** When else it would run by itself, while it asks. */
  byItself?: string
  startedAtMs: number
  endedAtMs?: number
  durationMs?: number
  exitCode?: number
  /** What it printed last, once it failed or the worker stopped it. */
  output?: string
  /** The worker kept only part of the output, so its end may be missing. */
  cut?: boolean
  /** Why it could not start, or could not be stopped. */
  error?: string
  /** The chat's first message waits for it, also one that is sent again after
      the person stopped the first. */
  holds?: boolean
}

interface Entry {
  run: ScriptRun
  /** Resolves once the job was started; false when it could not be. */
  started: Promise<boolean>
  /** The job exists: before that the worker cannot be asked about it. */
  known: boolean
  /** Its end was heard, and its output is being read. */
  settling: boolean
  /** Starts the job of one that asks. */
  allow?: () => void
  /** Whether the person said yes to its command meanwhile, in another chat. */
  isAllowed?: () => boolean
  unfollow?: () => void
  ended: Promise<void>
  end: () => void
}

const NONE: readonly ScriptRun[] = []
const entries = new Map<string, Entry>()
let byChat = new Map<string, readonly ScriptRun[]>()
const listeners = new Set<() => void>()
const restored = new Set<string>()
let watching = false
let listening = false
let checkTimer: ReturnType<typeof setTimeout> | null = null

export function isRunning(run: ScriptRun): boolean {
  return run.state === 'running' || run.state === 'stopping'
}

/** It asks, or it runs: a message can wait for it. */
export function isOpen(run: ScriptRun): boolean {
  return run.state === 'asking' || isRunning(run)
}

export function subscribeScriptRuns(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** A chat's runs, oldest first; the same list while none changed. */
export function scriptRunsOf(chatId: string): readonly ScriptRun[] {
  return byChat.get(chatId) ?? NONE
}

function emit(): void {
  const next = new Map<string, ScriptRun[]>()
  for (const { run } of entries.values()) {
    const runs = next.get(run.chatId)
    if (runs) runs.push(run)
    else next.set(run.chatId, [run])
  }
  // A run from before this page is found after one that was started in it.
  for (const runs of next.values())
    runs.sort((a, b) => a.startedAtMs - b.startedAtMs)
  byChat = next
  for (const listener of [...listeners]) listener()
}

function patch(entry: Entry, change: Partial<ScriptRun>): void {
  entry.run = { ...entry.run, ...change }
  emit()
}

function add(run: ScriptRun): Entry {
  let end = () => {}
  const ended = new Promise<void>((resolve) => {
    end = resolve
  })
  const entry: Entry = {
    run,
    started: Promise.resolve(true),
    known: false,
    settling: false,
    ended,
    end,
  }
  entries.set(run.jobId, entry)
  return entry
}

function finish(entry: Entry, change: Partial<ScriptRun>): void {
  entry.unfollow?.()
  entry.unfollow = undefined
  patch(entry, { holds: false, error: undefined, ...change })
  entry.end()
}

/* ── the worker's record ── */

const ENDED = {
  finished: 'finished',
  failed: 'failed',
  killed: 'stopped',
} as const

function applyEnd(
  entry: Entry,
  status: keyof typeof ENDED,
  end: { exitCode?: number | null; durationMs: number },
  job: JobRecord | null,
): void {
  // The script's own output is one stream (see `start`); the other holds only
  // what the worker says, such as why it stopped the job.
  const output =
    status === 'failed'
      ? [job?.stdout, job?.stderr]
      : status === 'killed'
        ? [job?.stderr]
        : []
  finish(entry, {
    state: ENDED[status],
    exitCode: end.exitCode ?? undefined,
    durationMs: Math.max(0, end.durationMs),
    endedAtMs: Date.now(),
    output: lastLines(output.filter(Boolean).join('\n')) || undefined,
    cut: status === 'failed' && job?.stdout_truncated === true,
  })
}

/** Take over what the worker's record says; true when the job has ended. */
function applyJob(entry: Entry, job: JobRecord): boolean {
  if (job.status === 'running') {
    if (entry.run.state === 'lost') patch(entry, { state: 'running' })
    return false
  }
  applyEnd(
    entry,
    job.status,
    {
      exitCode: job.exit_code,
      durationMs: (job.finished_at_ms ?? Date.now()) - job.started_at_ms,
    },
    job,
  )
  return true
}

/** The worker's event: it carries no output, so a failed job is read. */
async function onFinished(entry: Entry, payload: unknown): Promise<void> {
  const event = (payload ?? {}) as {
    status?: string
    exit_code?: number | null
    duration_ms?: number
  }
  const status = event.status as keyof typeof ENDED
  if (!(status in ENDED) || entry.settling || !openRun(entry)) return
  entry.settling = true
  const job =
    status === 'finished'
      ? null
      : await readJob(entry.run.jobId).catch(() => null)
  entry.settling = false
  if (!openRun(entry)) return
  applyEnd(
    entry,
    status,
    { exitCode: event.exit_code, durationMs: event.duration_ms ?? 0 },
    job,
  )
}

/** Its end is still to come, as far as this page knows. */
function openRun(entry: Entry): boolean {
  return isRunning(entry.run) || entry.unfollow !== undefined
}

async function follow(entry: Entry): Promise<void> {
  void watch()
  const unfollow = await subscribeObserved(
    'shell::on-job-finished',
    { args: { job_id: entry.run.jobId } },
    (payload) => void onFinished(entry, payload),
    { handler: HANDLER },
  )
  // The end may have come with the observer.
  if (isRunning(entry.run)) entry.unfollow = unfollow
  else unfollow()
}

/* ── a worker that went away ── */

/** Read every open run once: its worker may have restarted without it. */
async function check(): Promise<void> {
  await Promise.all(
    [...entries.values()]
      .filter((entry) => entry.known && !entry.settling && openRun(entry))
      .map(async (entry) => {
        try {
          const job = await readJob(entry.run.jobId)
          if (openRun(entry)) applyJob(entry, job)
        } catch (err) {
          if (!openRun(entry)) return
          if (isForgotten(err)) finish(entry, { state: 'lost' })
          else if (isFunctionNotFound(err)) {
            // It may come back with the job: the observer stays.
            patch(entry, { state: 'lost', holds: false })
            entry.end()
          }
        }
      }),
  )
}

function scheduleCheck(): void {
  if (checkTimer) clearTimeout(checkTimer)
  checkTimer = setTimeout(() => {
    checkTimer = null
    void check()
  }, CHECK_AFTER_MS)
}

/** For the life of the page, once a run is followed. */
async function watch(): Promise<void> {
  if (watching) return
  watching = true
  try {
    const client = await getIiiClient()
    if (!listening)
      client.addConnectionStateListener((state) => {
        if (state === 'connected') scheduleCheck()
      })
    listening = true
    await subscribeObserved('engine::on-functions-changed', {}, scheduleCheck, {
      handler: HANDLER,
    })
  } catch {
    watching = false
  }
}

/* ── start, stop, dismiss ── */

export interface StartedScript {
  jobId: string
  /** Resolves when the script has ended, could not start, or was lost. */
  ended: Promise<void>
}

/**
 * Run a script for a chat, or ask first when nobody has said yes to its
 * command. Never rejects: what goes wrong is the run's `error`, on screen.
 * Null when the script already runs or asks for this chat.
 */
export function startScript(input: {
  chatId: string
  project: ScriptProject
  script: ProjectScript
  place: () => Promise<ScriptPlace>
  holds?: boolean
}): StartedScript | null {
  const { chatId, script } = input
  const before = scriptRunsOf(chatId).filter((r) => r.scriptId === script.id)
  if (before.some(isOpen)) return null
  for (const { jobId } of before) {
    entries.get(jobId)?.unfollow?.()
    entries.delete(jobId)
  }
  const entry = add({
    jobId: jobIdFor(chatId, script),
    chatId,
    scriptId: script.id,
    name: script.name,
    state: 'running',
    startedAtMs: Date.now(),
    holds: input.holds,
  })
  const run = () => {
    entry.started = start(entry, script.command, input.place)
  }
  if (isAllowed(input.project, script)) run()
  else {
    entry.run = {
      ...entry.run,
      state: 'asking',
      command: script.command,
      folders: input.project.folders,
      byItself: runsByItself(script) ?? undefined,
    }
    entry.isAllowed = () => isAllowed(input.project, script)
    entry.allow = () => {
      allowScripts(input.project, [script])
      patch(entry, {
        state: 'running',
        command: undefined,
        folders: undefined,
        byItself: undefined,
        startedAtMs: Date.now(),
      })
      run()
    }
  }
  emit()
  return { jobId: entry.run.jobId, ended: entry.ended }
}

async function start(
  entry: Entry,
  command: string,
  place: () => Promise<ScriptPlace>,
): Promise<boolean> {
  const job_id = entry.run.jobId
  try {
    const { cwd, env } = await place()
    // Before the job, so that the shortest one is not missed.
    await follow(entry)
    const client = await getIiiClient()
    try {
      await client.call('shell::exec_bg', {
        job_id,
        // The worker shows the job with this chat. One that does not know the
        // field yet leaves it out of account.
        started_for: entry.run.chatId,
        command: 'sh',
        // The command is an argument of its own, as it was typed. Its errors
        // go where its output goes: the last lines then are the last lines.
        args: ['-c', 'exec sh -c "$1" 2>&1', 'sh', command],
        cwd,
        env,
      })
    } catch (err) {
      // An answer that got lost is no answer: the job may run all the same.
      const job = await readJob(job_id).catch(() => null)
      if (!job) throw err
    }
    entry.known = true
    return true
  } catch (err) {
    finish(entry, { state: 'failed', error: errText(err) })
    return false
  }
}

/** The person has seen the command and said yes. */
export function allowScript(jobId: string): void {
  const entry = entries.get(jobId)
  if (entry?.run.state !== 'asking') return
  entry.allow?.()
  // The same command that asks in other chats has its yes too.
  for (const other of [...entries.values()])
    if (other.run.state === 'asking' && other.isAllowed?.()) other.allow?.()
}

/** The person said no: nothing ran, and nothing waits for it. */
export function refuseScript(jobId: string): void {
  const entry = entries.get(jobId)
  if (entry?.run.state === 'asking') dropRun(entry)
}

export async function stopScript(jobId: string): Promise<void> {
  const entry = entries.get(jobId)
  if (entry?.run.state !== 'running') return
  patch(entry, { state: 'stopping', error: undefined })
  // One that is still being started is stopped once it exists.
  if (!(await entry.started) || !isRunning(entry.run)) return
  try {
    const client = await getIiiClient()
    await client.call(
      'shell::kill',
      { job_id: jobId },
      { timeoutMs: READ_TIMEOUT_MS },
    )
    // Its record says how it ended, also when it had ended by itself.
    await check()
  } catch (err) {
    if (!isRunning(entry.run)) return
    if (isForgotten(err)) finish(entry, { state: 'lost' })
    else patch(entry, { state: 'running', error: errText(err) })
  }
}

/** Take an ended run off the screen, for good. */
export function dismissScript(jobId: string): void {
  const entry = entries.get(jobId)
  if (!entry || isOpen(entry.run)) return
  entry.unfollow?.()
  entries.delete(jobId)
  emit()
  rememberDismissed(jobId)
}

/* ── a page that opens the chat ── */

/**
 * The chat's runs from before this page: the ones that still run, and each
 * script's last one if it failed. The worker forgets an ended job after an
 * hour, and all of them when it restarts; this then says nothing.
 */
export async function restoreScriptRuns(chatId: string): Promise<void> {
  if (restored.has(chatId)) return
  restored.add(chatId)
  try {
    const client = await getIiiClient()
    const { jobs } = await client.call<{
      jobs: Array<Omit<JobRecord, 'stdout' | 'stderr'> & { id: string }>
    }>('shell::list', {}, { timeoutMs: READ_TIMEOUT_MS })
    const latest = new Map<string, (typeof jobs)[number]>()
    for (const job of jobs) {
      const named = parseJobId(job.id)
      if (named?.chatId !== chatId) continue
      const other = latest.get(named.scriptId)
      if (!other || other.started_at_ms < job.started_at_ms)
        latest.set(named.scriptId, job)
    }
    const gone = dismissedJobs()
    await Promise.all(
      [...latest.values()].map(async (job) => {
        const named = parseJobId(job.id)
        const shown = job.status === 'running' || job.status === 'failed'
        if (!named || !shown || gone.includes(job.id)) return
        // Read before it shows: the list may be older than the job's end.
        const now = await readJob(job.id).catch(() => null)
        const here = scriptRunsOf(chatId)
        if (!now || here.some((run) => run.scriptId === named.scriptId)) return
        const entry = add({
          ...named,
          state: 'running',
          startedAtMs: now.started_at_ms,
        })
        entry.known = true
        if (applyJob(entry, now)) return
        emit()
        // One that ended in between is sent to a new observer again.
        await follow(entry).catch(() => dropRun(entry))
      }),
    )
  } catch {
    restored.delete(chatId)
  }
}

/** Without its event a run could show as running forever. */
function dropRun(entry: Entry): void {
  entries.delete(entry.run.jobId)
  emit()
  entry.end()
}

/** Tests and stories: these runs, or none, with no worker behind them. */
export function seedScriptRunsForTests(runs: readonly ScriptRun[]): void {
  for (const entry of entries.values()) entry.unfollow?.()
  entries.clear()
  restored.clear()
  watching = false
  listening = false
  for (const run of runs) add(run)
  emit()
}
