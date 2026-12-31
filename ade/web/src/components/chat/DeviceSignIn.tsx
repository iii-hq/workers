import {
  Check,
  Copy,
  ExternalLink,
  LoaderCircle,
  LogIn,
  RotateCw,
  Timer,
  X,
} from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/ui/Button'
import { Chip } from '@/components/ui/Chip'
import { Pressable } from '@/components/ui/Pressable'
import { copyTextToClipboard } from '@/lib/clipboard'
import { errCode } from '@/lib/errors'
import { readableError } from '@/lib/onboarding/api'
import type { DeviceProvider } from '@/lib/onboarding/catalog'
import {
  cancelDeviceLogin,
  createLoginPoller,
  type DeviceCode,
  type DevicePoll,
  type LoginPoller,
  pollDeviceLogin,
  startDeviceLogin,
} from '@/lib/onboarding/device-login'
import { cn } from '@/lib/utils'

/**
 * - `idle`: nothing asked yet (or the sign-in was cancelled): Sign in.
 * - `fetching`: a code is on its way.
 * - `code`: the code shows; the page was not opened from here yet.
 * - `waiting`: the page was opened, the worker is asked until the sign-in
 *   lands or the code expires.
 * - `connected`: it landed.
 * - `expired`: the code's time ran out: Get a new code.
 * - `stopped`: denied, failed, or a code could not be fetched: Try again.
 */
type Phase =
  | 'idle'
  | 'fetching'
  | 'code'
  | 'waiting'
  | 'connected'
  | 'expired'
  | 'stopped'

/** What the automatic copy did with a fresh code. */
type Clipboard = 'copied' | 'failed' | null

/** What to do when ChatGPT refuses device code sign-in for this account. */
export const DEVICE_LOGIN_DISABLED_HINT =
  'Turn on device code login in the ChatGPT security settings, or ask your workspace administrator.'

/** How long a manual copy shows as done. */
const COPIED_MS = 2_000

/** `https://github.com/login/device` as `github.com/login/device`. */
function pageLabel(uri: string): string {
  try {
    const url = new URL(uri)
    return `${url.host}${url.pathname.replace(/\/$/, '')}`
  } catch {
    return uri
  }
}

/** `14:54` for the time a code still works. */
export function countdown(remainingMs: number): string {
  const seconds = Math.max(0, Math.ceil(remainingMs / 1_000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

/** What a failed poll or start says, with the one fix the person can make. */
function failureMessage(
  site: string,
  error: { code?: string; message?: string },
  fallback: string,
): string {
  if (error.code === 'device_login_disabled') {
    return `${site} does not allow device code sign-in for this account. ${DEVICE_LOGIN_DISABLED_HINT}`
  }
  return error.message ? `${fallback} ${error.message}` : fallback
}

/**
 * The code each provider handed out, kept across remounts: a wizard that
 * re-renders must not swap the code the person is typing for a new one. A
 * sign-in that was already watching goes on watching when it comes back.
 */
const issued = new Map<
  string,
  { code: DeviceCode; phase: 'code' | 'waiting' }
>()

function liveCode(providerId: string) {
  const entry = issued.get(providerId)
  return entry && entry.code.expires_at > Date.now() ? entry : null
}

/**
 * The code each provider is being asked for right now. A second mount while
 * the first is still asking (React's development double mount, a row that
 * re-renders as the worker registers) joins that request: two starts in
 * flight would race on the worker, and whichever landed second would cancel
 * the code on screen.
 */
const starting = new Map<string, Promise<DeviceCode>>()

function startOnce(
  provider: DeviceProvider,
  report: Parameters<typeof startDeviceLogin>[1],
): Promise<DeviceCode> {
  const pending = starting.get(provider.providerId)
  if (pending) return pending
  const request = startDeviceLogin(provider, report).finally(() => {
    if (starting.get(provider.providerId) === request) {
      starting.delete(provider.providerId)
    }
  })
  starting.set(provider.providerId, request)
  return request
}

/**
 * The device-flow sign-in (GitHub Copilot, Codex, any provider whose worker
 * registers `login::start` and `login::poll`). The one-time code shows
 * first — at once when the worker runs, after Sign in (which adds the
 * worker) when it does not — and is copied to the clipboard once, as it
 * lands; Copy code copies it again. Open {site} opens the provider's page
 * and starts asking the worker, every few seconds, whether the sign-in
 * landed, until it does or the code expires; a return to this tab asks at
 * once. The time the code still works counts down beside the status. Cancel
 * ends the sign-in on the worker where it can (Codex) and drops the code;
 * an expired, denied or failed sign-in offers a new code.
 */
export function DeviceSignIn({
  provider,
  installed = true,
  heading = true,
  onConnected,
  onCancelled,
}: {
  provider: DeviceProvider
  /** The provider's worker runs, so a code can be fetched without asking. */
  installed?: boolean
  /**
   * Its own title and plan line. Off where the provider's row above already
   * says both (the setup wizard).
   */
  heading?: boolean
  /** The sign-in landed; the provider's catalog fills next. */
  onConnected?: () => void
  /** The person cancelled the sign-in. */
  onCancelled?: () => void
}) {
  const [phase, setPhase] = useState<Phase>(installed ? 'fetching' : 'idle')
  const [code, setCode] = useState<DeviceCode | null>(null)
  const [message, setMessage] = useState<string | null>(null)
  /** What the automatic copy did with this code. */
  const [clipboard, setClipboard] = useState<Clipboard>(null)
  /** The code was just copied by hand: the copy control shows it for a moment. */
  const [copied, setCopied] = useState(false)
  /** A check could not reach the worker; the next one is on its way. */
  const [unreachable, setUnreachable] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const poller = useRef<LoginPoller | null>(null)
  const generation = useRef(0)
  const onConnectedRef = useRef(onConnected)
  onConnectedRef.current = onConnected

  const stopWatching = useCallback(() => {
    poller.current?.stop()
    poller.current = null
  }, [])

  /** Copy a fresh code once, and say truthfully how it went. */
  const autoCopy = useCallback(async (fresh: DeviceCode, mine: number) => {
    const ok = await copyTextToClipboard(fresh.user_code)
    if (generation.current !== mine) return
    setClipboard(ok ? 'copied' : 'failed')
  }, [])

  /** Fetch a code; resolves to it, or null when a newer fetch replaced it. */
  const fetchCode = useCallback(async (): Promise<DeviceCode | null> => {
    stopWatching()
    const mine = ++generation.current
    setPhase('fetching')
    setMessage(null)
    setClipboard(null)
    setUnreachable(false)
    try {
      const next = await startOnce(provider, ({ note }) => {
        if (note && generation.current === mine) setMessage(note)
      })
      if (generation.current !== mine) return null
      issued.set(provider.providerId, { code: next, phase: 'code' })
      setCode(next)
      setMessage(null)
      setNow(Date.now())
      setPhase('code')
      void autoCopy(next, mine)
      return next
    } catch (error) {
      if (generation.current !== mine) return null
      setMessage(
        failureMessage(
          provider.site,
          { code: errCode(error), message: readableError(error) },
          `Could not start the ${provider.site} sign-in.`,
        ),
      )
      setPhase('stopped')
      return null
    }
  }, [provider, autoCopy, stopWatching])

  const watch = useCallback(
    (current: DeviceCode) => {
      stopWatching()
      const mine = generation.current
      issued.set(provider.providerId, { code: current, phase: 'waiting' })
      setPhase('waiting')
      setMessage(null)
      setUnreachable(false)
      const next = createLoginPoller({
        poll: () => pollDeviceLogin(provider, current.device_code),
        minIntervalMs: (current.interval ?? 0) * 1_000,
        until: current.expires_at,
        onResult: (result: DevicePoll | Error) => {
          if (generation.current !== mine) return
          if (result instanceof Error) {
            setUnreachable(true)
            return
          }
          setUnreachable(false)
          switch (result.status) {
            case 'ok':
              issued.delete(provider.providerId)
              setPhase('connected')
              setMessage(null)
              onConnectedRef.current?.()
              return
            case 'expired':
              issued.delete(provider.providerId)
              setPhase('expired')
              setMessage(null)
              return
            case 'denied':
              issued.delete(provider.providerId)
              setPhase('stopped')
              setMessage(
                `${provider.site} denied the sign-in. Try again for a new code.`,
              )
              return
            case 'failed':
              issued.delete(provider.providerId)
              setPhase('stopped')
              setMessage(
                failureMessage(
                  provider.site,
                  result,
                  `The ${provider.site} sign-in did not finish.`,
                ),
              )
              return
            default:
              return
          }
        },
      })
      poller.current = next
      next.begin()
    },
    [provider, stopWatching],
  )

  // A running worker hands out a code without being asked; one already
  // handed out (before a remount) is shown again instead, and one that was
  // being watched is watched again.
  useEffect(() => {
    const kept = liveCode(provider.providerId)
    if (kept) {
      generation.current++
      setCode(kept.code)
      setNow(Date.now())
      if (kept.phase === 'waiting') watch(kept.code)
      else setPhase('code')
    } else if (installed) {
      void fetchCode()
    }
    return () => {
      generation.current++
      stopWatching()
    }
  }, [installed, fetchCode, watch, provider.providerId, stopWatching])

  // The countdown, and the end of the code's time.
  const showingCode = phase === 'code' || phase === 'waiting'
  useEffect(() => {
    if (!showingCode || !code) return
    const tick = () => {
      const at = Date.now()
      setNow(at)
      if (at >= code.expires_at) {
        stopWatching()
        issued.delete(provider.providerId)
        setPhase('expired')
        setMessage(null)
      }
    }
    tick()
    const timer = setInterval(tick, 1_000)
    return () => clearInterval(timer)
  }, [showingCode, code, provider.providerId, stopWatching])

  // Back on this tab: the person may have approved the sign-in. Switching
  // tabs does not always focus the window, so listen for both. A code that
  // was only shown is watched from here on: the page may have been opened
  // by hand.
  useEffect(() => {
    if (!showingCode || !code) return
    const onReturn = () => {
      if (document.visibilityState !== 'visible') return
      if (phase === 'waiting') poller.current?.checkNow()
      else watch(code)
    }
    window.addEventListener('focus', onReturn)
    document.addEventListener('visibilitychange', onReturn)
    return () => {
      window.removeEventListener('focus', onReturn)
      document.removeEventListener('visibilitychange', onReturn)
    }
  }, [showingCode, phase, code, watch])

  useEffect(
    () => () => {
      if (copiedTimer.current) clearTimeout(copiedTimer.current)
    },
    [],
  )

  const copy = async (current: DeviceCode) => {
    const ok = await copyTextToClipboard(current.user_code)
    if (copiedTimer.current) clearTimeout(copiedTimer.current)
    if (!ok) {
      setClipboard('failed')
      setCopied(false)
      return
    }
    setClipboard('copied')
    setCopied(true)
    copiedTimer.current = setTimeout(() => setCopied(false), COPIED_MS)
  }

  const open = (current: DeviceCode) => {
    window.open(current.verification_uri, '_blank', 'noopener')
    if (phase !== 'waiting') watch(current)
  }

  const cancel = async () => {
    const current = code
    generation.current++
    stopWatching()
    issued.delete(provider.providerId)
    setCode(null)
    setPhase('idle')
    setMessage(null)
    setClipboard(null)
    setUnreachable(false)
    onCancelled?.()
    if (current) {
      await cancelDeviceLogin(provider, current.device_code).catch(
        (error: unknown) => {
          setMessage(
            `The sign-in may still be open on the worker: ${readableError(error)}`,
          )
        },
      )
    }
  }

  const remaining = code ? code.expires_at - now : 0
  const intro =
    phase === 'idle'
      ? installed
        ? `Uses ${provider.plan}, no API key.`
        : `Uses ${provider.plan}, no API key. Sign in adds ${provider.worker} and shows a one-time code for ${provider.site}.`
      : phase === 'connected'
        ? `Signed in — uses ${provider.plan}. Its models appear in a few seconds.`
        : heading
          ? `Uses ${provider.plan}, no API key.`
          : null
  const status =
    phase === 'fetching'
      ? (message ?? 'Getting a code…')
      : phase === 'waiting'
        ? unreachable
          ? 'Could not check the sign-in. Trying again.'
          : 'Waiting for approval in your browser…'
        : phase === 'code'
          ? clipboard === 'copied'
            ? `Code copied. Open ${provider.site} and paste it.`
            : clipboard === 'failed'
              ? `Copy the code, then open ${provider.site} and paste it.`
              : `Open ${provider.site} and enter the code.`
          : phase === 'expired'
            ? 'The code expired. Get a new one to sign in.'
            : phase === 'stopped'
              ? message
              : message
  const busy = phase === 'fetching' || phase === 'waiting'
  return (
    <section
      aria-label={`${provider.title} sign-in`}
      data-phase={phase}
      className="flex flex-col gap-3 rounded-xl bg-card p-3 ring-1 ring-card-edge"
    >
      {heading || phase === 'connected' ? (
        <header className="flex items-center justify-between gap-2">
          <span className="font-sans text-body font-medium text-ink">
            Sign in with {provider.site}
          </span>
          {phase === 'connected' ? <Chip tone="success">Signed in</Chip> : null}
        </header>
      ) : null}
      {intro ? (
        <p className="font-sans text-body leading-relaxed text-ink-faint">
          {intro}
        </p>
      ) : null}
      {showingCode && code ? (
        <div className="flex flex-col gap-1.5">
          <span className="font-sans text-xs font-medium text-ink-faint">
            Your one-time code
          </span>
          <Pressable
            onClick={() => void copy(code)}
            aria-label={
              copied
                ? `Code ${code.user_code} copied`
                : `Copy code ${code.user_code}`
            }
            className={cn(
              'group flex h-12 items-center justify-between gap-3 rounded-md border bg-panel-raised pr-2 pl-4 text-left transition-[border-color,background-color] duration-150',
              copied ? 'border-ok/50' : 'border-edge hover:border-input',
            )}
          >
            <span className="select-all font-mono text-lg font-semibold tracking-[0.18em] text-ink">
              {code.user_code}
            </span>
            <span
              className={cn(
                'flex h-8 items-center gap-1.5 rounded-sm px-2.5 font-sans text-body font-medium transition-colors duration-150',
                copied
                  ? 'text-ok'
                  : 'text-ink-faint group-hover:bg-surface-hover group-hover:text-ink',
              )}
              aria-hidden
            >
              {copied ? (
                <Check className="size-4 shrink-0" />
              ) : (
                <Copy className="size-4 shrink-0" />
              )}
              {copied ? 'Copied' : 'Copy code'}
            </span>
          </Pressable>
          <span className="font-sans text-xs text-ink-faint">
            Paste it at{' '}
            <a
              href={code.verification_uri}
              target="_blank"
              rel="noopener noreferrer"
              className="font-medium text-ink underline decoration-ink-ghost underline-offset-2 hover:decoration-ink"
            >
              {pageLabel(code.verification_uri)}
            </a>
            .
          </span>
          <span className="sr-only" role="status" aria-live="polite">
            {copied ? 'Code copied to the clipboard.' : ''}
          </span>
        </div>
      ) : null}
      {status ? (
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
          <p
            className={cn(
              'flex min-w-0 items-center gap-1.5 font-sans text-body',
              phase === 'stopped' ? 'text-ink' : 'text-ink-faint',
            )}
            role={phase === 'stopped' ? 'alert' : 'status'}
            aria-live="polite"
          >
            {busy ? (
              <LoaderCircle
                className="iii-ui-spin size-4 shrink-0"
                aria-hidden
              />
            ) : null}
            <span>{status}</span>
          </p>
          {showingCode && code ? (
            <span
              role="timer"
              aria-live="off"
              className="flex shrink-0 items-center gap-1 font-sans text-xs text-ink-faint tabular-nums"
            >
              <Timer className="size-4 shrink-0" aria-hidden />
              Expires in {countdown(remaining)}
            </span>
          ) : null}
        </div>
      ) : null}
      {phase !== 'connected' && phase !== 'fetching' ? (
        <span className="flex flex-wrap items-center gap-2">
          {phase === 'idle' ? (
            <Button size="sm" onClick={() => void fetchCode()}>
              <LogIn aria-hidden />
              Sign in with {provider.site}
            </Button>
          ) : null}
          {showingCode && code ? (
            <Button size="sm" onClick={() => open(code)}>
              <ExternalLink aria-hidden />
              Open {provider.site}
            </Button>
          ) : null}
          {phase === 'expired' || phase === 'stopped' ? (
            <Button size="sm" onClick={() => void fetchCode()}>
              <RotateCw aria-hidden />
              {phase === 'expired' ? 'Get a new code' : 'Try again'}
            </Button>
          ) : null}
          {showingCode ? (
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto"
              onClick={() => void cancel()}
            >
              <X aria-hidden />
              Cancel sign-in
            </Button>
          ) : null}
        </span>
      ) : null}
    </section>
  )
}
