/**
 * Sign-in for a provider that uses a device flow (GitHub Copilot, Codex):
 * the worker hands out a code, the person enters it on the provider's page,
 * and the ADE polls the worker until the sign-in lands. The device code
 * stays in memory here; only the user code is shown.
 */
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { StepProgress } from './api'
import { addWorkersWithProgress, installedWorkerNames } from './api'
import type { DeviceProvider } from './catalog'

export type DevicePollStatus =
  | 'ok'
  | 'pending'
  | 'slow_down'
  | 'expired'
  | 'denied'
  /** The worker ended the sign-in with an error, or another one replaced it. */
  | 'failed'

/** One poll's answer: the status, and the worker's reason when it failed. */
export interface DevicePoll {
  status: DevicePollStatus
  /** The worker's own code (`device_login_disabled`), when it gave one. */
  code?: string
  message?: string
}

export interface DeviceCode {
  user_code: string
  verification_uri: string
  /** What `loginPoll` follows: the provider's `handle` value. */
  device_code: string
  /** When the code stops working, ms since the epoch. */
  expires_at: number
  /** Seconds the provider wants between polls. */
  interval?: number
}

/** A provider that says nothing: GitHub's and ChatGPT's codes last 15 min. */
const DEFAULT_EXPIRES_IN_S = 900

/** The first check comes this long after the page was opened. */
export const FIRST_POLL_MS = 5_000
/** Then this apart, unless the provider asks for more. */
export const POLL_EVERY_MS = 5_000
/** A check that could not reach the worker is tried again after this. */
const RETRY_AFTER_ERROR_MS = 10_000

const TERMINAL: ReadonlySet<DevicePollStatus> = new Set([
  'ok',
  'expired',
  'denied',
  'failed',
])

export interface LoginPoller {
  /** Start checking, the first check `FIRST_POLL_MS` away. */
  begin(): void
  /** Back on the tab: check now, keeping the provider's interval. */
  checkNow(): void
  stop(): void
}

/**
 * Polls one check at a time from `begin` until a terminal status (`ok`,
 * `expired`, `denied`, `failed`) or `until`, when the code has expired and
 * `onResult` gets `expired` without a poll. An error counts as a result and
 * the polling goes on. The provider's `interval` is the floor between two
 * checks (GitHub answers `slow_down` to a faster one, and then asks for 5 s
 * more).
 */
export function createLoginPoller({
  poll,
  onResult,
  minIntervalMs = 0,
  until = Number.POSITIVE_INFINITY,
}: {
  poll: () => Promise<DevicePoll>
  onResult: (result: DevicePoll | Error) => void
  minIntervalMs?: number
  /** When the code expires, ms since the epoch. */
  until?: number
}): LoginPoller {
  let timer: ReturnType<typeof setTimeout> | undefined
  let stopped = false
  let started = false
  let inFlight = false
  let gap = Math.max(minIntervalMs, POLL_EVERY_MS)
  let last = 0

  const schedule = (delay: number) => {
    clearTimeout(timer)
    if (stopped) return
    const at = Math.max(Date.now() + delay, last + gap)
    timer = setTimeout(() => void check(), Math.max(0, at - Date.now()))
  }

  const check = async () => {
    if (stopped || inFlight) return
    if (Date.now() >= until) {
      stopped = true
      onResult({ status: 'expired' })
      return
    }
    inFlight = true
    last = Date.now()
    let result: DevicePoll | Error
    try {
      result = await poll()
    } catch (error) {
      result = error instanceof Error ? error : new Error(errText(error))
    }
    inFlight = false
    if (stopped) return
    if (!(result instanceof Error) && result.status === 'slow_down') {
      gap += 5_000
    }
    onResult(result)
    if (!(result instanceof Error) && TERMINAL.has(result.status)) {
      stopped = true
      return
    }
    schedule(result instanceof Error ? RETRY_AFTER_ERROR_MS : POLL_EVERY_MS)
  }

  return {
    begin() {
      if (stopped || started) return
      started = true
      last = Date.now()
      schedule(FIRST_POLL_MS)
    },
    checkNow() {
      if (stopped || !started) return
      schedule(0)
    },
    stop() {
      stopped = true
      clearTimeout(timer)
    },
  }
}

/**
 * Add the provider's worker when it is not running yet, then ask it for a
 * device code.
 */
export async function startDeviceLogin(
  provider: DeviceProvider,
  report: (progress: StepProgress) => void,
): Promise<DeviceCode> {
  const installed = await installedWorkerNames()
  if (!installed.has(provider.worker)) {
    await addWorkersWithProgress([provider.worker], report)
  }
  report({ note: `asking ${provider.site} for a code` })
  const client = await getIiiClient()
  const code = await client.call<
    Partial<Omit<DeviceCode, 'device_code' | 'expires_at'>> & {
      device_code?: string
      login_id?: string
      /** Seconds from now. */
      expires_in?: number
      /** Unix seconds, where the provider gives a deadline instead. */
      expires_at?: number
    }
  >(provider.loginStart, {})
  const handle = code?.[provider.handle]
  if (!code?.user_code || !code.verification_uri || !handle) {
    throw new Error(`${provider.title} did not return a sign-in code.`)
  }
  const now = Date.now()
  const expiresAt =
    code.expires_at !== undefined
      ? code.expires_at * 1_000
      : now + (code.expires_in ?? DEFAULT_EXPIRES_IN_S) * 1_000
  return {
    user_code: code.user_code,
    verification_uri: code.verification_uri,
    device_code: handle,
    expires_at: expiresAt,
    interval: code.interval,
  }
}

export async function pollDeviceLogin(
  provider: DeviceProvider,
  deviceCode: string,
): Promise<DevicePoll> {
  const client = await getIiiClient()
  const reply = await client.call<{
    status?: string
    error?: { code?: string; message?: string } | null
  }>(provider.loginPoll, { [provider.handle]: deviceCode })
  const detail = reply?.error
    ? {
        code: reply.error.code ?? undefined,
        message: reply.error.message ?? undefined,
      }
    : {}
  switch (reply?.status) {
    case 'ok':
    case 'slow_down':
    case 'expired':
    case 'denied':
      return { status: reply.status, ...detail }
    case 'error':
    case 'canceled':
      return { status: 'failed', ...detail }
    default:
      return { status: 'pending' }
  }
}

/**
 * End a sign-in on the worker, where the provider can (Codex). A provider
 * without a cancel (GitHub Copilot) lets the unused code lapse; nothing is
 * stored until the code is approved.
 */
export async function cancelDeviceLogin(
  provider: DeviceProvider,
  deviceCode: string,
): Promise<void> {
  if (!provider.loginCancel) return
  const client = await getIiiClient()
  await client.call(provider.loginCancel, { [provider.handle]: deviceCode })
}
