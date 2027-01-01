import { useEffect, useId, useRef, useState } from 'react'
import {
  ClaudeInstallLine,
  ClaudeInstallLog,
} from '@/components/onboarding/ClaudeInstallLine'
import { CommandLine, Terminal } from '@/components/onboarding/parts'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { PrivateSentence, PrivateText } from '@/components/ui/PrivateText'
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
      email?: string | null
      /** Claude Code is missing: show the command that installs it. */
      notInstalled?: boolean
      /** What the installer printed, when it failed. */
      log?: string[]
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

  const begin = async (account: SignInTarget) => {
    const run = ++runRef.current
    setPhase({ kind: 'starting' })
    setCode('')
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
            email,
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

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <FormDialogContent
        data-claude-sign-in={target.id}
        className="w-[min(30rem,calc(100vw-2rem))] [--dialog-max-width:30rem]"
        initialFocus={codeRef}
      >
        <div className="flex max-h-[min(40rem,calc(100dvh-2rem))] flex-col gap-4 overflow-y-auto p-5">
          <div className="flex flex-col gap-1 pr-8">
            <FormDialogTitle>
              {phase.kind === 'done'
                ? W.signedIn(name)
                : phase.kind === 'stopped'
                  ? phase.title
                  : W.TITLE}
            </FormDialogTitle>
            <FormDialogDescription>
              <span className="flex items-center gap-1.5">
                <AccountDot color={target.color} />
                {W.subtitle(name, Boolean(target.isNew), Boolean(target.again))}
              </span>
            </FormDialogDescription>
          </div>

          {phase.kind === 'starting' ? (
            <p role="status" className="text-sm text-ink-faint">
              {W.GETTING_LINK}
            </p>
          ) : null}

          {phase.kind === 'installing' ? (
            <ClaudeInstallLine progress={phase.progress} />
          ) : null}

          {phase.kind === 'waiting' || phase.kind === 'checking' ? (
            <>
              <div className="flex flex-col gap-2">
                <span className="text-body font-medium text-ink">
                  {`1. ${W.STEP_OPEN}`}
                </span>
                <p className="text-sm text-ink-faint">
                  <PrivateSentence
                    text={W.openBody(name, phase.email)}
                    values={[phase.email]}
                    what="email"
                  />
                </p>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    size="sm"
                    // No link: a browser shows where one leads, and this
                    // address has the email in it.
                    onClick={() =>
                      window.open(phase.url, '_blank', 'noopener,noreferrer')
                    }
                  >
                    {W.OPEN}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      void copyTextToClipboard(phase.url).then(() =>
                        setCopied(true),
                      )
                    }}
                  >
                    {copied ? W.LINK_COPIED : W.COPY_LINK}
                  </Button>
                  <span className="text-xs text-ink-faint tabular-nums">
                    {W.linkWorks(W.DEFAULT_LINK_MS)}
                    {phase.expiresAtMs > 0
                      ? ` · ${W.left(phase.expiresAtMs, now)} left`
                      : ''}
                  </span>
                </div>
              </div>
              <form
                noValidate
                className="flex flex-col gap-2"
                onSubmit={(e) => {
                  e.preventDefault()
                  void submit()
                }}
              >
                <label
                  htmlFor={`${ids}-code`}
                  className="text-body font-medium text-ink"
                >
                  {`2. ${W.STEP_PASTE}`}
                </label>
                <Input
                  ref={codeRef}
                  id={`${ids}-code`}
                  name="claude-sign-in-code"
                  value={code}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={W.PLACEHOLDER}
                  disabled={phase.kind === 'checking'}
                  aria-invalid={
                    phase.kind === 'waiting' && phase.hint ? true : undefined
                  }
                  onChange={(e) => setCode(e.currentTarget.value)}
                />
                {phase.kind === 'waiting' && phase.hint ? (
                  <p role="alert" className="text-xs text-alert">
                    {phase.hint}
                  </p>
                ) : null}
                {phase.kind === 'checking' ? (
                  <p role="status" className="text-xs text-ink-faint">
                    {W.CHECKING}
                  </p>
                ) : null}
                <div className="flex items-center justify-end gap-2 pt-1">
                  <Button
                    size="lg"
                    type="button"
                    variant="secondary"
                    onClick={close}
                  >
                    {W.CANCEL}
                  </Button>
                  <Button
                    size="lg"
                    type="submit"
                    disabled={
                      phase.kind === 'checking' || !code.replace(/\s+/g, '')
                    }
                  >
                    {phase.kind === 'checking' ? W.SIGNING_IN : W.SIGN_IN}
                  </Button>
                </div>
              </form>
            </>
          ) : null}

          {phase.kind === 'done' ? (
            <>
              {phase.email ? (
                <p className="text-sm text-ink">
                  <PrivateText value={phase.email} what="email" />
                </p>
              ) : null}
              {W.otherPerson(phase.asked, phase.email) ? (
                <p className="text-sm text-warn">
                  <PrivateSentence
                    text={W.otherPerson(phase.asked, phase.email) ?? ''}
                    values={[phase.asked, phase.email]}
                    what="email"
                  />
                </p>
              ) : null}
              <p className="text-sm text-ink-faint">
                {isGlobal || !globalName || !onMakeGlobal
                  ? isGlobal
                    ? W.isGlobal(name)
                    : ''
                  : W.offer(name, globalName, globalWeek)}
              </p>
              <div className="flex items-center justify-end gap-2">
                {isGlobal || !onMakeGlobal ? (
                  <Button size="lg" onClick={close}>
                    {W.DONE}
                  </Button>
                ) : (
                  <>
                    <Button size="lg" variant="secondary" onClick={close}>
                      {W.NOT_NOW}
                    </Button>
                    <Button
                      size="lg"
                      onClick={() => {
                        close()
                        onMakeGlobal(target.id)
                      }}
                    >
                      {W.makeGlobal(name)}
                    </Button>
                  </>
                )}
              </div>
            </>
          ) : null}

          {phase.kind === 'stopped' ? (
            <>
              <p className="text-sm text-ink-faint">
                <PrivateSentence
                  text={phase.body}
                  values={[phase.email]}
                  what="email"
                />
              </p>
              {phase.log ? <ClaudeInstallLog log={phase.log} /> : null}
              {phase.notInstalled ? (
                <div className="flex flex-col gap-2">
                  <p className="text-sm text-ink-faint">{W.INSTALL_BY_HAND}</p>
                  <Terminal>
                    <CommandLine command={CLAUDE_INSTALL_COMMAND} />
                  </Terminal>
                </div>
              ) : null}
              <div className="flex items-center justify-end gap-2">
                <Button size="lg" variant="secondary" onClick={close}>
                  {W.CLOSE}
                </Button>
                <Button size="lg" onClick={() => void begin(target)}>
                  {phase.notInstalled ? W.TRY_AGAIN : W.NEW_LINK}
                </Button>
              </div>
            </>
          ) : null}
        </div>
      </FormDialogContent>
    </Dialog>
  )
}
