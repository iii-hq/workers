import { Check, Copy } from '@iii-workers/icons'
import { type ReactNode, useEffect, useId, useRef, useState } from 'react'
import {
  ClaudeInstallLine,
  ClaudeInstallLog,
} from '@/components/onboarding/ClaudeInstallLine'
import { CommandLine, Terminal } from '@/components/onboarding/parts'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { IconButton } from '@/components/ui/IconButton'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  cancelLogin,
  parseAccountsError,
  refreshClaudeAccounts,
  startLogin,
  submitLoginCode,
} from '@/lib/backend/claude-accounts'
import * as W from '@/lib/claude-sign-in-words'
import { copyTextToClipboard } from '@/lib/clipboard'
import { CLAUDE_INSTALL_COMMAND } from '@/lib/onboarding/catalog'
import {
  type ClaudeInstallProgress,
  installClaude,
} from '@/lib/onboarding/claude-install'
import { AccountDot } from './AccountCard'
import {
  ChatSheetActions,
  ChatSheetBody,
  ChatSheetContent,
  ChatSheetHeader,
  SheetError,
  SheetMark,
  SheetStatus,
  useActionSize,
} from './ChatSheet'

export interface SignInTarget {
  id: string
  name: string
  color: string
  email: string | null
  /** Just added: "new account". */
  isNew?: boolean
  /** Signed in before: "sign in again". */
  again?: boolean
}

type Phase =
  | { kind: 'starting' }
  | { kind: 'installing'; progress: ClaudeInstallProgress }
  | {
      kind: 'waiting'
      loginId: string
      url: string
      expiresAtMs: number
      email: string | null
      hint: string | null
    }
  | {
      kind: 'checking'
      loginId: string
      url: string
      expiresAtMs: number
      email: string | null
    }
  | { kind: 'done'; email: string | null; asked: string | null }
  | {
      kind: 'stopped'
      title: string
      body: string
      /** Claude Code is missing: show the command that installs it. */
      notInstalled?: boolean
      /** What the installer printed, when it failed. */
      log?: string[]
    }

/** One of the two steps: its number, what it asks, and the control for it. */
function Step({
  n,
  title,
  children,
}: {
  n: number
  title: ReactNode
  children: ReactNode
}) {
  return (
    <div className="flex items-start gap-3">
      <span
        aria-hidden
        className="flex size-6 shrink-0 items-center justify-center rounded-full border border-input text-body font-medium text-ink"
      >
        {n}
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-2.5">
        <span className="text-base leading-6 font-semibold text-ink">
          {title}
        </span>
        {children}
      </div>
    </div>
  )
}

/**
 * A Claude Code account's sign-in in the ADE (claude-login-ui, §4.3.1):
 * `tmux::accounts::login_start` with no browser on the engine, the link to
 * open here, the code pasted back, `login_code`. Done offers to make it the
 * global account when it isn't. Closing a sign-in under way cancels it. On a
 * machine without Claude Code it is installed first, then the sign-in starts.
 */
export function ClaudeSignInDialog({
  target,
  onOpenChange,
  globalName,
  globalWeek,
  isGlobal,
  onMakeGlobal,
}: {
  /** The account to sign in; null closes the dialog. */
  target: SignInTarget | null
  onOpenChange: (open: boolean) => void
  globalName: string | null
  globalWeek: number | null
  isGlobal: boolean
  onMakeGlobal?: (account: string) => void
}) {
  const open = target !== null
  const [phase, setPhase] = useState<Phase>({ kind: 'starting' })
  const [code, setCode] = useState('')
  const [copied, setCopied] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const loginRef = useRef<string | null>(null)
  const runRef = useRef(0)
  const installRef = useRef<AbortController | null>(null)
  const ids = useId()
  const codeRef = useRef<HTMLInputElement>(null)
  const actionSize = useActionSize()
  // Under a finger the first step is the link: no keyboard over it.
  const pointer = useMediaQuery(DESKTOP_POINTER_QUERY)

  const begin = async (account: SignInTarget) => {
    const run = ++runRef.current
    setPhase({ kind: 'starting' })
    setCode('')
    setCopied(false)
    try {
      const started = await startLogin(account.id).catch(async (err) => {
        const missing = parseAccountsError(err).code === 'not_installed'
        if (!missing || run !== runRef.current) throw err
        const abort = new AbortController()
        installRef.current = abort
        const installed = await installClaude({
          onProgress: (progress) => setPhase({ kind: 'installing', progress }),
          signal: abort.signal,
        })
        // Closed while it installed.
        if (!installed) return null
        if (installed.kind !== 'succeeded') {
          const failed = installed.kind === 'failed' ? installed : null
          setPhase({
            kind: 'stopped',
            title: failed ? W.INSTALL_FAILED_TITLE : W.NOT_INSTALLED_TITLE,
            body: failed?.error ?? W.CANNOT_INSTALL,
            notInstalled: true,
            log: failed?.log,
          })
          return null
        }
        setPhase({ kind: 'starting' })
        return startLogin(account.id)
      })
      if (!started) return
      if (run !== runRef.current) {
        void cancelLogin(started.loginId).catch(() => undefined)
        return
      }
      loginRef.current = started.loginId
      setPhase({
        kind: 'waiting',
        loginId: started.loginId,
        url: started.url,
        expiresAtMs: started.expiresAtMs,
        email: started.email ?? account.email,
        hint: null,
      })
    } catch (err) {
      if (run !== runRef.current) return
      const e = parseAccountsError(err)
      const notInstalled = e.code === 'not_installed'
      setPhase({
        kind: 'stopped',
        title: notInstalled ? W.NOT_INSTALLED_TITLE : W.START_FAILED_TITLE,
        body: e.message || W.NO_REASON,
        notInstalled,
      })
    }
  }

  // biome-ignore lint/correctness/useExhaustiveDependencies: one sign-in per opening
  useEffect(() => {
    if (!target) return
    void begin(target)
    return () => {
      runRef.current++
      installRef.current?.abort()
      const loginId = loginRef.current
      loginRef.current = null
      if (loginId) void cancelLogin(loginId).catch(() => undefined)
    }
  }, [target?.id])

  // The countdown.
  useEffect(() => {
    if (phase.kind !== 'waiting') return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [phase.kind])

  if (!target) return null
  const name = target.name

  const submit = async () => {
    if (phase.kind !== 'waiting') return
    const cleaned = code.replace(/\s+/g, '')
    if (!cleaned) return
    const run = runRef.current
    const { loginId, url, expiresAtMs, email } = phase
    setPhase({ kind: 'checking', loginId, url, expiresAtMs, email })
    try {
      const account = await submitLoginCode(loginId, cleaned)
      if (run !== runRef.current) return
      loginRef.current = null
      setPhase({ kind: 'done', email: account?.email ?? null, asked: email })
      void refreshClaudeAccounts(true)
    } catch (err) {
      if (run !== runRef.current) return
      const e = parseAccountsError(err)
      switch (e.code) {
        case 'invalid_code':
          setPhase({
            kind: 'waiting',
            loginId,
            url,
            expiresAtMs,
            email,
            hint: e.message,
          })
          break
        case 'rejected':
          setPhase({
            kind: 'waiting',
            loginId,
            url,
            expiresAtMs,
            email,
            hint: W.REJECTED,
          })
          break
        case 'expired':
          loginRef.current = null
          setPhase({
            kind: 'stopped',
            title: W.EXPIRED_TITLE,
            body: W.expiredBody(
              Math.max(0, expiresAtMs - Date.now()) || W.DEFAULT_LINK_MS,
              email,
            ),
          })
          break
        case 'gone':
          loginRef.current = null
          setPhase({
            kind: 'stopped',
            title: W.CANCELLED_TITLE,
            body: W.cancelledBody(name, e.message),
          })
          break
        default:
          loginRef.current = null
          setPhase({
            kind: 'stopped',
            title: W.FAILED_TITLE,
            body: e.message || W.NO_REASON,
          })
      }
    }
  }

  const close = () => onOpenChange(false)

  const formId = `${ids}-form`
  let actions: ReactNode = null
  if (phase.kind === 'waiting' || phase.kind === 'checking') {
    actions = (
      <>
        <Button size={actionSize} variant="secondary" onClick={close}>
          {W.CANCEL}
        </Button>
        <Button
          size={actionSize}
          type="submit"
          form={formId}
          disabled={phase.kind === 'checking' || !code.replace(/\s+/g, '')}
        >
          {phase.kind === 'checking' ? W.SIGNING_IN : W.SIGN_IN}
        </Button>
      </>
    )
  } else if (phase.kind === 'done') {
    actions =
      isGlobal || !onMakeGlobal ? (
        <Button size={actionSize} onClick={close}>
          {W.DONE}
        </Button>
      ) : (
        <>
          <Button size={actionSize} variant="secondary" onClick={close}>
            {W.NOT_NOW}
          </Button>
          <Button
            size={actionSize}
            className="min-w-0"
            onClick={() => {
              close()
              onMakeGlobal(target.id)
            }}
          >
            <span className="truncate">{W.makeGlobal(name)}</span>
          </Button>
        </>
      )
  } else if (phase.kind === 'stopped') {
    actions = (
      <>
        <Button size={actionSize} variant="secondary" onClick={close}>
          {W.CLOSE}
        </Button>
        <Button size={actionSize} onClick={() => void begin(target)}>
          {phase.notInstalled ? W.TRY_AGAIN : W.NEW_LINK}
        </Button>
      </>
    )
  } else {
    actions = (
      <Button size={actionSize} variant="secondary" onClick={close}>
        {W.CANCEL}
      </Button>
    )
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <ChatSheetContent
        data-claude-sign-in={target.id}
        initialFocus={pointer ? codeRef : undefined}
      >
        <ChatSheetHeader
          live
          leading={
            phase.kind === 'done' ? (
              <SheetMark kind="done" />
            ) : phase.kind === 'stopped' ? (
              <SheetMark kind="failed" />
            ) : null
          }
          title={
            phase.kind === 'done'
              ? W.signedIn(name)
              : phase.kind === 'stopped'
                ? phase.title
                : W.TITLE
          }
          subtitle={
            phase.kind === 'done' && phase.email ? (
              phase.email
            ) : (
              <span className="flex min-w-0 items-center gap-1.5">
                <AccountDot color={target.color} />
                <span className="truncate">
                  {W.subtitle(
                    name,
                    Boolean(target.isNew),
                    Boolean(target.again),
                  )}
                </span>
              </span>
            )
          }
        />
        <ChatSheetBody>
          {phase.kind === 'starting' ? (
            <SheetStatus>{W.GETTING_LINK}</SheetStatus>
          ) : null}

          {phase.kind === 'installing' ? (
            <ClaudeInstallLine progress={phase.progress} />
          ) : null}

          {phase.kind === 'waiting' || phase.kind === 'checking' ? (
            <>
              <Step n={1} title={W.STEP_OPEN}>
                <p className="text-sm text-ink-faint">
                  {W.openBody(name, phase.email)}
                </p>
                <div className="flex items-center gap-2">
                  <Button
                    size={actionSize}
                    className="min-w-0 flex-1"
                    nativeButton={false}
                    render={
                      <a
                        href={phase.url}
                        target="_blank"
                        rel="noopener noreferrer"
                      />
                    }
                  >
                    {W.OPEN}
                  </Button>
                  <IconButton
                    label={copied ? W.LINK_COPIED : W.COPY_LINK}
                    size={actionSize}
                    variant="secondary"
                    onClick={() => {
                      void copyTextToClipboard(phase.url).then((ok) => {
                        if (ok) setCopied(true)
                      })
                    }}
                  >
                    {copied ? (
                      <Check aria-hidden className="size-4" />
                    ) : (
                      <Copy aria-hidden className="size-4" />
                    )}
                  </IconButton>
                </div>
                <span className="text-body text-ink-faint tabular-nums">
                  {copied ? (
                    <span role="status">{`${W.LINK_COPIED} · `}</span>
                  ) : null}
                  {W.linkWorks(W.DEFAULT_LINK_MS)}
                  {phase.expiresAtMs > 0
                    ? ` · ${W.left(phase.expiresAtMs, now)} left`
                    : ''}
                </span>
              </Step>
              <Step
                n={2}
                title={<label htmlFor={`${ids}-code`}>{W.STEP_PASTE}</label>}
              >
                <form
                  id={formId}
                  noValidate
                  className="flex flex-col gap-2"
                  onSubmit={(e) => {
                    e.preventDefault()
                    void submit()
                  }}
                >
                  <Input
                    ref={codeRef}
                    id={`${ids}-code`}
                    name="claude-sign-in-code"
                    value={code}
                    className="h-control-touch"
                    autoComplete="off"
                    autoCapitalize="off"
                    autoCorrect="off"
                    spellCheck={false}
                    enterKeyHint="go"
                    placeholder={W.PLACEHOLDER}
                    disabled={phase.kind === 'checking'}
                    aria-invalid={
                      phase.kind === 'waiting' && phase.hint ? true : undefined
                    }
                    onChange={(e) => setCode(e.currentTarget.value)}
                  />
                  {phase.kind === 'waiting' && phase.hint ? (
                    <SheetError>{phase.hint}</SheetError>
                  ) : null}
                  {phase.kind === 'checking' ? (
                    <SheetStatus>{W.CHECKING}</SheetStatus>
                  ) : null}
                </form>
              </Step>
            </>
          ) : null}

          {phase.kind === 'done' ? (
            <>
              {W.otherPerson(phase.asked, phase.email) ? (
                <p className="text-sm text-warn">
                  {W.otherPerson(phase.asked, phase.email)}
                </p>
              ) : null}
              {isGlobal || (globalName && onMakeGlobal) ? (
                <p className="border-t border-edge pt-3 text-sm text-ink">
                  {isGlobal
                    ? W.isGlobal(name)
                    : W.offer(name, globalName ?? '', globalWeek)}
                </p>
              ) : null}
            </>
          ) : null}

          {phase.kind === 'stopped' ? (
            <>
              <p className="text-sm break-words text-ink">{phase.body}</p>
              {phase.log ? (
                <div className="rounded-lg border border-edge bg-card px-3.5 py-3 empty:hidden">
                  <ClaudeInstallLog log={phase.log} />
                </div>
              ) : null}
              {phase.notInstalled ? (
                <div className="flex flex-col gap-2">
                  <p className="text-sm text-ink-faint">{W.INSTALL_BY_HAND}</p>
                  <Terminal>
                    <CommandLine command={CLAUDE_INSTALL_COMMAND} />
                  </Terminal>
                </div>
              ) : null}
            </>
          ) : null}
        </ChatSheetBody>
        <ChatSheetActions stacked={phase.kind === 'done'}>
          {actions}
        </ChatSheetActions>
      </ChatSheetContent>
    </Dialog>
  )
}
