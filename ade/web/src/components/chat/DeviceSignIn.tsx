import {
  Check,
  CircleAlert,
  Copy,
  ExternalLink,
  LoaderCircle,
  LogIn,
} from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'
import { readableError } from '@/lib/onboarding/api'
import type { DeviceProvider } from '@/lib/onboarding/catalog'
import {
  createLoginPoller,
  type DeviceCode,
  type DevicePollStatus,
  type LoginPoller,
  POLL_TRIES,
  pollDeviceLogin,
  startDeviceLogin,
} from '@/lib/onboarding/device-login'
import { cn } from '@/lib/utils'
import { SignInHead } from './SignInHead'

type Phase = 'idle' | 'fetching' | 'code' | 'waiting' | 'connected' | 'stopped'

function pollMessage(status: DevicePollStatus, site: string): string | null {
  switch (status) {
    case 'pending':
    case 'slow_down':
      return `Waiting for you to enter the code on ${site}.`
    case 'expired':
      return 'The code expired. Retry for a new one.'
    case 'denied':
      return `${site} sign-in was denied. Retry to start again.`
    case 'failed':
      return `The ${site} sign-in did not finish. Retry to start again.`
    default:
      return null
  }
}

/** A finished check that needs a new code: Retry fetches one. */
const STOPPED: ReadonlySet<DevicePollStatus> = new Set([
  'expired',
  'denied',
  'failed',
])

/** How long a copy shows as done. */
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

/** A code nobody used yet is replaced this long before it expires. */
const RENEW_MARGIN_MS = 30_000

/**
 * The code each provider handed out, kept across remounts: a wizard that
 * re-renders must not swap the code the person is typing for a new one.
 */
const issued = new Map<string, { code: DeviceCode; expiresAt: number }>()

function liveCode(providerId: string): DeviceCode | null {
  const entry = issued.get(providerId)
  return entry && entry.expiresAt - Date.now() > RENEW_MARGIN_MS
    ? entry.code
    : null
}

/** An install step's note as a line of its own: "Asking GitHub for a code…". */
function progress(note: string): string {
  const line = `${note.charAt(0).toUpperCase()}${note.slice(1)}`
  return /[.…]$/.test(line) ? line : `${line}…`
}

/**
 * The device-flow sign-in (GitHub Copilot, Codex). The one-time code shows
 * first — at once when the worker runs, after Get code (which adds the
 * worker) when it does not — so the person has it before the provider's page
 * opens. The code is kept until it expires, and an unused one is replaced
 * before that. Authenticate copies it, opens the page, and the ADE checks for
 * the sign-in 8 s later and then every 5 s, five tries; a return to this tab
 * or Retry starts a new round of five, 5 s apart. A spinner turns while
 * checks are due, and the status counts the tries that failed. Only an
 * expired, denied or failed sign-in gets a new code from Retry. New code gets
 * one at any time.
 */
export function DeviceSignIn({
  provider,
  installed = true,
  heading = true,
  onConnected,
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
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [phase, setPhase] = useState<Phase>(installed ? 'fetching' : 'idle')
  const [code, setCode] = useState<DeviceCode | null>(null)
  const [message, setMessage] = useState<string | null>(null)
  /** Checks are scheduled (the spinner turns). */
  const [checking, setChecking] = useState(false)
  /** Checks in the current round that did not return the token. */
  const [failed, setFailed] = useState(0)
  /** The code was just copied: the copy control shows it for a moment. */
  const [copied, setCopied] = useState(false)
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const poller = useRef<LoginPoller | null>(null)
  const generation = useRef(0)
  const onConnectedRef = useRef(onConnected)
  onConnectedRef.current = onConnected

  /** Fetch a code; resolves to it, or null when a newer fetch replaced it. */
  const fetchCode = useCallback(async (): Promise<DeviceCode | null> => {
    poller.current?.stop()
    const mine = ++generation.current
    setPhase('fetching')
    setMessage(null)
    try {
      const next = await startDeviceLogin(provider, ({ note }) => {
        if (note && generation.current === mine) setMessage(progress(note))
      })
      if (generation.current !== mine) return null
      issued.set(provider.providerId, {
        code: next,
        expiresAt: Date.now() + (next.expires_in ?? 900) * 1_000,
      })
      setCode(next)
      setMessage(null)
      setPhase('code')
      return next
    } catch (error) {
      if (generation.current !== mine) return null
      setMessage(readableError(error))
      setPhase('stopped')
      return null
    }
  }, [provider])

  // A running worker hands out a code without being asked; one already
  // handed out (before a remount) is shown again instead.
  useEffect(() => {
    const kept = liveCode(provider.providerId)
    if (kept) {
      setCode(kept)
      setPhase('code')
    } else if (installed) {
      void fetchCode()
    }
    return () => {
      generation.current++
      poller.current?.stop()
    }
  }, [installed, fetchCode, provider.providerId])

  // An unused code is replaced before the provider expires it.
  useEffect(() => {
    if (phase !== 'code' || !code?.expires_in) return
    const timer = setTimeout(
      () => void fetchCode(),
      Math.max(code.expires_in * 1_000 - RENEW_MARGIN_MS, 1_000),
    )
    return () => clearTimeout(timer)
  }, [phase, code, fetchCode])

  const checkNow = useCallback(() => {
    setChecking(true)
    setFailed(0)
    poller.current?.restart()
  }, [])

  // Back on this tab: switching tabs does not always focus the window, so
  // listen for both.
  useEffect(() => {
    if (phase !== 'waiting') return
    const onReturn = () => {
      if (document.visibilityState === 'visible') checkNow()
    }
    window.addEventListener('focus', onReturn)
    document.addEventListener('visibilitychange', onReturn)
    return () => {
      window.removeEventListener('focus', onReturn)
      document.removeEventListener('visibilitychange', onReturn)
    }
  }, [phase, checkNow])

  const watch = (current: DeviceCode) => {
    poller.current?.stop()
    setPhase('waiting')
    setMessage(pollMessage('pending', provider.site))
    setChecking(true)
    setFailed(0)
    const next = createLoginPoller({
      poll: () => pollDeviceLogin(provider, current.device_code),
      minIntervalMs: (current.interval ?? 5) * 1_000,
      onIdle: () => setChecking(false),
      onResult: (result, attempt) => {
        if (result !== 'ok') setFailed(attempt)
        if (result instanceof Error) {
          setMessage(readableError(result))
        } else if (result === 'ok') {
          issued.delete(provider.providerId)
          setChecking(false)
          setPhase('connected')
          setMessage(null)
          onConnectedRef.current?.()
        } else {
          setMessage(pollMessage(result, provider.site))
          if (STOPPED.has(result)) {
            issued.delete(provider.providerId)
            setChecking(false)
            setPhase('stopped')
          }
        }
      },
    })
    poller.current = next
    next.begin()
  }

  useEffect(
    () => () => {
      if (copiedTimer.current) clearTimeout(copiedTimer.current)
    },
    [],
  )

  const copy = async (current: DeviceCode) => {
    const ok = await copyTextToClipboard(current.user_code)
    if (!ok) return
    if (copiedTimer.current) clearTimeout(copiedTimer.current)
    setCopied(true)
    copiedTimer.current = setTimeout(() => setCopied(false), COPIED_MS)
  }

  const authenticate = (current: DeviceCode) => {
    void copy(current)
    window.open(current.verification_uri, '_blank', 'noopener')
    watch(current)
  }

  /**
   * Check again at once with the same code. A code the provider expired or
   * refused cannot be checked again: that one is replaced, and Authenticate
   * opens the page with the new one.
   */
  const retry = () => {
    if (phase === 'waiting') checkNow()
    else void fetchCode()
  }

  const showCode =
    code !== null && phase !== 'connected' && phase !== 'fetching'
  const intro =
    phase === 'idle'
      ? `Uses ${provider.plan}, no API key. Get code adds ${provider.worker} and shows a one-time code for ${provider.site}.`
      : phase === 'connected'
        ? `Uses ${provider.plan}. Its models appear in a few seconds.`
        : heading
          ? `Uses ${provider.plan}, no API key.`
          : null
  const size = phone ? 'touch' : 'lg'
  // A code that expired or was refused is no use: Retry gets another one.
  const stopped = phase === 'stopped'
  const checksDue = phase === 'fetching' || (phase === 'waiting' && checking)
  return (
    <section
      aria-label={`${provider.title} sign-in`}
      className={cn(
        '@container flex flex-col gap-3 font-inter text-sm text-ink',
        // In the wizard it opens under a provider's row, which has its name.
        !heading && 'rounded-xl border border-edge bg-card p-3.5',
      )}
    >
      {heading || phase === 'connected' ? (
        <SignInHead
          icon={LogIn}
          title={`Sign in with ${provider.site}`}
          state={
            phase === 'connected'
              ? { kind: 'ok', label: 'Signed in' }
              : undefined
          }
        />
      ) : null}
      {intro ? <p className="text-pretty text-ink-faint">{intro}</p> : null}
      {showCode && code ? (
        <div className="flex flex-col gap-2 pt-1">
          <span className="text-body text-ink-faint">Your one-time code</span>
          <Pressable
            onClick={() => void copy(code)}
            aria-label={
              copied
                ? `Code ${code.user_code} copied`
                : `Copy code ${code.user_code}`
            }
            className={cn(
              'flex h-16 items-center justify-between gap-3 rounded-xl border bg-field px-4 text-left transition-colors duration-(--motion-duration-control) hover:bg-surface-hover',
              copied ? 'border-ok/50' : 'border-input',
            )}
          >
            <span
              data-keep-mono
              className="font-mono text-2xl tracking-widest whitespace-nowrap text-ink select-all"
            >
              {code.user_code}
            </span>
            <span
              className={cn(
                'flex shrink-0 items-center gap-1.5 font-medium',
                copied ? 'text-ok' : 'text-ink-faint',
              )}
              aria-hidden
            >
              {copied ? (
                <Check className="size-4 shrink-0" />
              ) : (
                <Copy className="size-4 shrink-0" />
              )}
              {copied ? 'Copied' : 'Copy'}
            </span>
          </Pressable>
          <p className="text-body text-ink-faint">
            Paste it at{' '}
            <a
              href={code.verification_uri}
              target="_blank"
              rel="noopener noreferrer"
              className="font-medium wrap-anywhere text-ink underline decoration-ink-ghost underline-offset-2 hover:decoration-ink"
            >
              {pageLabel(code.verification_uri)}
            </a>
            .
          </p>
          <span className="sr-only" role="status" aria-live="polite">
            {copied ? 'Code copied to the clipboard.' : ''}
          </span>
        </div>
      ) : null}
      {phase === 'fetching' || (message && phase !== 'connected') ? (
        <p
          className={cn(
            'flex items-start gap-2.5 text-pretty',
            stopped ? 'text-alert' : 'text-ink',
          )}
          role="status"
          aria-live="polite"
        >
          {checksDue ? (
            <LoaderCircle
              className="iii-ui-spin mt-0.5 size-4 shrink-0 text-ink-faint"
              aria-hidden
            />
          ) : stopped ? (
            <CircleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          ) : null}
          <span className="min-w-0 wrap-anywhere">
            {message ?? (phase === 'fetching' ? 'Getting a code…' : null)}
            {phase === 'waiting' && failed > 0
              ? ` ${failed}/${POLL_TRIES} retries failed.`
              : null}
            {phase === 'waiting' && !checking
              ? ` Come back to this tab or ${phone ? 'tap' : 'click'} Retry to check again.`
              : null}
          </span>
        </p>
      ) : null}
      {phase !== 'connected' && phase !== 'fetching' ? (
        // The one thing to do next takes the width; what else there is shares
        // the row under it, or beside it where there is room.
        <div className="flex flex-col gap-2 pt-1 @md:flex-row">
          {phase === 'idle' ? (
            <Button size={size} onClick={() => void fetchCode()}>
              <LogIn aria-hidden data-icon="inline-start" />
              Get code
            </Button>
          ) : phase === 'code' && code ? (
            <Button size={size} onClick={() => authenticate(code)}>
              Copy code &amp; open {provider.site}
              <ExternalLink aria-hidden data-icon="inline-end" />
            </Button>
          ) : phase === 'waiting' && code ? (
            <Button
              size={size}
              nativeButton={false}
              render={
                <a
                  href={code.verification_uri}
                  target="_blank"
                  rel="noopener noreferrer"
                />
              }
            >
              <ExternalLink aria-hidden data-icon="inline-start" />
              Open {provider.site}
            </Button>
          ) : (
            <Button size={size} onClick={retry}>
              Retry
            </Button>
          )}
          {phase === 'waiting' || phase === 'code' ? (
            <div className="flex gap-2">
              {phase === 'waiting' ? (
                <Button
                  variant="secondary"
                  size={size}
                  onClick={retry}
                  className="flex-1"
                >
                  Retry
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size={size}
                onClick={() => void fetchCode()}
                className="flex-1"
              >
                New code
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  )
}
