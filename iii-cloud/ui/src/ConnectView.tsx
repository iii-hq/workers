import type { Host } from '@iii-dev/console-ui'
import { Button, Eyebrow, IconButton, Input } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Check, ChevronDown, ChevronRight, Copy } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { useActions } from './hub'
import { deviceLabel, firstDeployUrl, getSwitchedFrom, parseEnvironmentIds, setSwitchedFrom } from './model'
import { Dot, ErrorPanel, NewTabHint, StepLink, useNow } from './parts'
import type { Connection } from './types'

const DEFAULT_SECRET = 'IIICLOUD_API_KEY'
/** The worker's final answers to a key (never a timeout or a lost connection): it will not take it. */
const DEFINITIVE = new Set(['KEY_REJECTED', 'KEY_SIGN_IN_UNAVAILABLE', 'INVALID_REQUEST'])

/** The code to type at the device page, the wait, and the way to open the page again; the code is never in a link. */
function DeviceCode({
  connection,
  onCancel,
  onRenew,
  renewing,
}: {
  connection: Connection
  onCancel: () => void
  /** Starts a new sign-in, with a new code. */
  onRenew: () => void
  renewing: boolean
}) {
  const device = connection.device
  const now = useNow()
  const copy = useCopyFlash(device?.user_code ?? '')
  if (!device) return null
  const left = (Date.parse(device.expires_at) - now) / 1000
  const expiry = `the code expires in ${left < 60 ? 'under a minute' : `${Math.floor(left / 60)} min`}`
  const expired = left <= 0
  const page = deviceLabel(device.verification_uri)
  // An expired code is no use: only the way to a new one stays.
  if (expired)
    return (
      <div className="iii-cloud-device">
        <span className="iii-cloud-device-wait" role="status">
          <Dot tone="alert" />
          This code expired. Get a new one to sign in.
        </span>
        <div className="iii-cloud-row">
          <Button variant="primary" size="sm" disabled={renewing} onClick={onRenew}>
            Get a new code
          </Button>
          <StepLink onClick={onCancel}>Cancel</StepLink>
        </div>
      </div>
    )
  return (
    <>
      <p className="iii-cloud-setup-lead">
        Open <span className="iii-cloud-mono">{page}</span>, type this code there, check the device it names, then
        approve it.
      </p>
      <div className="iii-cloud-device">
        <div className="iii-cloud-code">
          <span className="iii-cloud-code-value">{device.user_code}</span>
          <IconButton label={copy.state === 'copied' ? 'Copied' : 'Copy code'} variant="ghost" onClick={copy.copy}>
            {copy.state === 'copied' ? <Check /> : <Copy />}
          </IconButton>
        </div>
        {copy.state === 'failed' ? (
          <span role="alert" className="iii-cloud-desc">
            Could not copy: select the code.
          </span>
        ) : null}
        <span className="iii-cloud-device-wait">
          <Dot tone="live" />
          {/* One text run (it is a flex row): only the fixed words are announced, the countdown is not. */}
          <span>
            <span aria-live="polite">Waiting for your approval</span> · {expiry}
          </span>
        </span>
        <div className="iii-cloud-row">
          <Button variant="primary" size="sm" asChild>
            <a href={device.verification_uri} target="_blank" rel="noreferrer">
              Open {page}
              <NewTabHint />
            </a>
          </Button>
          <StepLink onClick={onCancel}>Cancel</StepLink>
        </div>
      </div>
    </>
  )
}

/**
 * "Sign in to iii cloud" (First1): the browser sign-in and its device code, one line about the session, and an
 * API key behind a disclosure. `onCancel` leaves the wait for where the person came from; none on the first run.
 */
export function ConnectView({
  host,
  connection,
  onCancel,
}: {
  host: Host
  connection: Connection
  onCancel?: () => void
}) {
  const { busy, error, call } = useActions(host)
  const [secret, setSecret] = useState(connection.api_key?.secret ?? DEFAULT_SECRET)
  const [showKey, setShowKey] = useState(false)
  const [showIds, setShowIds] = useState(false)
  const [typed, setTyped] = useState('')
  const [ids, setIds] = useState('')
  const waiting = connection.status === 'waiting' && !!connection.device
  const now = useNow(waiting ? 1000 : null)
  const expired = waiting && Date.parse(connection.device?.expires_at ?? '') <= now
  // Who was signed in before Switch account: said while its sign-in waits, forgotten when it ends.
  const from = connection.status === 'waiting' ? getSwitchedFrom() : null
  useEffect(() => {
    if (connection.status !== 'waiting' && connection.status !== 'signed_out') setSwitchedFrom(null)
  }, [connection.status])
  // Leaving this screen forgets who was signed in before: a later sign-in screen does not name them.
  useEffect(() => () => setSwitchedFrom(null), [])
  // The last press that failed owns the error: a key's refusal stays with the key form, the browser's under its button.
  const viaKey = useRef(false)
  const blocked =
    error?.code === 'BROWSER_SIGN_IN_UNAVAILABLE'
      ? error
      : connection.error?.code === 'BROWSER_SIGN_IN_UNAVAILABLE'
        ? connection.error
        : null
  // The browser path is closed: the API key is the way forward, open and focused.
  const keyOpen = showKey || !!blocked
  // A code waiting is the way being taken: the key form folds back to its link (it can be opened again).
  useEffect(() => {
    if (waiting) setShowKey(false)
  }, [waiting])
  const nameRef = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (blocked) nameRef.current?.focus()
  }, [!!blocked])
  // An API key cannot sign in here: the browser is the way, said in plain words, not as an error about ids.
  const keyless =
    error?.code === 'KEY_SIGN_IN_UNAVAILABLE'
      ? error
      : connection.error?.code === 'KEY_SIGN_IN_UNAVAILABLE'
        ? connection.error
        : null
  const idsOk = ids.trim() === '' || parseEnvironmentIds(ids) !== null
  const shown = connection.error && connection.status !== 'waiting' && !blocked && !keyless ? connection.error : null
  const browser = () => {
    viaKey.current = false
    return call('browser', 'iii-cloud::connect', { method: 'browser' })
  }
  // Cancelling a waiting sign-in ends it in the worker too; then the person goes back where they came from, if anywhere.
  const cancel = async () => {
    if ((await call('cancel', 'iii-cloud::disconnect', {})) !== null) {
      setSwitchedFrom(null)
      onCancel?.()
    }
  }

  // The secret this save created: removed again when iii cloud definitively refuses the key (never one that existed).
  const created = useRef<string | null>(null)
  useEffect(() => {
    if (!created.current || !error || !DEFINITIVE.has(error.code)) return
    const name = created.current
    created.current = null
    void host.iii.call('secrets::delete', { name }).catch(() => undefined)
  }, [error, host])

  async function saveKey() {
    viaKey.current = true
    // A list that cannot be read counts as "existed".
    const existed = await host.iii
      .call<{ secrets?: { name: string }[] }>('secrets::list', {})
      .then((r) => !r?.secrets || r.secrets.some((x) => x.name === secret))
      .catch(() => true)
    const stored = await call('key', 'secrets::set', { name: secret, value: typed, consumers: ['iii-cloud'] })
    if (stored === null) return
    created.current = existed ? null : secret
    // The key stays typed until iii cloud takes it: a refusal leaves it there to save again.
    const out = await call('key', 'iii-cloud::connect', {
      method: 'api_key',
      secret,
      ...(parseEnvironmentIds(ids) ?? {}),
    })
    if (out !== null) {
      created.current = null
      setTyped('')
    }
  }

  const demo = !waiting && !shown && !keyless && !blocked && !error
  return (
    <section className="iii-cloud-signin" aria-labelledby="iii-cloud-signin">
      <h2 id="iii-cloud-signin" className="iii-cloud-signin-head">
        <Eyebrow>Sign in to iii cloud</Eyebrow>
      </h2>
      <div className="iii-cloud-signin-body">
        {shown ? <ErrorPanel error={shown} /> : null}
        {keyless ? (
          <ErrorPanel
            error={keyless}
            variant="warn"
            action={
              <Button size="sm" disabled={busy === 'browser'} onClick={browser}>
                Sign in with your browser
              </Button>
            }
          />
        ) : null}
        {blocked ? (
          <ErrorPanel
            error={blocked}
            variant="warn"
            action={
              <Button variant="secondary" size="sm" disabled={busy === 'browser'} onClick={browser}>
                Try again
              </Button>
            }
          />
        ) : waiting ? (
          <>
            {from ? (
              <p className="iii-cloud-desc">{`You were signed in as ${from}; cancelling leaves you signed out.`}</p>
            ) : null}
            <DeviceCode connection={connection} onCancel={cancel} onRenew={browser} renewing={busy === 'browser'} />
            {error && !viaKey.current && !blocked && !keyless ? <ErrorPanel error={error} /> : null}
          </>
        ) : (
          <>
            <p className="iii-cloud-setup-lead">
              You sign in with your iii cloud account in the browser. No account yet? The same page creates one.
            </p>
            <div className="iii-cloud-row">
              <Button variant="primary" disabled={busy === 'browser'} onClick={browser}>
                Sign in with your browser
              </Button>
              {onCancel ? <StepLink onClick={onCancel}>Cancel</StepLink> : null}
            </div>
            {error && !viaKey.current && !blocked && !keyless ? <ErrorPanel error={error} /> : null}
          </>
        )}
      </div>
      <div className="iii-cloud-signin-foot">
        <p className="iii-cloud-desc">
          The session stays on this machine. If you ask your agent to help, it deploys with this session but never sees
          it.
          {waiting && !expired ? ' After you approve, this page goes on by itself.' : ''}
        </p>
        <div className="iii-cloud-signin-key">
          <Button
            variant="ghost"
            size="sm"
            className="iii-cloud-disclose"
            aria-expanded={keyOpen}
            onClick={() => setShowKey(!keyOpen)}
          >
            {keyOpen ? <ChevronDown /> : <ChevronRight />}
            Can't use a browser here? Use an API key
          </Button>
          {keyOpen ? (
            <div className="iii-cloud-signin-form">
              <p className="iii-cloud-desc">
                For a project already on iii cloud. Create a key on{' '}
                <a className="iii-cloud-link" href={connection.cloud_url} target="_blank" rel="noreferrer">
                  iii cloud's website
                  <NewTabHint />
                </a>
                , under your team's API keys. A key reaches one environment: it can check and deploy it. It can't create
                projects or environments{blocked ? '.' : ', so adding a project needs the browser at least once.'}
              </p>
              <label className="iii-cloud-lbl" htmlFor="iii-cloud-secret-name">
                Secret name
              </label>
              <Input
                ref={nameRef}
                id="iii-cloud-secret-name"
                className="iii-cloud-mono"
                value={secret}
                onChange={(v) => setSecret(v.toUpperCase().replace(/[^A-Z0-9_]/g, ''))}
              />
              <span className="iii-cloud-lbl" aria-hidden>
                API key
              </span>
              <Input type="password" aria-label="API key" autoComplete="off" value={typed} onChange={setTyped} />
              <p className="iii-cloud-desc">The key stays in this machine's secrets, never in the chat.</p>
              <Button
                variant="ghost"
                size="sm"
                className="iii-cloud-disclose"
                aria-expanded={showIds}
                onClick={() => setShowIds(!showIds)}
              >
                {showIds ? <ChevronDown /> : <ChevronRight />}
                Environment ids, for an older iii cloud
              </Button>
              {showIds ? (
                <>
                  <p className="iii-cloud-desc">
                    Only an older iii cloud needs these. Signing in with the browser works without them.
                  </p>
                  <label className="iii-cloud-lbl" htmlFor="iii-cloud-env-ids">
                    Environment
                  </label>
                  <Input
                    id="iii-cloud-env-ids"
                    className="iii-cloud-mono"
                    placeholder="<team_id>/<environment_id>"
                    aria-invalid={!idsOk}
                    value={ids}
                    onChange={setIds}
                  />
                </>
              ) : null}
              <div className="iii-cloud-row">
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!typed || !secret || !idsOk || busy === 'key'}
                  onClick={saveKey}
                >
                  Save key
                </Button>
                {!typed || !secret || !idsOk ? (
                  <span className="iii-cloud-desc">
                    {!secret
                      ? 'Name the secret first.'
                      : !typed
                        ? 'Paste the key first.'
                        : 'Fix the environment ids first.'}
                  </span>
                ) : null}
              </div>
            </div>
          ) : null}
        </div>
        {error && viaKey.current && !blocked && !keyless ? <ErrorPanel error={error} /> : null}
      </div>
      {demo ? (
        <a
          className="iii-cloud-first-deploy"
          href={firstDeployUrl(connection.cloud_url)}
          target="_blank"
          rel="noreferrer"
        >
          <span>
            <b>Try a first deploy</b>
            <span>Open or resume the hello-api walkthrough. It creates no resources.</span>
          </span>
          <NewTabHint />
          <ChevronRight aria-hidden />
        </a>
      ) : null}
    </section>
  )
}
