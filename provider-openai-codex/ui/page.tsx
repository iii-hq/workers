import { Button, Chip, type Host, type ProviderConfigFormProps } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import {
  ArrowLeftRight,
  Check,
  Copy,
  ExternalLink,
  LoaderCircle,
  LogIn,
  LogOut,
  RefreshCw,
  RotateCw,
  Timer,
  UserRound,
  X,
} from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { createImageRenderer } from './src/image-renderer'
import { type LoginStartResponse, useCodexAuth } from './src/use-codex-auth'

/** Replaced by the worker at serve time with its `CODEX_COMPAT_VERSION`. */
const COMPAT_VERSION = '__CODEX_COMPAT_VERSION__'

function verificationLink(uri: string): string | null {
  try {
    const url = new URL(uri)
    return url.protocol === 'https:' && !url.username && !url.password ? url.href : null
  } catch {
    return null
  }
}

function LoginInstructions({ login, canceling }: { login: LoginStartResponse; canceling: boolean }) {
  const [now, setNow] = useState(Date.now)
  const [copying, setCopying] = useState(false)
  const [clipboard, setClipboard] = useState<string | null>(null)
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [])
  useEffect(() => {
    if (!clipboard) return
    const timer = setTimeout(() => {
      setClipboard(null)
      setCopied(false)
    }, 3000)
    return () => clearTimeout(timer)
  }, [clipboard])
  // A fresh code is copied once, as it lands, as the GitHub Copilot sign-in
  // does; Copy code copies it again. A browser that refuses says so.
  useEffect(() => {
    let live = true
    void copyText(login.user_code).then((ok) => {
      if (!live) return
      setCopied(ok)
      setClipboard(ok ? 'Code copied to your clipboard.' : 'Could not copy. Select and copy the code manually.')
    })
    return () => {
      live = false
    }
  }, [login.user_code])
  const remaining = Math.max(0, Math.ceil(login.expires_at - now / 1000))
  const link = verificationLink(login.verification_uri)
  async function copyCode() {
    setCopying(true)
    setClipboard(null)
    const ok = await copyText(login.user_code)
    setCopied(ok)
    setClipboard(ok ? 'Code copied.' : 'Could not copy. Select and copy the code manually.')
    setCopying(false)
  }
  return (
    <div className="codex-provider-login">
      <ol className="codex-provider-steps">
        <li>
          <span className="codex-provider-step" aria-hidden="true">
            1
          </span>
          <div className="codex-provider-step-body">
            <p>Open the ChatGPT sign-in page.</p>
            {link ? (
              <Button asChild variant="secondary" size="sm">
                <a href={link} target="_blank" rel="noopener noreferrer">
                  <ExternalLink aria-hidden />
                  Open ChatGPT sign-in
                </a>
              </Button>
            ) : (
              <p>The sign-in link is unavailable. Cancel and start a new attempt.</p>
            )}
          </div>
        </li>
        <li>
          <span className="codex-provider-step" aria-hidden="true">
            2
          </span>
          <div className="codex-provider-step-body">
            <p>Enter this code and approve access.</p>
            <div className="codex-provider-codebox">
              <code className="codex-provider-code">{login.user_code}</code>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                disabled={copying || canceling || remaining === 0}
                onClick={() => void copyCode()}
              >
                {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
                {copying ? 'Copying…' : 'Copy code'}
              </Button>
            </div>
          </div>
        </li>
      </ol>
      <div className="codex-provider-wait">
        <span className="codex-provider-wait-status">
          <LoaderCircle className="iii-ui-spin" aria-hidden />
          <span role="status">{clipboard ?? 'Waiting for approval in your browser…'}</span>
        </span>
        <span className="codex-provider-timer" role="timer" aria-live="off">
          <Timer aria-hidden />
          Expires in {Math.floor(remaining / 60)}:{String(remaining % 60).padStart(2, '0')}
        </span>
      </div>
    </div>
  )
}

/** A ChatGPT account id is a UUID: the start is enough to tell two apart. */
function shortAccount(id: string): string {
  return id.length > 12 ? `${id.slice(0, 8)}…` : id
}

const SOURCE_LABEL: Record<string, string> = {
  local: 'local Codex login',
  vault: 'saved login',
  managed: 'signed in here',
}

/** A busy action swaps its icon for the shared spinner. */
function ActionIcon({ busy, icon: Icon }: { busy: boolean; icon: typeof RefreshCw }) {
  return busy ? <LoaderCircle className="iii-ui-spin" aria-hidden /> : <Icon aria-hidden />
}

function CodexProviderForm({ host }: ProviderConfigFormProps & { host: Host }) {
  const state = useCodexAuth(host.iii)
  const authenticated = state.auth?.status === 'authenticated'
  const expired = state.auth?.status === 'expired'
  const disabled = Boolean(state.busy || state.confirming)
  const status = state.auth
    ? authenticated
      ? 'Signed in'
      : expired
        ? 'Session expired'
        : 'Signed out'
    : state.checking
      ? 'Checking account…'
      : 'Account status unavailable'
  const tone = authenticated ? 'success' : expired ? 'warning' : 'neutral'
  const account = [
    state.auth?.account_id ? shortAccount(state.auth.account_id) : null,
    state.auth?.source ? (SOURCE_LABEL[state.auth.source] ?? state.auth.source) : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const startLabel =
    state.busy === 'start'
      ? 'Starting sign-in…'
      : state.confirming
        ? 'Checking sign-in…'
        : state.retry
          ? 'New attempt'
          : authenticated
            ? 'Switch account'
            : expired
              ? 'Reconnect'
              : 'Sign in with ChatGPT'
  const startIcon = state.retry || expired ? RotateCw : authenticated ? ArrowLeftRight : LogIn
  return (
    <div className="codex-provider-form">
      <section className="codex-provider-card" aria-label="ChatGPT account">
        <header className="codex-provider-head">
          <span className="codex-provider-title">
            <UserRound aria-hidden />
            <span>ChatGPT account</span>
          </span>
          <Chip tone={tone} role="status" className="codex-provider-status">
            {status}
          </Chip>
        </header>
        <p className="codex-provider-lede">
          This provider's own sign-in. Uses your ChatGPT plan — no API key. Chats run on the default Codex account,
          which may be another.
        </p>
        {account || state.auth ? (
          <dl className="codex-provider-facts">
            {account ? (
              <div>
                <dt>Account</dt>
                <dd className="codex-provider-account" title={state.auth?.account_id ?? undefined}>
                  {account}
                </dd>
              </div>
            ) : null}
            <div>
              <dt>Codex CLI</dt>
              <dd className="codex-provider-meta">{COMPAT_VERSION}</dd>
            </div>
          </dl>
        ) : null}
        {state.login && (
          <>
            {authenticated && <p>Your current account stays signed in until you approve the new one.</p>}
            <LoginInstructions key={state.login.login_id} login={state.login} canceling={state.busy === 'cancel'} />
          </>
        )}
        {state.statusError && <p role="alert">{state.statusError}</p>}
        {state.actionError && <p role="alert">{state.actionError}</p>}
        {state.pollError && <p role="status">{state.pollError}</p>}
        {state.notice && <p role="status">{state.notice}</p>}
        {state.catalogMessage && <p role="status">{state.catalogMessage}</p>}
        {!authenticated && !state.login && (
          <p className="codex-provider-help">
            Or run <code>codex login</code> on the machine running this provider.
          </p>
        )}
        <footer className="codex-provider-actions">
          <span className="codex-provider-action-group">
            {!state.login && state.auth && (
              <Button
                type="button"
                variant={authenticated ? 'secondary' : 'primary'}
                size="sm"
                disabled={disabled}
                onClick={() => void state.start()}
              >
                <ActionIcon busy={state.busy === 'start' || Boolean(state.confirming)} icon={startIcon} />
                {startLabel}
              </Button>
            )}
            {state.statusError && (
              <Button
                type="button"
                variant="secondary"
                size="sm"
                disabled={Boolean(state.busy) || state.checking || Boolean(state.login)}
                onClick={() => void state.checkStatus()}
              >
                <ActionIcon busy={state.checking} icon={RefreshCw} />
                {state.checking ? 'Checking…' : 'Retry status'}
              </Button>
            )}
            {authenticated && !state.login && (
              <Button
                type="button"
                variant="secondary"
                size="sm"
                disabled={disabled || state.refreshing}
                title="Refresh models"
                className="codex-provider-collapsible"
                onClick={() => void state.refreshModels()}
              >
                <ActionIcon busy={state.refreshing} icon={RefreshCw} />
                <span className="codex-provider-label">
                  {state.refreshing ? 'Refreshing models…' : 'Refresh models'}
                </span>
              </Button>
            )}
            {state.login && (
              <Button
                type="button"
                variant="secondary"
                size="sm"
                disabled={state.busy === 'cancel'}
                onClick={() => void state.cancel()}
              >
                <ActionIcon busy={state.busy === 'cancel'} icon={X} />
                {state.busy === 'cancel' ? 'Canceling…' : 'Cancel sign-in'}
              </Button>
            )}
          </span>
          {(authenticated || expired) && !state.login && (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={disabled}
              title="Log out"
              className="codex-provider-collapsible"
              onClick={() => void state.logout()}
            >
              <ActionIcon busy={state.busy === 'logout'} icon={LogOut} />
              <span className="codex-provider-label">{state.busy === 'logout' ? 'Logging out…' : 'Log out'}</span>
            </Button>
          )}
        </footer>
      </section>
    </div>
  )
}

export default function setup(host: Host) {
  host.providerConfigForms?.register('openai-codex', (props) => <CodexProviderForm host={host} {...props} />)
  // A generated picture is a chat artifact: `image::generate` returns only
  // the saved path, and this renderer fetches the preview from the worker.
  host.functionCalls.register(createImageRenderer(host))
}
