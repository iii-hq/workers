import type { Host } from '@iii-dev/console-ui'
import { Button, Input, ShadcnTextarea } from '@iii-dev/console-ui'
import { ChevronDown, ChevronRight } from '@iii-workers/icons'
import { type ClipboardEvent, type ReactNode, useId, useState } from 'react'
import { useActions } from './hub'
import { envName, envPageUrl, plainMessage } from './model'
import { ErrorPanel, NewTabHint, Notice, useDraft } from './parts'
import type { SecretRequest, Status } from './types'

/** The one-line field would drop line breaks: a paste that has them goes whole to `take` (the Multi-line field). */
export const keepLineBreaks = (take: (text: string) => void) => (e: ClipboardEvent<HTMLElement>) => {
  const text = e.clipboardData.getData('text')
  if (!/\n/.test(text.replace(/\s+$/, ''))) return
  e.preventDefault()
  take(text)
}

/** Where the value goes, in the person's words ("Goes to…" until it is saved, "It went to…" after). */
export function Destinations({
  status,
  saved,
  localSkipped,
}: {
  status: Status
  saved: boolean
  /** Saved to iii cloud, but the .env of the agent's copy of the code was not written (a value with line breaks). */
  localSkipped?: boolean
}) {
  const env = envName(status)
  const url = envPageUrl(status, 'config')
  const lead = saved ? 'Saved. It went to' : 'Goes to'
  if (status.connection.method === 'api_key') {
    return (
      <span className="iii-cloud-psmall">
        {lead} the .env of the agent's copy of your code for the local run.{' '}
        {url ? (
          <a href={url} target="_blank" rel="noreferrer">
            Set it on iii cloud's website too
            <NewTabHint />
          </a>
        ) : (
          "Set it on iii cloud's website too"
        )}
        : an API key can't write variables.
      </span>
    )
  }
  if (saved && localSkipped) {
    return (
      <span className="iii-cloud-psmall">
        Saved. It went to iii cloud{env ? ` for ${env}` : ''} only, not to the .env of the agent's copy of your code.
      </span>
    )
  }
  return (
    <span className="iii-cloud-psmall">
      {lead} the .env of the agent's copy of your code for the local run and to iii cloud{env ? ` for ${env}` : ''}.
    </span>
  )
}

/**
 * One secret, typed in place: the name, why it is needed, a password field and Save.
 * The value goes only to `iii-cloud::secret::provide`; without an open request that
 * call makes one from the name. It never reaches the chat.
 */
export function SecretEntry({
  host,
  status,
  name,
  why,
  request,
  extra,
  onSaved,
  value: held,
  onValue,
  external,
}: {
  host: Host
  status: Status
  name: string
  why: string
  request?: SecretRequest
  extra?: ReactNode
  /** After the value reached `secret::provide` (the field is empty again), with what it says about where it went. */
  onSaved?: (note: ReactNode) => void
  /** The typed value, kept by the caller so a name edit or a Secret/Variable switch never loses it. */
  value?: string
  onValue?: (value: string) => void
  /** The name is the person's own database, outside iii cloud (only sent when the page makes the request). */
  external?: boolean
}) {
  const { busy, error, call } = useActions(host)
  const [own, setOwn] = useState('')
  const value = held ?? own
  const setValue = (v: string) => {
    setOwn(v)
    onValue?.(v)
  }
  const [saved, setSaved] = useState(false)
  const [localSkipped, setLocalSkipped] = useState(false)
  // A multi-line secret (a key file) needs a text area; it stays masked until the person shows it.
  const [multi, setMulti] = useState(/\n/.test(value))
  const [show, setShow] = useState(false)
  // A paste with line breaks moved the value to the Multi-line field: say so.
  const [lineBreak, setLineBreak] = useState(false)
  // Why the value did not go through; it stays typed.
  const [refused, setRefused] = useState<string | null>(null)
  // Saved in iii cloud, but the agent's copy of the code did not take it: why.
  const [localWhy, setLocalWhy] = useState<string | null>(null)
  useDraft(!!value)
  const [whyOpen, setWhyOpen] = useState(false)
  // One name can be typed in two places at once (the agent's ask and the Settings row).
  const id = useId()
  const save = async () => {
    setRefused(null)
    setLocalWhy(null)
    // Without an open ask the page makes the request itself: any name the person types is theirs to set.
    const out = await call<SecretRequest>(
      'provide',
      'iii-cloud::secret::provide',
      request
        ? { request_id: request.id, value }
        : {
            name,
            description: why,
            value,
            // The environment the person sees: the worker refuses it if another one is selected by now.
            ...(status.project?.environment?.id ? { environment_id: status.project.environment.id } : {}),
            ...(external === undefined ? {} : { external }),
          },
    )
    if (out === null) return
    // Only `set` is saved: `waiting` (an API key can't write) and `failed` keep the value and say why.
    // `failed` with `cloud: 'set'` is a .env write that failed: iii cloud has it, so it is saved and cleared.
    if (out.state === 'set' || out.cloud === 'set') {
      setValue('')
      setSaved(true)
      const skipped = out.state === 'set' ? out.local === 'skipped' : true
      const why =
        out.state !== 'set'
          ? out.error
            ? plainMessage(out.error)
            : "The .env of the agent's copy of your code was not written."
          : null
      setLocalSkipped(skipped)
      setLocalWhy(why)
      setShow(false)
      onSaved?.(
        <>
          <Destinations status={status} saved localSkipped={skipped} />
          {why ? <span className="iii-cloud-psmall"> Not written to the .env: {why}</span> : null}
        </>,
      )
    } else {
      setSaved(false)
      setRefused(
        out.error ? plainMessage(out.error) : "iii cloud didn't take it. Sign in with your browser, then save again.",
      )
    }
  }
  return (
    <div className="iii-cloud-secret">
      <label className="iii-cloud-sr" htmlFor={id}>
        {name}
      </label>
      <button
        type="button"
        className="iii-cloud-why"
        data-open={whyOpen ? '' : undefined}
        aria-expanded={whyOpen}
        onClick={() => setWhyOpen(!whyOpen)}
      >
        {whyOpen ? <ChevronDown /> : <ChevronRight />}
        <span className="iii-cloud-why-text">{why}</span>
      </button>
      <div className="iii-cloud-row">
        <div className="iii-cloud-grow">
          {multi ? (
            <ShadcnTextarea
              id={id}
              className="iii-cloud-val-area"
              data-masked={show ? undefined : ''}
              value={value}
              rows={4}
              wrap="off"
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => setValue(e.target.value)}
            />
          ) : (
            <div
              onPaste={keepLineBreaks((text) => {
                setMulti(true)
                setValue(text)
                setLineBreak(true)
              })}
            >
              <Input
                id={id}
                type={show ? 'text' : 'password'}
                autoComplete="off"
                spellCheck={false}
                value={value}
                onChange={setValue}
              />
            </div>
          )}
        </div>
        <Button variant="primary" disabled={!value || busy === 'provide'} onClick={save}>
          Save
        </Button>
        {extra}
      </div>
      <span className="iii-cloud-val-note">
        <button type="button" className="iii-cloud-val-link" aria-pressed={show} onClick={() => setShow(!show)}>
          Show value
        </button>
        <button
          type="button"
          className="iii-cloud-val-link"
          onClick={() => {
            setMulti(!multi)
            setLineBreak(false)
          }}
        >
          {multi ? 'One line' : 'Multi-line'}
        </button>
      </span>
      {lineBreak && multi ? (
        <p className="iii-cloud-psmall" role="alert">
          That value has line breaks, so it went into the Multi-line field to keep them.
        </p>
      ) : null}
      {localWhy ? <p className="iii-cloud-psmall">Not written to the .env: {localWhy}</p> : null}
      {refused ? <Notice variant="alert" headline="Not saved" detail={refused} /> : null}
      <Destinations status={status} saved={saved} localSkipped={localSkipped} />
      {error ? <ErrorPanel error={error} /> : null}
    </div>
  )
}
