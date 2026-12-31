/**
 * Getting the Claude Code CLI from the ADE. The provider-claude-code worker
 * runs Anthropic's own installer in the background; the ADE starts it (or
 * joins the one in progress) and follows it to its end. The installer reports
 * no download progress, so there is only that it runs and since when.
 *
 * Its status arrives as `provider::claude-code::install::on-changed` events —
 * no polling. The ADE observes them before it starts the install. They come in
 * no sure order, and none comes from a worker that is gone, so
 * `provider::claude-code::install::status` is what decides: it is read once
 * for an event that says the install ended, once when the events go quiet, and
 * once when the worker's own time limit is over.
 *
 * A provider-claude-code older than these functions can install nothing: the
 * caller shows the command to run by hand.
 */

import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import {
  addWorkersWithProgress,
  installedWorkerNames,
  readableError,
} from './api'
import { awaitFunctions } from './functions'

export const CLAUDE_INSTALL_FN = 'provider::claude-code::install'
export const CLAUDE_INSTALL_STATUS_FN = 'provider::claude-code::install::status'
export const CLAUDE_INSTALL_CHANGED_FN =
  'provider::claude-code::install::on-changed'
const CLAUDE_WORKER = 'provider-claude-code'

/** How long the events may go quiet before the status is read once. */
export const CLAUDE_INSTALL_SILENCE_MS = 30_000
/** The worker's own limit: it stops an install that runs longer. */
export const CLAUDE_INSTALL_LIMIT_MS = 10 * 60_000
/** For the worker to stop the install and say so. */
const LIMIT_MARGIN_MS = 30_000
/** A worker that just connected registers its functions well within this. */
const REGISTER_TIMEOUT_MS = 5_000

const ADDING = `Adding the ${CLAUDE_WORKER} worker, which installs Claude Code`
const INSTALLING = 'Installing Claude Code from claude.ai to ~/.local/bin'
const INTERRUPTED =
  'The install was interrupted: the worker running it restarted or stopped answering.'

const STATES = ['idle', 'running', 'succeeded', 'failed'] as const

/** What the three functions answer. */
export interface ClaudeInstallStatus {
  /** `idle`: no install ran since the worker started. */
  state: (typeof STATES)[number]
  startedAtMs: number | null
  path: string | null
  version: string | null
  error: string | null
  /** The last lines the installer printed, when it failed. */
  log: string[]
}

export type ClaudeInstallOutcome =
  | { kind: 'succeeded'; path: string | null; version: string | null }
  | { kind: 'failed'; error: string; log: string[] }
  /** The worker has no such function (an older provider-claude-code). */
  | { kind: 'unavailable' }

export interface ClaudeInstallProgress {
  /** What is happening, in words for the status line. */
  line: string
  /** When it began, for the time elapsed (ms since epoch). */
  since: number
}

export function parseClaudeInstallStatus(value: unknown): ClaudeInstallStatus {
  const row =
    value && typeof value === 'object' ? (value as Record<string, unknown>) : {}
  const text = (field: unknown) =>
    typeof field === 'string' && field ? field : null
  return {
    state: STATES.find((state) => state === row.state) ?? 'idle',
    startedAtMs:
      typeof row.started_at_ms === 'number' ? row.started_at_ms : null,
    path: text(row.path),
    version: text(row.version),
    error: text(row.error),
    log: Array.isArray(row.log)
      ? row.log.filter((line): line is string => typeof line === 'string')
      : [],
  }
}

const IDLE = parseClaudeInstallStatus({ state: 'idle' })
const NOT_LIVE = parseClaudeInstallStatus({
  state: 'failed',
  error:
    'The ADE cannot follow this install live. It keeps going in the background.',
})

/**
 * `claude` as a command, by its path: a shell may not have the installer's
 * folder on its PATH. One shell word, quoted when it needs it; a leading `~/`
 * stays outside the quotes, where the shell expands it.
 */
export function claudeCommand(path: string): string {
  const home = path.startsWith('~/') ? '~/' : ''
  const rest = path.slice(home.length)
  return /^[\w@%+=:,./-]+$/.test(rest)
    ? path
    : `${home}'${rest.replaceAll("'", "'\\''")}'`
}

/** One add at a time: ticking again while it runs must not ask compose twice. */
let adding: Promise<void> | null = null

function addClaudeWorker(): Promise<void> {
  adding ??= addWorkersWithProgress([CLAUDE_WORKER], () => undefined)
    .then(() =>
      // An older worker never registers it: the call itself will say so.
      awaitFunctions([CLAUDE_INSTALL_FN], {
        timeoutMs: REGISTER_TIMEOUT_MS,
      }).catch(() => undefined),
    )
    .finally(() => {
      adding = null
    })
  return adding
}

/**
 * Start the install, or join the one that runs, and wait for the status it
 * ends with; `idle` is an install that was interrupted. Resolves to `null`
 * once `signal` aborts.
 *
 * A new observer is told the status from before this install, and that may
 * arrive after this install's `running`. So no event ends the wait by itself:
 * one read decides, and one that fails is asked again after a silence.
 *
 * A worker that goes away tells nobody. A read that finds its function gone
 * ends the wait, and so does the worker's own limit, after one last read.
 */
async function followInstall(
  client: Pick<IiiClient, 'call'>,
  signal: AbortSignal,
  onRunning: (status: ClaudeInstallStatus) => void,
): Promise<ClaudeInstallStatus | null> {
  /** Whether `install` answered that it runs. */
  let running = false
  /** Whether an event reached this page; none means they cannot. */
  let seen = false
  let over = false
  let silence: ReturnType<typeof setTimeout> | undefined
  let limit: ReturnType<typeof setTimeout> | undefined
  let end!: (status: ClaudeInstallStatus | null) => void
  const ended = new Promise<ClaudeInstallStatus | null>((resolve) => {
    end = (status) => {
      over = true
      resolve(status)
    }
  })

  /** `null` when the worker did not answer. */
  const read = () =>
    client
      .call(CLAUDE_INSTALL_STATUS_FN, {}, { timeoutMs: 15_000 })
      .then(parseClaudeInstallStatus, (error) =>
        // A worker that is gone took its installer with it.
        isFunctionNotFound(error) ? IDLE : null,
      )
  const onEnded = async () => {
    const status = await read()
    if (status) {
      if (status.state !== 'running') end(status)
    }
    // Unread, the event may be older than this install: ask again later.
    else if (!over) quiet()
  }
  const onLimit = async () => {
    const status = await read()
    end(status && status.state !== 'running' ? status : IDLE)
  }
  const onSilence = async () => {
    const status = await read()
    if (status && status.state !== 'running') end(status)
    // No event to wait for, and asking again would be polling. A worker that
    // did not answer may still tell its observers.
    else if (status ? !seen : !unsubscribe) end(NOT_LIVE)
    // Another read may have ended the wait while this one was out.
    // Counted on this page's clock alone: the worker's may differ.
    else if (!over) {
      limit ??= setTimeout(onLimit, CLAUDE_INSTALL_LIMIT_MS + LIMIT_MARGIN_MS)
    }
  }
  const quiet = () => {
    clearTimeout(silence)
    silence = setTimeout(onSilence, CLAUDE_INSTALL_SILENCE_MS)
  }
  const keepWaiting = (status: ClaudeInstallStatus) => {
    onRunning(status)
    quiet()
  }

  // Without live events, the read after the silence still ends the wait.
  const unsubscribe = await subscribeObserved(
    CLAUDE_INSTALL_CHANGED_FN,
    {},
    (payload) => {
      seen = true
      if (!running) return
      const event = parseClaudeInstallStatus(payload)
      if (event.state === 'running') keepWaiting(event)
      else void onEnded()
    },
    { handler: 'iii::console::onboarding::claude_install' },
  ).catch(() => undefined)
  const onAbort = () => end(null)
  signal.addEventListener('abort', onAbort)
  try {
    if (signal.aborted) return null
    const answer = await Promise.race([
      client
        .call(CLAUDE_INSTALL_FN, {}, { timeoutMs: 30_000 })
        .then(parseClaudeInstallStatus),
      ended,
    ])
    if (answer?.state !== 'running') return answer
    running = true
    keepWaiting(answer)
    return await ended
  } finally {
    clearTimeout(silence)
    clearTimeout(limit)
    signal.removeEventListener('abort', onAbort)
    unsubscribe?.()
  }
}

/**
 * Install the Claude Code CLI and follow it to its end, adding the worker
 * that installs it when it is not running yet. Resolves to `null` once
 * `signal` aborts: the caller went away, and the install goes on without it.
 */
export async function installClaude({
  onProgress,
  signal,
}: {
  onProgress: (progress: ClaudeInstallProgress) => void
  signal: AbortSignal
}): Promise<ClaudeInstallOutcome | null> {
  const asked = Date.now()
  try {
    if (adding || !(await installedWorkerNames()).has(CLAUDE_WORKER)) {
      if (signal.aborted) return null
      onProgress({ line: ADDING, since: asked })
      await addClaudeWorker()
    }
    if (signal.aborted) return null
    onProgress({ line: INSTALLING, since: asked })
    const status = await followInstall(
      await getIiiClient(),
      signal,
      ({ startedAtMs }) =>
        onProgress({ line: INSTALLING, since: startedAtMs ?? asked }),
    )
    if (!status || signal.aborted) return null
    if (status.state === 'succeeded') {
      return { kind: 'succeeded', path: status.path, version: status.version }
    }
    if (status.state === 'failed') {
      return {
        kind: 'failed',
        error: status.error ?? 'Claude Code could not be installed.',
        log: status.log,
      }
    }
    return { kind: 'failed', error: INTERRUPTED, log: [] }
  } catch (error) {
    if (signal.aborted) return null
    if (isFunctionNotFound(error)) return { kind: 'unavailable' }
    return { kind: 'failed', error: readableError(error), log: [] }
  }
}
