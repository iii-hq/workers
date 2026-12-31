/**
 * Getting the Claude Code CLI from the ADE. The provider-claude-code worker
 * runs Anthropic's own installer in the background; the ADE starts it (or
 * joins the one in progress) and reads its status until it ends. The
 * installer reports no download progress, so there is only that it runs and
 * since when.
 *
 * A provider-claude-code older than these functions can install nothing: the
 * caller shows the command to run by hand.
 */

import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import {
  addWorkersWithProgress,
  installedWorkerNames,
  readableError,
} from './api'
import { awaitFunctions } from './functions'

export const CLAUDE_INSTALL_FN = 'provider::claude-code::install'
export const CLAUDE_INSTALL_STATUS_FN = 'provider::claude-code::install::status'
const CLAUDE_WORKER = 'provider-claude-code'

export const CLAUDE_INSTALL_POLL_MS = 2_000
/** Reads in a row that may fail (a worker restarting) before giving up. */
export const CLAUDE_INSTALL_MISSES = 30
/** A worker that just connected registers its functions well within this. */
const REGISTER_TIMEOUT_MS = 5_000

const ADDING = `Adding the ${CLAUDE_WORKER} worker, which installs Claude Code`
const INSTALLING = 'Installing Claude Code from claude.ai to ~/.local/bin'
const INTERRUPTED =
  'The install was interrupted: the worker running it restarted or stopped answering.'

const STATES = ['idle', 'running', 'succeeded', 'failed'] as const

/** What both functions answer. */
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
    const client = await getIiiClient()
    let status = parseClaudeInstallStatus(
      await client.call(CLAUDE_INSTALL_FN, {}, { timeoutMs: 30_000 }),
    )
    let misses = 0
    while (status.state === 'running' && !signal.aborted) {
      onProgress({ line: INSTALLING, since: status.startedAtMs ?? asked })
      await new Promise((resolve) =>
        setTimeout(resolve, CLAUDE_INSTALL_POLL_MS),
      )
      if (signal.aborted) return null
      try {
        status = parseClaudeInstallStatus(
          await client.call(
            CLAUDE_INSTALL_STATUS_FN,
            {},
            { timeoutMs: 15_000 },
          ),
        )
        misses = 0
      } catch {
        misses += 1
        if (misses === CLAUDE_INSTALL_MISSES) break
      }
    }
    if (signal.aborted) return null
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
